use super::*;
use crate::lsp::Item;

#[derive(Default)]
pub(super) struct Comp {
    want: bool,
    start: usize, // tamamlanan kelimenin başı
    items: Vec<Item>,
    selected: usize,
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Editor {
    fn word_start(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && ident(self.text.char(i - 1)) {
            i -= 1;
        }
        i
    }

    // İstek varsa: güncel metin, satır, UTF-16 sütunu
    pub(crate) fn completion_request(&mut self) -> Option<(Rope, usize, usize)> {
        if !std::mem::take(&mut self.comp.want) {
            return None;
        }
        self.comp.start = self.word_start();
        self.comp.items.clear();
        let line = self.text.char_to_line(self.cursor);
        let column = self
            .text
            .slice(self.text.line_to_char(line)..self.cursor)
            .len_utf16_cu();
        Some((self.text.clone(), line, column))
    }

    pub(crate) fn set_completions(&mut self, mut items: Vec<Item>) {
        items.sort_by(|a, b| a.sort.cmp(&b.sort));
        self.comp.items = items;
        self.comp.selected = 0;
    }

    fn visible_items(&self) -> Vec<&Item> {
        if self.comp.items.is_empty() || self.cursor < self.comp.start {
            return vec![];
        }
        let typed = self.text.slice(self.comp.start..self.cursor).to_string();
        if !typed.chars().all(ident) {
            return vec![];
        }
        let typed = typed.to_lowercase();
        self.comp
            .items
            .iter()
            .filter(|i| i.filter.to_lowercase().starts_with(&typed))
            .collect()
    }

    pub(super) fn comp_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = &ev.keystroke;
        let ctrl = k.modifiers.control;
        if ctrl && k.key == "space" {
            self.comp.want = true;
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        let shown: Vec<String> = self
            .visible_items()
            .iter()
            .map(|i| i.insert.clone())
            .collect();
        if !shown.is_empty() && !ctrl {
            let last = shown.len() - 1;
            let selected = self.comp.selected.min(last);
            match k.key.as_str() {
                "up" => self.comp.selected = selected.saturating_sub(1),
                "down" => self.comp.selected = (selected + 1).min(last),
                "escape" => self.comp.items.clear(),
                "enter" | "tab" => {
                    self.replace(self.comp.start, self.cursor, &shown[selected]);
                    self.comp.items.clear();
                    self.follow = true;
                }
                "left" | "right" | "home" | "end" => {
                    self.comp.items.clear();
                    return false;
                }
                key => {
                    self.comp.selected = 0;
                    if key != "backspace"
                        && k.key_char.as_ref().is_some_and(|s| !s.chars().all(ident))
                    {
                        self.comp.items.clear();
                        self.comp.want = k.key_char.as_deref() == Some(".");
                    }
                    return false;
                }
            }
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        if ctrl {
            self.comp.items.clear();
        } else if k.key_char.as_deref() == Some(".") {
            self.comp.want = true;
        }
        false
    }

    pub(super) fn popup(&self) -> Option<Deferred> {
        let items = self.visible_items();
        if items.is_empty() {
            return None;
        }
        let selected = self.comp.selected.min(items.len() - 1);
        let first = selected.saturating_sub(7);
        let line = self.text.char_to_line(self.comp.start);
        let col: usize = self
            .text
            .slice(self.text.line_to_char(line)..self.comp.start)
            .chars()
            .map(width)
            .sum();
        let row = line as f32 - self.top.floor() + 1.0;
        let rows = items
            .iter()
            .enumerate()
            .skip(first)
            .take(8)
            .map(|(i, item)| {
                div()
                    .px_2()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .bg(rgb(if i == selected { 0x094771 } else { 0x252526 }))
                    .child(item.label.clone())
            });
        Some(deferred(
            div()
                .absolute()
                .left(px(PAD + GUTTER + col as f32 * self.char_w))
                .top(px(PAD + row * LINE_H))
                .w(px(360.0))
                .flex()
                .flex_col()
                .occlude()
                .bg(rgb(0x252526))
                .border_1()
                .border_color(rgb(0x454545))
                .children(rows),
        ))
    }
}
