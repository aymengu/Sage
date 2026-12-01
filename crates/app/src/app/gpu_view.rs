//! Optional GPU-rendered solid for the 3D viewport (toggle: Shift+G).
//!
//! The cube is rendered by `forge-render` with *exactly* the camera the CPU path uses
//! (`Blender::proj`), then shown as an image where the CPU face fills used to be. Grid,
//! edges, gizmos and text stay on the display list, so everything lines up.

use crate::prelude::*;
use forge_geometry::glam::Vec3;
use forge_geometry::Mesh;
use forge_render::{RenderParams, Renderer, ScreenView};
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use std::sync::Arc;

/// Upper bound on rendered pixels per frame (about 1080p). Larger or high-DPI viewports
/// are rendered at reduced scale and stretched, to stay near 60 fps.
const MAX_PIXELS: f32 = 2_100_000.0;

pub(crate) struct GpuView {
    pub(crate) on: bool,
    renderer: Option<Renderer>,
    failed: bool,
    key: Vec<u32>,
    pub(crate) frame: Option<Arc<RenderImage>>,
    /// Region of the window the frame covers (logical pixels).
    pub(crate) area: R4,
    /// Images replaced this frame; the window frees them after painting is queued.
    pub(crate) retired: Vec<Arc<RenderImage>>,
    /// Window scale factor, set every frame by `render()`.
    pub(crate) scale: f32,
    /// Last render cost (ms) and size, for the viewport overlay.
    pub(crate) ms: f32,
    pub(crate) size: (u32, u32),
}

impl GpuView {
    pub(crate) fn new() -> Self {
        Self {
            on: false,
            renderer: None,
            failed: false,
            key: vec![],
            frame: None,
            area: [0.0; 4],
            retired: vec![],
            scale: 1.0,
            ms: 0.0,
            size: (0, 0),
        }
    }

    fn drop_frame(&mut self) {
        if let Some(old) = self.frame.take() {
            self.retired.push(old);
        }
        self.key.clear();
    }
}

impl Blender {
    pub(crate) fn toggle_gpu_solid(&mut self) {
        if self.gpu.on {
            self.gpu.on = false;
            self.gpu.drop_frame();
            self.say("GPU solid: off");
            return;
        }
        if self.gpu.renderer.is_none() && !self.gpu.failed {
            match Renderer::new() {
                Ok(r) => self.gpu.renderer = Some(r),
                Err(e) => {
                    self.gpu.failed = true;
                    self.say(format!("GPU solid unavailable: {e}"));
                    return;
                }
            }
        }
        if self.gpu.renderer.is_some() {
            self.gpu.on = true;
            self.say("GPU solid: on (Shift+G to switch back)");
        } else {
            self.say("GPU solid unavailable: no usable GPU adapter");
        }
    }

    /// Whether `draw_cube` should show the GPU image instead of CPU face fills.
    pub(crate) fn gpu_solid_active(&self) -> bool {
        self.gpu.on && self.gpu.frame.is_some() && self.view.shading != 0
    }

    /// Re-render the solid for this frame if anything it depends on changed.
    pub(crate) fn update_gpu_solid(&mut self, area: R4) {
        if !self.gpu.on || self.view.shading == 0 || !self.visible(1) || area[2] < 2.0 || area[3] < 2.0 {
            if self.gpu.frame.is_some() {
                self.gpu.drop_frame();
            }
            return;
        }
        let pr = self.proj(area);

        let mut s = self.gpu.scale.clamp(0.5, 2.0);
        let logical_px = area[2] * area[3];
        if logical_px * s * s > MAX_PIXELS {
            s = (MAX_PIXELS / logical_px).sqrt().clamp(0.4, 2.0);
        }
        let (w, h) = (((area[2] * s).round() as u32).max(1), ((area[3] * s).round() as u32).max(1));

        let v3 = |a: V3| Vec3::new(a[0], a[1], a[2]);
        let view = ScreenView {
            eye: v3(pr.e),
            right: v3(pr.b.r),
            up: v3(pr.b.u),
            forward: v3(pr.b.f),
            focal_px: pr.fp * s,
            center_px: [(pr.cx - area[0]) * s, (pr.cy - area[1]) * s],
            ortho: pr.ortho,
            dist: pr.dist,
            near: NR,
            far: 1000.0,
        };
        let world: Vec<Vec3> = self.cv.iter().map(|q| v3(self.cube_t(*q))).collect();

        // Look: the same brightness ranges as the CPU shading modes, plus a mild hemisphere
        // term so faces turned away from the light stay readable.
        let mc = [self.gv("mr", 1.0), self.gv("mg", 0.62), self.gv("mb", 0.4)];
        let (base, ambient, key) = match self.view.shading {
            2 => ([0.99, 0.99, 1.0], 178.0 / 255.0, 58.0 / 255.0),
            3 => (mc, 170.0 / 255.0, 70.0 / 255.0),
            _ => ([1.0, 1.0, 1.0], 96.0 / 255.0, 66.0 / 255.0),
        };
        // The CPU light is attached to the camera: LV = (-0.3, 0.6, 0.74) in (right, up, -forward).
        let key_dir = view.right * LV[0] + view.up * LV[1] - view.forward * LV[2];
        let params = RenderParams {
            background: [0.0, 0.0, 0.0, 0.0],
            base_color: base,
            opacity: if self.view.xray { 0.28 } else { 1.0 },
            key_dir,
            key_strength: key,
            world_up: Vec3::Z,
            sky: [ambient + 0.04; 3],
            ground: [(ambient - 0.04).max(0.0); 3],
        };

        // Cache key: every input that changes the picture.
        let mut k: Vec<u32> = vec![w, h, s.to_bits(), self.view.shading as u32, self.view.xray as u32, pr.ortho as u32];
        for f in [
            pr.fp, pr.cx - area[0], pr.cy - area[1], pr.dist, mc[0], mc[1], mc[2],
            pr.e[0], pr.e[1], pr.e[2], pr.b.r[0], pr.b.r[1], pr.b.r[2],
            pr.b.u[0], pr.b.u[1], pr.b.u[2], pr.b.f[0], pr.b.f[1], pr.b.f[2],
        ] {
            k.push(f.to_bits());
        }
        for p in &world {
            k.extend([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
        }
        self.gpu.area = area;
        if self.gpu.frame.is_some() && self.gpu.key == k {
            return;
        }

        let polys: Vec<[u32; 4]> = CF.iter().map(|f| f.map(|i| i as u32)).collect();
        let refs: Vec<&[u32]> = polys.iter().map(|p| p.as_slice()).collect();
        let Ok(mesh) = Mesh::from_polygons(world, &refs) else { return };
        let Some(renderer) = self.gpu.renderer.as_ref() else { return };

        let t0 = Instant::now();
        let mut pixels = renderer.render_view(&mesh, &view, &params, w, h);
        // gpui wants premultiplied BGRA; the renderer outputs premultiplied RGBA.
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        let Some(buf) = RgbaImage::from_raw(w, h, pixels) else { return };
        let img = Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(buf)]));
        let ms = t0.elapsed().as_secs_f32() * 1e3;
        self.gpu.ms = if self.gpu.ms == 0.0 { ms } else { self.gpu.ms * 0.8 + ms * 0.2 };
        self.gpu.size = (w, h);
        if let Some(old) = self.gpu.frame.replace(img) {
            self.gpu.retired.push(old);
        }
        self.gpu.key = k;
    }
}
