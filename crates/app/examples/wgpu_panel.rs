//! SPIKE: can gpui host a wgpu-rendered viewport?
//!
//! Renders a cube with `forge-render` every frame, converts RGBA -> BGRA, wraps it in a
//! gpui `RenderImage`, and shows it with `img()`. Drag to orbit, scroll to zoom.
//! The overlay shows the per-frame cost of each stage so you can judge feasibility:
//!
//!   cargo run -p forge-app --example wgpu_panel --release
//!   SPIKE_W=1920 SPIKE_H=1080 cargo run -p forge-app --example wgpu_panel --release
//!
//! Read the numbers like this: `render+readback` is GPU work plus copying pixels to the CPU,
//! `convert` is the RGBA->BGRA pass, and `total` is everything this view does per frame
//! (gpui's own atlas upload happens afterwards, so watch smoothness too).

use std::sync::Arc;
use std::time::Instant;

use forge_geometry::Mesh;
use forge_render::{Camera, Renderer};
use gpui::*;
use image::{Frame, RgbaImage};

struct Spike {
    renderer: Renderer,
    mesh: Mesh,
    camera: Camera,
    size: (u32, u32),
    last: Option<Arc<RenderImage>>,
    drag_from: Option<Point<Pixels>>,
    // exponential moving averages, milliseconds
    ms_render: f32,
    ms_convert: f32,
    ms_total: f32,
    last_frame: Instant,
    fps: f32,
}

fn env_u32(key: &str, default: u32) -> u32 {
    std::env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

impl Spike {
    fn new() -> Self {
        Self {
            renderer: Renderer::new().expect("no GPU adapter available"),
            mesh: Mesh::cube(1.0),
            camera: Camera::default(),
            size: (env_u32("SPIKE_W", 960), env_u32("SPIKE_H", 600)),
            last: None,
            drag_from: None,
            ms_render: 0.0,
            ms_convert: 0.0,
            ms_total: 0.0,
            last_frame: Instant::now(),
            fps: 0.0,
        }
    }
}

fn ema(avg: &mut f32, sample: f32) {
    *avg = if *avg == 0.0 { sample } else { *avg * 0.9 + sample * 0.1 };
}

impl Render for Spike {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t0 = Instant::now();
        let (w, h) = self.size;

        let mut pixels = self.renderer.render_to_rgba(&self.mesh, &self.camera, w, h);
        let t1 = Instant::now();

        // gpui wants BGRA.
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let buf = RgbaImage::from_raw(w, h, pixels).expect("buffer size");
        let image = Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(buf)]));
        let t2 = Instant::now();

        // Every frame is a brand-new image id; free the previous one from gpui's atlas.
        if let Some(old) = self.last.replace(image.clone()) {
            let _ = window.drop_image(old);
        }

        ema(&mut self.ms_render, (t1 - t0).as_secs_f32() * 1e3);
        ema(&mut self.ms_convert, (t2 - t1).as_secs_f32() * 1e3);
        ema(&mut self.ms_total, (t2 - t0).as_secs_f32() * 1e3);
        let now = Instant::now();
        ema(&mut self.fps, 1.0 / (now - self.last_frame).as_secs_f32().max(1e-6));
        self.last_frame = now;

        // Keep redrawing so the numbers reflect sustained cost, and slowly spin when idle.
        if self.drag_from.is_none() {
            self.camera.yaw += 0.004;
        }
        window.request_animation_frame();

        let stats = format!(
            "{}x{}   {:.0} fps   render+readback {:.1} ms   convert {:.1} ms   total {:.1} ms",
            w, h, self.fps, self.ms_render, self.ms_convert, self.ms_total
        );

        div()
            .size_full()
            .relative()
            .bg(rgb(0x1a1a1f))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| this.drag_from = Some(e.position)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.drag_from = None),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                if let Some(from) = this.drag_from {
                    let dx: f32 = (e.position.x - from.x).into();
                    let dy: f32 = (e.position.y - from.y).into();
                    this.camera.yaw += dx * 0.01;
                    this.camera.pitch = (this.camera.pitch + dy * 0.01).clamp(-1.5, 1.5);
                    this.drag_from = Some(e.position);
                }
            }))
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, _| {
                let dy: f32 = e.delta.pixel_delta(px(16.0)).y.into();
                this.camera.distance = (this.camera.distance * (1.0 - dy * 0.002)).clamp(1.5, 50.0);
            }))
            .child(img(ImageSource::Render(image)).size_full().object_fit(ObjectFit::Contain))
            .child(
                div()
                    .absolute()
                    .top_2()
                    .left_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgba(0x000000aa))
                    .text_color(rgb(0xffffff))
                    .text_sm()
                    .child(stats),
            )
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1000.0), px(650.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("wgpu panel spike".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Spike::new()),
        )
        .unwrap();
        cx.activate(true);
    });
}
