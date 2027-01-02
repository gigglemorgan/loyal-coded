mod editor;
mod highlight;
mod lsp;
mod terminal;
mod workspace;

use gpui::*;
use workspace::Workspace;

fn main() {
    let arg = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));

    gpui_platform::application().run(move |cx: &mut App| {
        cx.open_window(WindowOptions::default(), |window, cx| {
            let view = cx.new(|cx| Workspace::new(arg.clone(), cx));
            view.update(cx, |w, cx| w.focus_active(window, cx));
            view
        })
        .unwrap();
        cx.activate(true);
    });
}
