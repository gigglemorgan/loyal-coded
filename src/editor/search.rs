use super::*;

#[derive(Default)]
pub(super) struct Find {
    query: String,
    replace: String,
    in_replace: bool,
    show_replace: bool,
    typing: bool,
    case: bool,
    word: bool,
}

impl Editor {
    pub(super) fn matches(&self) -> Vec<usize> {
        let Some(f) = &self.find else { return vec![] };
        let fold = |c: char| {
            if f.case {
                c
            } else {
                c.to_lowercase().next().unwrap_or(c)
            }
        };
        let text: Vec<char> = self.text.chars().map(fold).collect();
        let q: Vec<char> = f.query.chars().map(fold).collect();
        let is_word = |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || *c == '_');
        let (mut out, mut i) = (vec![], 0);
        while !q.is_empty() && i + q.len() <= text.len() {
            let inside = f.word
                && (is_word(i.checked_sub(1).and_then(|p| text.get(p)))
                    || is_word(text.get(i + q.len())));
            if text[i..i + q.len()] == q[..] && !inside {
                out.push(i);
                i += q.len();
            } else {
                i += 1;
            }
        }
        out
    }

    fn query_len(&self) -> usize {
        self.find.as_ref().map_or(0, |f| f.query.chars().count())
    }

    fn select_match(&mut self, i: usize) {
        self.anchor = i;
        self.cursor = i + self.query_len();
        let line = self.text.char_to_line(i);
        self.top = line.saturating_sub(10) as f32;
        self.follow = true;
    }

    fn step(&mut self, forward: bool) {
        let found = self.matches();
        let (a, b) = self.selection();
        let next = if forward {
            found.iter().find(|i| **i >= b).or(found.first())
        } else {
            found.iter().rev().find(|i| **i < a).or(found.last())
        };
        if let Some(&i) = next {
            self.select_match(i);
        }
    }

    // Yazdıkça bulunduğun yerden itibaren ara
    fn live(&mut self) {
        let found = self.matches();
        let a = self.selection().0;
        if let Some(&i) = found.iter().find(|i| **i >= a).or(found.first()) {
            self.select_match(i);
        }
    }

    fn replace_one(&mut self) {
        let (a, b) = self.selection();
        let Some(with) = self.find.as_ref().map(|f| f.replace.clone()) else {
            return;
        };
        if b - a == self.query_len() && self.matches().contains(&a) {
            self.replace(a, b, &with);
        }
        self.step(true);
    }

    fn replace_all(&mut self) {
        let found = self.matches();
        let Some(with) = self.find.as_ref().map(|f| f.replace.clone()) else {
            return;
        };
        if found.is_empty() {
            return;
        }
        let (len, at) = (self.query_len(), self.cursor);
        let mut new = self.text.clone();
        for &i in found.iter().rev() {
            new.remove(i..i + len);
            new.insert(i, &with);
        }
        self.replace(0, self.text.len_chars(), &new.to_string());
        self.move_to(at, false);
    }

    pub(super) fn stop_typing(&mut self) {
        if let Some(f) = &mut self.find {
            f.typing = false;
        }
    }

    fn open_find(&mut self, replace: bool) {
        let (a, b) = self.selection();
        let picked = self.text.slice(a..b).to_string();
        let f = self.find.get_or_insert_with(Find::default);
        if !picked.is_empty() && !picked.contains('\n') {
            f.query = picked;
        }
        f.typing = true;
        f.in_replace = false;
        f.show_replace |= replace;
    }

    // true dönerse tuş arama kutusu tarafından kullanıldı
    pub(super) fn find_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let k = &ev.keystroke;
        let ctrl = k.modifiers.control;
        let key = k.key.to_lowercase();
        if ctrl && !k.modifiers.shift && (key == "f" || key == "h") {
            self.open_find(key == "h");
        } else if self.find.is_none() {
            return false;
        } else if key == "escape" {
            self.find = None;
        } else {
            let typing = self.find.as_ref().is_some_and(|f| f.typing);
            if !typing || (ctrl && !["a", "c", "x", "v", "z", "y"].contains(&key.as_str())) {
                return false;
            }
            if key == "enter" {
                if self.find.as_ref().is_some_and(|f| f.in_replace) {
                    self.replace_one();
                } else {
                    self.step(!k.modifiers.shift);
                }
            } else if let Some(f) = &mut self.find {
                let field = if f.in_replace {
                    &mut f.replace
                } else {
                    &mut f.query
                };
                let mut changed = true;
                match key.as_str() {
                    "tab" => {
                        f.in_replace = f.show_replace && !f.in_replace;
                        changed = false;
                    }
                    "backspace" => {
                        field.pop();
                    }
                    "v" if ctrl => {
                        if let Some(s) = cx.read_from_clipboard().and_then(|i| i.text()) {
                            field.push_str(&s.replace('\n', " "));
                        }
                    }
                    _ => match &k.key_char {
                        Some(s) if !ctrl => field.push_str(s),
                        _ => changed = false,
                    },
                }
                if changed && !f.in_replace {
                    self.live();
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
        true
    }

    pub(super) fn mark_matches(
        &self,
        mut body: Div,
        found: &[usize],
        s: &str,
        start: usize,
    ) -> Div {
        let len = s.chars().count();
        let x = |n: usize| s.chars().take(n).map(width).sum::<usize>() as f32 * self.char_w;
        for &i in found.iter().filter(|i| **i >= start && **i < start + len) {
            let from = x(i - start);
            let to = x(i - start + self.query_len());
            let color = if i == self.selection().0 {
                0x9e6a03
            } else {
                0x613214
            };
            body = body.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(from))
                    .w(px(to - from))
                    .h_full()
                    .bg(rgb(color)),
            );
        }
        body
    }

    fn button(
        &self,
        label: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        act: fn(&mut Editor),
    ) -> Div {
        div()
            .px_2()
            .cursor_pointer()
            .bg(rgb(if on { 0x094771 } else { 0x333333 }))
            .hover(|s| s.bg(rgb(0x45494e)))
            .child(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    act(this);
                    cx.notify();
                }),
            )
    }

    fn field(
        &self,
        text: &str,
        hint: &str,
        active: bool,
        second: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let shown = match (text.is_empty(), active) {
            (true, false) => hint.to_string(),
            (_, true) => format!("{text}|"),
            _ => text.to_string(),
        };
        div()
            .w(px(220.0))
            .px_2()
            .overflow_hidden()
            .whitespace_nowrap()
            .bg(rgb(0x3c3c3c))
            .border_1()
            .border_color(rgb(if active { 0x007acc } else { 0x3c3c3c }))
            .child(shown)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    if let Some(f) = &mut this.find {
                        f.typing = true;
                        f.in_replace = second;
                    }
                    cx.notify();
                }),
            )
    }

    pub(super) fn bar(&self, cx: &mut Context<Self>) -> Option<Deferred> {
        let f = self.find.as_ref()?;
        let found = self.matches();
        let a = self.selection().0;
        let count = match found.iter().position(|i| *i == a) {
            _ if found.is_empty() => "No results".to_string(),
            Some(i) => format!("{}/{}", i + 1, found.len()),
            None => format!("?/{}", found.len()),
        };
        let arrow = if f.show_replace { "▾" } else { "▸" };

        let top = div()
            .flex()
            .gap_1()
            .child(self.button(arrow, false, cx, |e| {
                if let Some(f) = &mut e.find {
                    f.show_replace = !f.show_replace;
                    f.in_replace = false;
                }
            }))
            .child(self.field(&f.query, "Find", f.typing && !f.in_replace, false, cx))
            .child(self.button("Aa", f.case, cx, |e| {
                if let Some(f) = &mut e.find {
                    f.case = !f.case;
                }
            }))
            .child(self.button("ab", f.word, cx, |e| {
                if let Some(f) = &mut e.find {
                    f.word = !f.word;
                }
            }))
            .child(div().w(px(90.0)).px_1().child(count))
            .child(self.button("↑", false, cx, |e| e.step(false)))
            .child(self.button("↓", false, cx, |e| e.step(true)))
            .child(self.button("×", false, cx, |e| e.find = None));

        let mut panel = div()
            .absolute()
            .top_0()
            .right(px(16.0))
            .p_1()
            .flex()
            .flex_col()
            .gap_1()
            .occlude()
            .bg(rgb(0x252526))
            .border_1()
            .border_color(rgb(0x454545))
            .child(top);

        if f.show_replace {
            panel = panel.child(
                div()
                    .flex()
                    .gap_1()
                    .pl(px(28.0))
                    .child(self.field(&f.replace, "Replace", f.typing && f.in_replace, true, cx))
                    .child(self.button("Replace", false, cx, |e| e.replace_one()))
                    .child(self.button("All", false, cx, |e| e.replace_all())),
            );
        }
        Some(deferred(panel))
    }
}
