//! Sage — gpui interface. Every frame the UI is built into a display list
//! (shapes, labels, hit regions), then painted into canvases.


mod actions;
mod app;
mod clip;
mod consts;
mod display_list;
mod math;
mod prelude;
mod theme;
mod view;

use crate::prelude::*;

fn main() {
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1600.0), px(900.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Maximized(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("Sage".into()), ..Default::default() }),
                ..Default::default()
            },
            |_window, cx| cx.new(|cx| Blender::new(cx)),
        )
        .unwrap();
        cx.activate(true);
    });
}
