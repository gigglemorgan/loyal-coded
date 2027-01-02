mod completion;
mod search;
use crate::highlight::{highlight, styled};
use gpui::*;
use ropey::Rope;

const FONT: &str = "DejaVu Sans Mono";
const SIZE: f32 = 15.0;
const LINE_H: f32 = 22.0;
const GUTTER: f32 = 56.0;
const PAD: f32 = 8.0;
pub const SIDEBAR: f32 = 240.0;
pub const TABS: f32 = 32.0;

pub struct Editor {
    comp: completion::Comp,
    pub diags: Vec<crate::lsp::Diag>,
    pub bottom: f32,
    find: Option<search::Find>,
    pub focus: FocusHandle,
    text: Rope,
    saved: Rope,
    pub path: String,
    status: String,
    cursor: usize,
    anchor: usize, // seçimin başladığı yer
    top: f32,      // ilk görünen satır
    follow: bool,  // ekran imleci takip etsin mi
    char_w: f32,
    undo: Vec<(Rope, usize)>,
    redo: Vec<(Rope, usize)>,
}

// Ekrandaki sütun (tab = 4 boşluk)
fn width(c: char) -> usize {
    if c == '\t' { 4 } else { 1 }
}

impl Editor {
    pub fn new(path: String, content: &str, focus: FocusHandle) -> Self {
        let text = Rope::from_str(content);
        Self {
            focus,
            saved: text.clone(),
            text,
            path,
            status: String::new(),
            cursor: 0,
            anchor: 0,
            top: 0.0,
            follow: true,
            char_w: 9.0,
            find: None,
            bottom: 0.0,
            diags: vec![],
            comp: Default::default(),
            undo: vec![],
            redo: vec![],
        }
    }

    pub fn dirty(&self) -> bool {
        self.text != self.saved
    }
    fn line_str(&self, i: usize) -> String {
        self.text
            .line(i)
            .chars()
            .take_while(|c| *c != '\n' && *c != '\r')
            .collect()
    }

    fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }

    fn move_to(&mut self, at: usize, select: bool) {
        self.cursor = at.min(self.text.len_chars());
        if !select {
            self.anchor = self.cursor;
        }
    }

    // Tüm değişiklikler buradan geçer: [a, b) aralığını s ile değiştirir
    fn replace(&mut self, a: usize, b: usize, s: &str) {
        if a == b && s.is_empty() {
            return;
        }
        self.undo.push((self.text.clone(), self.cursor));
        self.redo.clear();
        self.text.remove(a..b);
        self.text.insert(a, s);
        self.move_to(a + s.chars().count(), false);
    }

    fn history(&mut self, is_undo: bool) {
        let (from, to) = if is_undo {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some((text, cursor)) = from.pop() {
            to.push((std::mem::replace(&mut self.text, text), self.cursor));
            self.move_to(cursor, false);
        }
    }

    // Fare konumunu karakter konumuna çevirir
    fn index_at(&self, p: Point<Pixels>) -> usize {
        let row = (self.top.floor() + (f32::from(p.y) - TABS - PAD) / LINE_H).max(0.0) as usize;
        let row = row.min(self.text.len_lines() - 1);
        let target = ((f32::from(p.x) - SIDEBAR - PAD - GUTTER) / self.char_w)
            .round()
            .max(0.0) as usize;
        let (mut col, mut chars) = (0, 0);
        for c in self.line_str(row).chars() {
            if col >= target {
                break;
            }
            col += width(c);
            chars += 1;
        }
        self.text.line_to_char(row) + chars
    }

    fn key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.comp_key(ev, cx) {
            return;
        }
        if self.find_key(ev, cx) {
            return;
        }
        let k = &ev.keystroke;
        let shift = k.modifiers.shift;
        let (a, b) = self.selection();
        let line = self.text.char_to_line(self.cursor);
        let col = self.cursor - self.text.line_to_char(line);
        self.status.clear();
        self.follow = true;

        if k.modifiers.control {
            match k.key.to_lowercase().as_str() {
                "s" => match std::fs::write(&self.path, self.text.to_string()) {
                    Ok(()) => {
                        self.saved = self.text.clone();
                        self.status = "Kaydedildi".into();
                    }
                    Err(e) => self.status = format!("Kaydedilemedi: {e}"),
                },
                "a" => {
                    self.anchor = 0;
                    self.cursor = self.text.len_chars();
                }
                key @ ("c" | "x") if a != b => {
                    let s = self.text.slice(a..b).to_string();
                    cx.write_to_clipboard(ClipboardItem::new_string(s));
                    if key == "x" {
                        self.replace(a, b, "");
                    }
                }
                "v" => {
                    if let Some(s) = cx.read_from_clipboard().and_then(|i| i.text()) {
                        self.replace(a, b, &s);
                    }
                }
                "z" => self.history(!shift),
                "y" => self.history(false),
                _ => {}
            }
        } else {
            match k.key.as_str() {
                "left" => self.move_to(self.cursor.saturating_sub(1), shift),
                "right" => self.move_to(self.cursor + 1, shift),
                "up" | "down" => {
                    let t = if k.key == "up" {
                        line.saturating_sub(1)
                    } else {
                        (line + 1).min(self.text.len_lines() - 1)
                    };
                    let to = self.text.line_to_char(t) + col.min(self.line_str(t).chars().count());
                    self.move_to(to, shift);
                }
                "home" => self.move_to(self.cursor - col, shift),
                "end" => {
                    let to = self.cursor - col + self.line_str(line).chars().count();
                    self.move_to(to, shift);
                }
                "backspace" if a == b => self.replace(a.saturating_sub(1), b, ""),
                "delete" if a == b => self.replace(a, (b + 1).min(self.text.len_chars()), ""),
                "backspace" | "delete" => self.replace(a, b, ""),
                "enter" => self.replace(a, b, "\n"),
                "tab" => self.replace(a, b, "    "),
                _ => {
                    if let Some(s) = &k.key_char {
                        self.replace(a, b, s);
                    }
                }
            }
        }
        cx.notify();
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ts = window.text_system();
        let font_id = ts.resolve_font(&font(FONT));
        if let Ok(adv) = ts.advance(font_id, px(SIZE), 'm') {
            self.char_w = f32::from(adv.width);
        }

        let height = f32::from(window.viewport_size().height) - TABS - self.bottom;
        let visible = ((height / LINE_H) as usize).saturating_sub(2).max(1);
        let current = self.text.char_to_line(self.cursor);
        if self.follow {
            let c = current as f32;
            self.top = self.top.min(c).max(c + 1.0 - visible as f32);
        }

        let (a, b) = self.selection();
        let found = self.matches();
        let first = self.top as usize;
        let colors = highlight(&self.path, &self.text.to_string());
        let end = (first + visible + 1).min(self.text.len_lines());
        let lines = (first..end).map(|i| {
            let s = self.line_str(i);
            let start = self.text.line_to_char(i);
            let len = s.chars().count();
            // n'inci karakterin piksel konumu
            let x = |n: usize| s.chars().take(n).map(width).sum::<usize>() as f32 * self.char_w;

            let mut body = div().relative().flex_1().h(px(LINE_H));
            if a < b && a <= start + len && b > start {
                let from = x(a.saturating_sub(start));
                let mut to = x((b - start).min(len));
                if b > start + len {
                    to += self.char_w; // satır sonu da seçili
                }
                body = body.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(from))
                        .w(px(to - from))
                        .h_full()
                        .bg(rgb(0x264f78)),
                );
            }
            body = self.mark_matches(body, &found, &s, start);
            body = self.mark_diags(body, i, &s);
            body = body.child(styled(&s, colors.get(i)));
            if i == current {
                body = body.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(x(self.cursor - start)))
                        .w(px(2.0))
                        .h_full()
                        .bg(rgb(0x58a6ff)),
                );
            }
            div()
                .flex()
                .h(px(LINE_H))
                .whitespace_nowrap()
                .child(
                    div()
                        .w(px(GUTTER))
                        .text_color(rgb(0x6e7681))
                        .child(format!("{}", i + 1)),
                )
                .child(body)
        });

        let mark = if self.text != self.saved { "●" } else { "" };
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .relative()
            .children(self.bar(cx))
            .children(self.popup())
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xd4d4d4))
            .font_family(FONT)
            .text_size(px(SIZE))
            .line_height(px(LINE_H))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .p(px(PAD))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            this.stop_typing();
                            let at = this.index_at(ev.position);
                            this.move_to(at, ev.modifiers.shift);
                            this.follow = true;
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        if ev.dragging() {
                            let at = this.index_at(ev.position);
                            this.move_to(at, true);
                            this.follow = true;
                            cx.notify();
                        }
                    }))
                    .on_scroll_wheel(cx.listener(|this, ev: &ScrollWheelEvent, _, cx| {
                        let dy = f32::from(ev.delta.pixel_delta(px(LINE_H)).y);
                        let max = (this.text.len_lines() - 1) as f32;
                        this.top = (this.top - dy / LINE_H).clamp(0.0, max);
                        this.follow = false;
                        cx.notify();
                    }))
                    .children(lines),
            )
            .child(
                div()
                    .px_2()
                    .bg(rgb(0x007acc))
                    .text_color(rgb(0xffffff))
                    .child(format!(
                        "{} {}  {}",
                        self.path,
                        mark,
                        if self.status.is_empty() {
                            self.diag_at_cursor()
                        } else {
                            self.status.clone()
                        }
                    )),
            )
    }
}

impl Editor {
    pub fn save(&mut self) {
        match std::fs::write(&self.path, self.text.to_string()) {
            Ok(()) => {
                self.saved = self.text.clone();
                self.status = "Kaydedildi".into();
            }
            Err(e) => self.status = format!("Kaydedilemedi: {e}"),
        }
    }
}

impl Editor {
    pub fn goto_line(&mut self, line: usize) {
        let line = line.saturating_sub(1).min(self.text.len_lines() - 1);
        self.move_to(self.text.line_to_char(line), false);
        self.top = line.saturating_sub(10) as f32;
        self.follow = true;
    }
}

impl Editor {
    pub fn saved_text(&self) -> &Rope {
        &self.saved
    }

    fn mark_diags(&self, mut body: Div, line: usize, s: &str) -> Div {
        // UTF-16 sütununu ekrandaki piksele çevirir
        let x = |column: usize| {
            let (mut units, mut cols) = (0, 0);
            for c in s.chars() {
                if units >= column {
                    break;
                }
                units += c.len_utf16();
                cols += width(c);
            }
            cols as f32 * self.char_w
        };
        for d in self
            .diags
            .iter()
            .filter(|d| d.line <= line && line <= d.end_line)
        {
            let from = if line == d.line { x(d.start) } else { 0.0 };
            let to = if line == d.end_line {
                x(d.end)
            } else {
                x(usize::MAX)
            };
            let color = if d.error { 0xf14c4c } else { 0xcca700 };
            body = body.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(from))
                    .w(px((to - from).max(self.char_w)))
                    .h(px(2.0))
                    .bg(rgb(color)),
            );
        }
        body
    }

    fn diag_at_cursor(&self) -> String {
        let line = self.text.char_to_line(self.cursor);
        self.diags
            .iter()
            .find(|d| d.line <= line && line <= d.end_line)
            .map_or_else(String::new, |d| d.message.clone())
    }
}
