use crate::editor::{Editor, SIDEBAR, TABS};
use gpui::*;
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

pub struct Workspace {
    root: PathBuf,
    expanded: HashSet<PathBuf>,
    rows: Vec<(PathBuf, usize, bool)>, // yol, derinlik, klasör mü
    tabs: Vec<Entity<Editor>>,
    active: usize,
    message: String,
    closing: Option<usize>, // kaydedilmemiş sekme için onay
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
    items.sort_by_key(|(p, is_dir)| (!is_dir, p.clone())); // önce klasörler
    for (path, is_dir) in items {
        out.push((path.clone(), depth, is_dir));
        if is_dir && open.contains(&path) {
            list(&path, depth + 1, open, out);
        }
    }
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
        };
        this.refresh();
        if let Some(f) = file {
            this.open(f, cx);
        }
        this
    }

    fn refresh(&mut self) {
        self.rows.clear();
        list(&self.root, 0, &self.expanded, &mut self.rows);
    }

    fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        // "./a.rs" ile "a.rs" aynı sekme sayılsın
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
        if let Some(tab) = self.tabs.get(self.active) {
            let focus = tab.read(cx).focus.clone();
            window.focus(&focus, cx);
        }
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if !k.modifiers.control || self.tabs.is_empty() {
            return;
        }
        match k.key.as_str() {
            "tab" => self.active = (self.active + 1) % self.tabs.len(),
            "w" => {
                let i = self.active;
                if self.tabs[i].read(cx).dirty() && self.closing != Some(i) {
                    self.closing = Some(i);
                    self.message = "Kaydedilmedi! Yine Ctrl+W: kapat".into();
                } else {
                    self.tabs.remove(i);
                    self.active = i.min(self.tabs.len().saturating_sub(1));
                    self.closing = None;
                    self.message.clear();
                }
            }
            _ => return,
        }
        self.focus_active(window, cx);
        cx.notify();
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
                    .child(format!("{icon}{}", name(&path)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if is_dir {
                            if !this.expanded.remove(&path) {
                                this.expanded.insert(path.clone());
                            }
                            this.refresh();
                        } else {
                            this.open(path.clone(), cx);
                            this.focus_active(window, cx);
                        }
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

        div()
            .on_key_down(cx.listener(Self::key))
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
                            .child(self.message.clone()),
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
                            .children(self.tabs.get(self.active).cloned()),
                    ),
            )
    }
}
