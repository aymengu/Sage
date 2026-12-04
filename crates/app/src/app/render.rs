use crate::prelude::*;

impl Render for Blender {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t_render = Instant::now();
        let sz = window.viewport_size();
        let s = self.ui;
        let (w, h) = (f32::from(sz.width) / s, f32::from(sz.height) / s);
        self.tick(window);
        self.bench_step(window, cx);
        self.live_step(window);
        self.gpu.scale = window.scale_factor() * s;
        if self.poll_import() | self.poll_file() {
            window.request_animation_frame();
        }
        let title = self.window_title();
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        self.gpu_prepare();
        self.begin_frame();
        let span_build = super::bench::span("build");
        let mut dl = self.build(w, h);
        drop(span_build);
        self.end_frame();
        if self.gpu.settling {
            window.request_animation_frame();
        }
        for old in std::mem::take(&mut self.gpu.retired).into_iter().chain(self.take_retired_overlay_images()) {
            let _ = window.drop_image(old);
        }
        self.hits = std::mem::take(&mut dl.hits);

        let mut root = div()
            .relative()
            .size_full()
            .bg(c(0x181818))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _w, cx| {
                this.on_key(e, cx);
                cx.notify();
            }))
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _w, cx| {
                this.on_key_up(e);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                this.on_down(e, cx);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                this.on_down(e, cx);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                this.on_down(e, cx);
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Navigate(NavigationDirection::Back), cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                this.on_mouse4(e);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, e: &MouseUpEvent, _w, cx| {
                this.on_up(e);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Middle, cx.listener(|this, e: &MouseUpEvent, _w, cx| {
                this.on_up(e);
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _w, cx| {
                this.on_move(e);
                cx.notify();
            }))
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _w, cx| {
                this.on_scroll(e);
                cx.notify();
            }));

        for layer in dl.layers {
            let prims = layer.prims;
            root = root.child(
                canvas(
                    |_b: Bounds<Pixels>, _w: &mut Window, _c: &mut App| (),
                    move |b: Bounds<Pixels>, _: (), win: &mut Window, _c: &mut App| {
                        let _s = super::bench::span("paint");
                        paint_prims(&prims, b.origin, s, win)
                    },
                )
                .absolute()
                .size_full(),
            );
            for l in layer.lbls {
                root = root.child(lbl_div(l, s));
            }
        }
        self.live.last_cpu = t_render.elapsed().as_secs_f64() * 1e3;
        root
    }
}
