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
            |window, cx| {
                let view = cx.new(|cx| Blender::new(cx));
                // The window's close button asks like File > Quit does: with unsaved changes only a second try closes.
                let v = view.clone();
                window.on_window_should_close(cx, move |_window, cx| {
                    v.update(cx, |b, cx| {
                        cx.notify();
                        b.discard_confirmed("Close")
                    })
                });
                view
            },
        )
        .unwrap();
        cx.activate(true);
    });
}
