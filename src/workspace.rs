use crate::editor::{Editor, SIDEBAR, TABS};
use gpui::*;
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const COMMANDS: [&str; 6] = [
    "Git Commit All",
    "Git Push",
    "Save",
    "Close Tab",
    "Next Tab",
    "Refresh File Tree",
];

pub struct Workspace {
    lsp: Option<crate::lsp::Lsp>,
    branch: String,
    changed: HashSet<PathBuf>,
    term: Option<Entity<crate::terminal::Terminal>>,
    show_term: bool,
    root: PathBuf,
    expanded: HashSet<PathBuf>,
    rows: Vec<(PathBuf, usize, bool)>,
    tabs: Vec<Entity<Editor>>,
    active: usize,
    message: String,
    closing: Option<usize>,
    focus: FocusHandle,
    palette_focus: FocusHandle,
    query: Option<String>,
    selected: usize,
    files: Vec<String>,
}

fn list(dir: &Path, depth: usize, open: &HashSet<PathBuf>, out: &mut Vec<(PathBuf, usize, bool)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<(PathBuf, bool)> = entries
        .flatten()
        .filter(|e| e.file_name() != ".git")
        .map(|e| (e.path(), e.path().is_dir()))
        .collect();
    items.sort_by_key(|(p, is_dir)| (!is_dir, p.clone()));
    for (path, is_dir) in items {
        out.push((path.clone(), depth, is_dir));
        if is_dir && open.contains(&path) {
            list(&path, depth + 1, open, out);
        }
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if out.len() >= 5000 {
            return;
        }
        let path = e.path();
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if !["target", ".git", "node_modules"]
                .iter()
                .any(|n| e.file_name() == *n)
            {
                walk(root, &path, out);
            }
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_string_lossy().into_owned());
        }
    }
}

fn matches(text: &str, query: &str) -> bool {
    let lower = text.to_lowercase();
    let mut chars = lower.chars();
    query.to_lowercase().chars().all(|q| chars.any(|c| c == q))
}

fn name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

impl Workspace {
    pub fn new(arg: PathBuf, cx: &mut Context<Self>) -> Self {
        let (root, file) = if arg.is_dir() {
            (arg, None)
        } else {
            let parent = arg.parent().filter(|p| !p.as_os_str().is_empty());
            (
                parent.unwrap_or(Path::new(".")).to_path_buf(),
                Some(arg.clone()),
            )
        };
        let mut this = Self {
            root,
            expanded: HashSet::new(),
            rows: vec![],
            tabs: vec![],
            active: 0,
            message: String::new(),
            closing: None,
            focus: cx.focus_handle(),
            palette_focus: cx.focus_handle(),
            term: None,
            show_term: false,
            branch: String::new(),
            changed: HashSet::new(),
            lsp: None,
            query: None,
            selected: 0,
            files: vec![],
        };
        this.refresh();
        if let Some(f) = file {
            this.open(f, cx);
        }
        this
    }

    fn refresh(&mut self) {
        self.git_status();
        self.rows.clear();
        list(&self.root, 0, &self.expanded, &mut self.rows);
    }

    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let path = path.strip_prefix(".").unwrap_or(&path).to_path_buf();
        let p = path.to_string_lossy().into_owned();
        self.message.clear();
        if let Some(i) = self.tabs.iter().position(|t| t.read(cx).path == p) {
            self.active = i;
            return;
        }
        let content = match fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
            Err(e) => {
                self.message = format!("Açılamadı: {e}");
                return;
            }
        };
        self.tabs
            .push(cx.new(|cx| Editor::new(p, &content, cx.focus_handle())));
        self.active = self.tabs.len() - 1;
    }

    pub fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match self.tabs.get(self.active) {
            Some(tab) => tab.read(cx).focus.clone(),
            None => self.focus.clone(),
        };
        window.focus(&focus, cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let i = self.active;
        let Some(tab) = self.tabs.get(i) else { return };
        if tab.read(cx).dirty() && self.closing != Some(i) {
            self.closing = Some(i);
            self.message = "Kaydedilmedi! Yine Ctrl+W: kapat".into();
        } else {
            self.tabs.remove(i);
            self.active = i.min(self.tabs.len().saturating_sub(1));
            self.closing = None;
            self.message.clear();
        }
    }

    fn next_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.active = (self.active + 1) % self.tabs.len();
        }
    }

    fn results(&self) -> Vec<String> {
        let Some(q) = &self.query else { return vec![] };
        if let Some(m) = q.strip_prefix('=') {
            return vec![format!("Commit: {m}")];
        }
        if let Some(text) = q.strip_prefix('?') {
            return self.search(text);
        }
        match q.strip_prefix('>') {
            Some(c) => COMMANDS
                .iter()
                .filter(|x| matches(x, c.trim()))
                .map(|x| x.to_string())
                .collect(),
            None => self
                .files
                .iter()
                .filter(|f| matches(f, q))
                .take(12)
                .cloned()
                .collect(),
        }
    }

    fn run(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.results().get(i).cloned() else {
            return;
        };
        if self.query.as_deref().is_some_and(|q| q.starts_with('?')) {
            let mut parts = item.splitn(3, ':');
            let (file, line) = (parts.next().unwrap_or(""), parts.next().unwrap_or("1"));
            let line: usize = line.parse().unwrap_or(1);
            self.query = None;
            self.open(self.root.join(file), cx);
            if let Some(tab) = self.tabs.get(self.active) {
                tab.update(cx, |e, cx| {
                    e.goto_line(line);
                    cx.notify();
                });
            }
            self.focus_active(window, cx);
            cx.notify();
            return;
        }
        if let Some(m) = self
            .query
            .as_deref()
            .and_then(|q| q.strip_prefix('='))
            .map(str::to_string)
        {
            self.query = None;
            self.commit(&m);
            self.focus_active(window, cx);
            cx.notify();
            return;
        }
        if item == "Git Commit All" {
            self.query = Some("=".into());
            self.selected = 0;
            cx.notify();
            return;
        }
        if item == "Git Push" {
            self.query = None;
            self.push(cx);
            self.focus_active(window, cx);
            cx.notify();
            return;
        }
        let is_command = self.query.take().is_some_and(|q| q.starts_with('>'));
        if !is_command {
            self.open(self.root.join(item), cx);
        } else {
            match item.as_str() {
                "Save" => {
                    if let Some(tab) = self.tabs.get(self.active) {
                        tab.update(cx, |e, cx| {
                            e.save();
                            cx.notify();
                        });
                    }
                }
                "Close Tab" => self.close(cx),
                "Next Tab" => self.next_tab(),
                _ => self.refresh(),
            }
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn palette_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let k = &ev.keystroke;
        let count = self.results().len();
        match k.key.as_str() {
            "escape" => {
                self.query = None;
                self.focus_active(window, cx);
            }
            "enter" => self.run(self.selected, window, cx),
            "up" => self.selected = self.selected.saturating_sub(1),
            "down" => self.selected = (self.selected + 1).min(count.saturating_sub(1)),
            "backspace" => {
                if let Some(q) = &mut self.query {
                    q.pop();
                }
                self.selected = 0;
            }
            _ => {
                if let (false, Some(q), Some(s)) =
                    (k.modifiers.control, &mut self.query, &k.key_char)
                {
                    q.push_str(s);
                    self.selected = 0;
                }
            }
        }
        cx.notify();
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if !k.modifiers.control {
            return;
        }
        match k.key.to_lowercase().as_str() {
            "f" if k.modifiers.shift => {
                self.files.clear();
                walk(&self.root, &self.root, &mut self.files);
                self.files.sort();
                self.query = Some("?".into());
                self.selected = 0;
                window.focus(&self.palette_focus, cx);
                cx.notify();
                return;
            }
            "j" => {
                self.show_term = !self.show_term;
                let dead = self
                    .term
                    .as_ref()
                    .is_some_and(|t| t.read(cx).dead.load(std::sync::atomic::Ordering::Relaxed));
                if self.show_term && (self.term.is_none() || dead) {
                    match crate::terminal::Terminal::open(&self.root, cx) {
                        Ok(t) => self.term = Some(t),
                        Err(e) => self.message = format!("Terminal açılamadı: {e}"),
                    }
                }
                match &self.term {
                    Some(t) if self.show_term => {
                        let focus = t.read(cx).focus.clone();
                        window.focus(&focus, cx);
                    }
                    _ => self.focus_active(window, cx),
                }
                cx.notify();
                return;
            }
            "s" => self.git_status(),
            "p" => {
                self.files.clear();
                walk(&self.root, &self.root, &mut self.files);
                self.files.sort();
                self.query = Some(if k.modifiers.shift {
                    ">".into()
                } else {
                    String::new()
                });
                self.selected = 0;
                window.focus(&self.palette_focus, cx);
                cx.notify();
                return;
            }
            "tab" => self.next_tab(),
            "w" => self.close(cx),
            _ => return,
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    fn palette(&self, query: &str, cx: &mut Context<Self>) -> Div {
        let items: Vec<_> = self
            .results()
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                div()
                    .px_3()
                    .py_1()
                    .bg(rgb(if i == self.selected {
                        0x094771
                    } else {
                        0x252526
                    }))
                    .child(item)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.run(i, window, cx);
                        }),
                    )
            })
            .collect();

        let panel = div()
            .track_focus(&self.palette_focus)
            .on_key_down(cx.listener(Self::palette_key))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .mt(px(40.0))
            .w(px(600.0))
            .p_1()
            .flex()
            .flex_col()
            .bg(rgb(0x252526))
            .border_1()
            .border_color(rgb(0x007acc))
            .child(
                div()
                    .px_3()
                    .py_1()
                    .bg(rgb(0x3c3c3c))
                    .child(format!("{query}|")),
            )
            .children(items);

        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    this.query = None;
                    this.focus_active(window, cx);
                    cx.notify();
                }),
            )
            .child(panel)
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tree: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, (path, depth, is_dir))| {
                let (path, is_dir) = (path.clone(), *is_dir);
                let icon = match (is_dir, self.expanded.contains(&path)) {
                    (true, true) => "▾ ",
                    (true, false) => "▸ ",
                    _ => "  ",
                };
                div()
                    .id(("row", i))
                    .pl(px(8.0 + *depth as f32 * 14.0))
                    .whitespace_nowrap()
                    .hover(|s| s.bg(rgb(0x2a2d2e)))
                    .text_color(rgb(if self.changed.iter().any(|c| c.starts_with(&path)) {
                        0xe2c08d
                    } else {
                        0xd4d4d4
                    }))
                    .child(format!("{icon}{}", name(&path)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if is_dir {
                            if !this.expanded.remove(&path) {
                                this.expanded.insert(path.clone());
                            }
                            this.refresh();
                        } else {
                            this.open(path.clone(), cx);
                        }
                        this.focus_active(window, cx);
                        cx.notify();
                    }))
            })
            .collect();

        let tabs: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| {
                let editor = tab.read(cx);
                let mark = if editor.dirty() { " ●" } else { "" };
                let label = format!("{}{mark}", name(Path::new(&editor.path)));
                div()
                    .id(("tab", i))
                    .px_3()
                    .h_full()
                    .flex()
                    .items_center()
                    .bg(rgb(if i == self.active { 0x1e1e1e } else { 0x2d2d2d }))
                    .child(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.active = i;
                        this.focus_active(window, cx);
                        cx.notify();
                    }))
            })
            .collect();

        if let Some(tab) = self.tabs.get(self.active) {
            let bottom = if self.show_term {
                crate::terminal::HEIGHT
            } else {
                0.0
            };
            tab.update(cx, |e, _| e.bottom = bottom);
        }
        self.sync_lsp(cx);
        let palette = self.query.clone().map(|q| self.palette(&q, cx));

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .relative()
            .size_full()
            .flex()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xd4d4d4))
            .text_size(px(14.0))
            .child(
                div()
                    .w(px(SIDEBAR))
                    .flex_none()
                    .h_full()
                    .flex()
                    .flex_col()
                    .bg(rgb(0x252526))
                    .child(
                        div()
                            .id("tree")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .children(tree),
                    )
                    .child(
                        div()
                            .px_2()
                            .text_color(rgb(0xf48771))
                            .child(format!("⎇ {}  {}", self.branch, self.message)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .h(px(TABS))
                            .overflow_hidden()
                            .bg(rgb(0x252526))
                            .children(tabs),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .children(self.tabs.get(self.active).cloned()),
                            )
                            .children(self.term.clone().filter(|_| self.show_term)),
                    ),
            )
            .children(palette)
    }
}

impl Workspace {
    fn search(&self, text: &str) -> Vec<String> {
        let needle = text.to_lowercase();
        let mut out = vec![];
        if needle.chars().count() < 2 {
            return out;
        }
        for file in &self.files {
            let path = self.root.join(file);
            if fs::metadata(&path).map_or(true, |m| m.len() > 500_000) {
                continue;
            }
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            for (n, line) in content.lines().enumerate() {
                if line.to_lowercase().contains(&needle) {
                    let short: String = line.trim().chars().take(50).collect();
                    out.push(format!("{file}:{}: {short}", n + 1));
                    if out.len() >= 15 {
                        return out;
                    }
                }
            }
        }
        out
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let text = if out.stderr.is_empty() {
            out.stdout
        } else {
            out.stderr
        };
        Err(String::from_utf8_lossy(&text).trim().to_string())
    }
}

impl Workspace {
    fn git_status(&mut self) {
        self.branch = git(&self.root, &["branch", "--show-current"])
            .map(|b| b.trim().to_string())
            .unwrap_or_default();
        let status = git(&self.root, &["status", "--porcelain", "-z", "-uall"]).unwrap_or_default();
        self.changed = status
            .split('\0')
            .filter(|l| l.as_bytes().get(2) == Some(&b' '))
            .map(|l| self.root.join(&l[3..]))
            .collect();
    }

    fn commit(&mut self, message: &str) {
        if message.trim().is_empty() {
            self.message = "Commit mesajı boş".into();
            return;
        }
        let result = git(&self.root, &["add", "-A"])
            .and_then(|_| git(&self.root, &["commit", "-m", message]));
        self.message = match result {
            Ok(_) => "Commit atıldı".into(),
            Err(e) => e,
        };
        self.git_status();
    }

    fn push(&mut self, cx: &mut Context<Self>) {
        self.message = "Push ediliyor...".into();
        let root = self.root.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { git(&root, &["push"]) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.message = match result {
                    Ok(_) => "Push tamam".into(),
                    Err(e) => e,
                };
                cx.notify();
            });
        })
        .detach();
    }
}

impl Workspace {
    fn sync_lsp(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).cloned() else {
            return;
        };
        let (path, text) = {
            let e = tab.read(cx);
            (e.path.clone(), e.saved_text().clone())
        };
        if !path.ends_with(".rs") {
            return;
        }
        let Ok(path) = Path::new(&path).canonicalize() else {
            return;
        };
        if self.lsp.is_none() {
            match crate::lsp::Lsp::start(&self.root) {
                Ok(lsp) => {
                    let changed = lsp.changed.clone();
                    self.lsp = Some(lsp);
                    cx.spawn(async move |this, cx| {
                        loop {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(100))
                                .await;
                            let alive = this.update(cx, |_, cx| {
                                if changed.swap(false, std::sync::atomic::Ordering::Relaxed) {
                                    cx.notify();
                                }
                            });
                            if alive.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                }
                Err(e) => self.message = format!("LSP açılamadı: {e}"),
            }
        }
        if let Some(lsp) = &mut self.lsp {
            lsp.sync(&path, &text);
            if let Some((text, line, column)) = tab.update(cx, |e, _| e.completion_request()) {
                lsp.complete(&path, &text, line, column);
            }
            if let Some(items) = lsp.take_items() {
                tab.update(cx, |e, cx| {
                    e.set_completions(items);
                    cx.notify();
                });
            }
            let diags = lsp.diags(&path);
            tab.update(cx, |e, cx| {
                if e.diags != diags {
                    e.diags = diags;
                    cx.notify();
                }
            });
        }
    }
}
