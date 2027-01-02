use crate::editor::SIDEBAR;
use gpui::*;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub const HEIGHT: f32 = 260.0;
const LINE: f32 = 18.0;

pub struct Terminal {
    pub focus: FocusHandle,
    pub dead: Arc<AtomicBool>,
    parser: Arc<Mutex<vt100::Parser>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    size: (u16, u16),
}

fn pty_size(rows: u16, cols: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn color(c: vt100::Color) -> u32 {
    const BASE: [u32; 16] = [
        0x6e7681, 0xf14c4c, 0x23d18b, 0xe5e510, 0x3b8eea, 0xd670d6, 0x29b8db, 0xe5e5e5, 0x808080,
        0xff6e6e, 0x5af78e, 0xf5f543, 0x6cb6ff, 0xff92df, 0x9aedfe, 0xffffff,
    ];
    match c {
        vt100::Color::Default => 0xd4d4d4,
        vt100::Color::Rgb(r, g, b) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
        vt100::Color::Idx(i) if i < 16 => BASE[i as usize],
        vt100::Color::Idx(i) if i >= 232 => (8 + 10 * (i as u32 - 232)) * 0x010101,
        vt100::Color::Idx(i) => {
            let n = i as u32 - 16;
            let v = |x: u32| if x == 0 { 0 } else { 55 + 40 * x };
            v(n / 36) << 16 | v(n / 6 % 6) << 8 | v(n % 6)
        }
    }
}

impl Terminal {
    pub fn open(
        dir: &std::path::Path,
        cx: &mut App,
    ) -> Result<Entity<Self>, Box<dyn std::error::Error>> {
        let pair = native_pty_system().openpty(pty_size(14, 80))?;
        let mut cmd = CommandBuilder::new(std::env::var("SHELL").unwrap_or_else(|_| "bash".into()));
        cmd.cwd(dir.canonicalize()?);
        cmd.env("TERM", "xterm-256color");
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader()?;
        let writer = Arc::new(Mutex::new(pair.master.take_writer()?));
        let parser = Arc::new(Mutex::new(vt100::Parser::new(14, 80, 0)));
        let changed = Arc::new(AtomicBool::new(false));
        let dead = Arc::new(AtomicBool::new(false));

        let (p, w, c, d) = (
            parser.clone(),
            writer.clone(),
            changed.clone(),
            dead.clone(),
        );
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                let data = &buf[..n];
                let Ok(mut parser) = p.lock() else { break };
                parser.process(data);
                // fish gibi kabuklar terminale soru sorup cevap bekler
                let has = |q: &[u8]| data.windows(q.len()).any(|x| x == q);
                if let Ok(mut out) = w.lock() {
                    if has(b"\x1b[c") || has(b"\x1b[0c") {
                        let _ = out.write_all(b"\x1b[?62;22c");
                    }
                    if has(b"\x1b[6n") {
                        let (row, col) = parser.screen().cursor_position();
                        let _ = write!(out, "\x1b[{};{}R", row + 1, col + 1);
                    }
                }
                c.store(true, Ordering::Relaxed);
            }
            d.store(true, Ordering::Relaxed);
            c.store(true, Ordering::Relaxed);
        });

        Ok(cx.new(|cx| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(30))
                        .await;
                    let alive = this.update(cx, |_, cx| {
                        if changed.swap(false, Ordering::Relaxed) {
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
            Terminal {
                focus: cx.focus_handle(),
                dead,
                parser,
                writer,
                master: pair.master,
                child,
                size: (14, 80),
            }
        }))
    }

    fn send(&self, bytes: &[u8]) {
        if let Ok(mut w) = self.writer.lock() {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
    }

    fn key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let ctrl = k.modifiers.control;
        let key = k.key.to_lowercase();
        if ctrl && key == "j" {
            return;
        }
        cx.stop_propagation();
        if ctrl && k.modifiers.shift && key == "v" {
            if let Some(s) = cx.read_from_clipboard().and_then(|i| i.text()) {
                self.send(s.as_bytes());
            }
            return;
        }
        if ctrl && key.len() == 1 && key.as_bytes()[0].is_ascii_lowercase() {
            return self.send(&[key.as_bytes()[0] & 0x1f]);
        }
        let seq = match key.as_str() {
            "enter" => "\r",
            "backspace" => "\x7f",
            "tab" => "\t",
            "escape" => "\x1b",
            "up" => "\x1b[A",
            "down" => "\x1b[B",
            "right" => "\x1b[C",
            "left" => "\x1b[D",
            "home" => "\x1b[H",
            "end" => "\x1b[F",
            "delete" => "\x1b[3~",
            _ => k.key_char.as_deref().unwrap_or(""),
        };
        self.send(seq.as_bytes());
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ts = window.text_system();
        let id = ts.resolve_font(&font("DejaVu Sans Mono"));
        let char_w = ts
            .advance(id, px(14.0), 'm')
            .map_or(8.4, |a| f32::from(a.width));
        let width = f32::from(window.viewport_size().width) - SIDEBAR - 16.0;
        let size = (
            ((HEIGHT - 8.0) / LINE) as u16,
            (width / char_w).max(20.0) as u16,
        );

        let mut rows = vec![];
        if let Ok(mut parser) = self.parser.lock() {
            if size != self.size {
                self.size = size;
                parser.screen_mut().set_size(size.0, size.1);
                let _ = self.master.resize(pty_size(size.0, size.1));
            }
            let screen = parser.screen();
            let cursor = screen.cursor_position();
            for r in 0..size.0 {
                let mut text = String::new();
                let mut marks: Vec<(std::ops::Range<usize>, HighlightStyle)> = vec![];
                for c in 0..size.1 {
                    let Some(cell) = screen.cell(r, c) else {
                        continue;
                    };
                    if cell.is_wide_continuation() {
                        continue;
                    }
                    let start = text.len();
                    text.push_str(&cell.contents());
                    if text.len() == start {
                        text.push(' ');
                    }
                    let style = HighlightStyle {
                        color: Some(rgb(color(cell.fgcolor())).into()),
                        ..Default::default()
                    };
                    marks.push((start..text.len(), style));
                }
                let mut row = div().relative().h(px(LINE)).whitespace_nowrap();
                if r == cursor.0 {
                    row = row.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(cursor.1 as f32 * char_w))
                            .w(px(2.0))
                            .h_full()
                            .bg(rgb(0x58a6ff)),
                    );
                }
                rows.push(row.child(StyledText::new(text).with_highlights(marks)));
            }
        }

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .flex_none()
            .h(px(HEIGHT))
            .overflow_hidden()
            .px_2()
            .border_t_1()
            .border_color(rgb(0x454545))
            .font_family("DejaVu Sans Mono")
            .text_size(px(14.0))
            .line_height(px(LINE))
            .children(rows)
    }
}
