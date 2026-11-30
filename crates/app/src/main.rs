//! Blender 6.0 UI — gpui port. Every frame the UI is built into a display list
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
        let bounds = Bounds::centered(None, size(px(1293.0), px(727.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some("Blender 6.0 UI".into()), ..Default::default() }),
                ..Default::default()
            },
            |_window, cx| cx.new(|cx| Blender::new(cx)),
        )
        .unwrap();
        cx.activate(true);
    });
}
