//! The wgpu 30 pipeline: per-frame GPU culling and adaptive LOD over a quad cage, indirect
//! draws per tile level, and the Hi-Z pyramid that feeds next frame's occlusion test.
//! Ported from infinimesh (`State::render` there); sculpt displacement, the node-queue cull
//! and the phase-2 re-test are left out, so those buffers are small dummies the shaders still
//! need bound.
//!
//! Rendering is offscreen to RGBA8 and read back, like `forge-render`, so it runs headless.

use crate::{cage::Cage, shaders};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use std::fmt;

/// Tile LOD levels 0..NL (a tile has 2^level segments per edge).
pub const NL: usize = 10;
/// Levels up to this are drawn with an index buffer.
pub const IDX_MAX: usize = NL - 1;
/// Finest tile level (mirrors `TILE_LEVEL` in infinimesh).
pub const TILE_LEVEL: u32 = 9;
/// Deepest quadtree level the f32 shader path can resolve exactly.
pub const SHADER_MAX_LEVEL: u32 = 24;
/// Minimum capacity (tiles per level) of the `lists` buffer.
pub const LIST_CAP_MIN: u32 = 262_144;
/// Drawn quads per frame the budget controller aims for.
pub const QUAD_BUDGET: f64 = 1_000_000.0;
/// Most nodes one queue buffer holds (16 bytes each, two buffers): 64 MB each. Cut down to what the device can bind.
const QUEUE_NODES_MAX: u32 = 1 << 22;
const STAT_BASE: usize = 50;
const ARGS_U32: usize = 56;
const NO_TILE: u32 = 0xFFFF_FFFF;
const CAP_NONE: u32 = 0xFFFF_FFFF;
/// Edge of the displacement tile the shaders divide by: a tile holds `(DISP_RES + 1)^2` samples.
const DISP_RES: f32 = 256.0;
/// Samples in one displacement tile (row-major, `(256 + 1)` per row, x fastest, over the patch's uv square).
pub const DISP_TILE_SAMPLES: usize = (DISP_RES as usize + 1) * (DISP_RES as usize + 1);
/// u32 words one tile takes in the `disp` buffer: its f16 samples, padded to an even count (the shader's `tile * stride`).
const DISP_TILE_WORDS: usize = DISP_TILE_SAMPLES.div_ceil(2);
/// Spare tile slots a full displacement upload leaves at least (more: half as many as there are tiles), so new
/// patches reached by later dabs go in place.
const DISP_SPARE_SLOTS: u64 = 16;
#[cfg(test)]
pub(crate) const DISP_SPARE_SLOTS_PUB: u64 = DISP_SPARE_SLOTS;
pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// `v` as IEEE half-precision bits, rounded to nearest even; values beyond the f16 range clamp to +-65504 (not infinity).
fn f32_to_f16(v: f32) -> u16 {
    let b = v.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let a = v.abs();
    if a >= 65520.0 {
        return sign | 0x7BFF;
    }
    if a < 6.103_515_6e-5 {
        // Subnormal half (multiples of 2^-24): round to nearest even on the integer count.
        let n = a * 16_777_216.0;
        let r = n.round_ties_even() as u32;
        return sign | r as u16;
    }
    let e = ((b >> 23) & 0xFF) as i32 - 127 + 15;
    let m = b & 0x007F_FFFF;
    let mut h = ((e as u32) << 10) | (m >> 13);
    let rest = m & 0x1FFF;
    if rest > 0x1000 || (rest == 0x1000 && (h & 1) == 1) {
        h += 1;
    }
    sign | h as u16
}

/// Half-precision bits as f32 (for the exact stored value).
fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 0x1F) as i32;
    let m = (h & 0x3FF) as f32;
    if e == 0 {
        sign * m * 5.960_464_5e-8
    } else if e == 31 {
        sign * f32::INFINITY
    } else {
        sign * (1.0 + m / 1024.0) * 2.0_f32.powi(e - 15)
    }
}

/// One displacement tile as packed f16 pairs (sample `k` is the low half of word `k / 2` when `k` is even, the high half
/// when odd; every word of `out` is written). Returns the bits of the largest stored `|height|` (what the cull pass pads a
/// patch's bounds by), or `None` for a NaN / infinite height. One pass over the samples: f16 rounding never reorders
/// values, so the largest rounded `|h|` is the rounding of the largest `|h|` and only that one value is converted back
/// (the old loop converted every sample to f16 and back for it, and again to pack: ~4x the time, the same bits).
fn pack_tile(h: &[f32], out: &mut [u32]) -> Option<u32> {
    let (mut peak, mut finite) = (0.0_f32, true);
    for (pair, o) in h.chunks(2).zip(out.iter_mut()) {
        let a = pair[0];
        finite &= a.is_finite();
        peak = peak.max(a.abs());
        let mut word = f32_to_f16(a) as u32;
        if let Some(&b) = pair.get(1) {
            finite &= b.is_finite();
            peak = peak.max(b.abs());
            word |= (f32_to_f16(b) as u32) << 16;
        }
        *o = word;
    }
    finite.then(|| f16_to_f32(f32_to_f16(peak)).abs().to_bits())
}

/// Packs every tile (`DISP_TILE_WORDS` words each, in the order given) and returns the words and, per tile, what
/// `pack_tile` returned. Tiles are independent, so with `threads` > 1 they are split into runs, one thread each; the result
/// does not depend on the thread count. Every tile must have `DISP_TILE_SAMPLES` heights (the caller checks).
fn pack_tiles(tiles: &[(u32, &[f32])], threads: usize) -> (Vec<u32>, Vec<Option<u32>>) {
    let mut words = vec![0u32; tiles.len() * DISP_TILE_WORDS];
    let mut peaks: Vec<Option<u32>> = vec![None; tiles.len()];
    let threads = threads.clamp(1, tiles.len().max(1));
    let per = tiles.len().div_ceil(threads).max(1);
    let run = |ws: &mut [u32], ps: &mut [Option<u32>], ts: &[(u32, &[f32])]| {
        for ((w, p), (_, h)) in ws.chunks_mut(DISP_TILE_WORDS).zip(ps.iter_mut()).zip(ts) {
            *p = pack_tile(h, w);
        }
    };
    if threads == 1 {
        run(&mut words, &mut peaks, tiles);
    } else {
        let run = &run;
        std::thread::scope(|sc| {
            for ((ws, ps), ts) in words.chunks_mut(per * DISP_TILE_WORDS).zip(peaks.chunks_mut(per)).zip(tiles.chunks(per)) {
                sc.spawn(move || run(ws, ps, ts));
            }
        });
    }
    (words, peaks)
}

/// Threads for packing `tiles` tiles: a handful of tiles is not worth starting any (each is ~0.15 ms).
fn pack_threads(tiles: usize) -> usize {
    if tiles < 4 { 1 } else { std::thread::available_parallelism().map_or(1, |t| t.get()).min(8).min(tiles) }
}

#[derive(Debug)]
pub enum RenderError {
    NoAdapter,
    Device(String),
    /// The `lists` buffer for this cage would exceed the GPU's storage-buffer limit.
    TooLarge,
    /// The displacement tiles given to `set_displacement` are not usable (the text says why).
    BadDisplacement(String),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::NoAdapter => write!(f, "no GPU adapter available"),
            RenderError::Device(e) => write!(f, "could not create the GPU device: {e}"),
            RenderError::TooLarge => {
                write!(f, "cage too large for this GPU's storage buffer limit")
            }
            RenderError::BadDisplacement(e) => write!(f, "displacement not usable: {e}"),
        }
    }
}
impl std::error::Error for RenderError {}

// ---------------------------------------------------------------------------------------------
// GPU structs (Rust layout == WGSL `struct U` / `struct PB`)
// ---------------------------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Uniforms {
    view_proj: [[f32; 4]; 4],
    prev_vp: [[f32; 4]; 4],
    planes: [[f32; 4]; 5],
    cam: [f32; 4],
    screen: [f32; 4],
    proj: [f32; 4],
    cfg0: [f32; 4],
    cfg1: [f32; 4],
    cfg2: [f32; 4],
    cfg3: [f32; 4],
    vpr: [f32; 4],
    cfg4: [f32; 4],
    fog: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, PartialEq)]
pub(crate) struct PBGpu {
    c: [f32; 4],
    cone: [f32; 4],
}

// ---------------------------------------------------------------------------------------------
// Pure CPU helpers (tested without a GPU)
// ---------------------------------------------------------------------------------------------

/// Bounding sphere and normal cone per patch (`pbs` buffer).
pub(crate) fn build_bounds(cage: &Cage) -> Vec<PBGpu> {
    cage.quads
        .iter()
        .map(|q| {
            let p = q.map(|i| cage.pos[i as usize]);
            let n = q.map(|i| cage.nrm[i as usize]);
            let c = (p[0] + p[1] + p[2] + p[3]) * 0.25;
            let mut rad = 0.0f32;
            for pk in p {
                rad = rad.max((pk - c).length());
            }
            rad = rad * 1.25 + 1e-30;
            let gn = (p[2] - p[0]).cross(p[3] - p[1]).normalize_or_zero();
            let axis = (n[0] + n[1] + n[2] + n[3] + gn).normalize_or_zero();
            let mut sinc = 1.0f32;
            if axis != Vec3::ZERO {
                let mut mind = 1.0f32;
                for v in [n[0], n[1], n[2], n[3], gn] {
                    if v != Vec3::ZERO {
                        mind = mind.min(axis.dot(v));
                    }
                }
                if mind > 0.0 {
                    sinc = (1.0 - mind * mind).max(0.0).sqrt();
                }
            }
            PBGpu {
                c: [c.x, c.y, c.z, rad],
                cone: [axis.x, axis.y, axis.z, sinc],
            }
        })
        .collect()
}

/// Bounding sphere per patch from the exact Bezier control points (a Bezier patch lies inside the
/// convex hull of its control points, so the sphere around them contains the surface). The normal
/// cone is left fully open (`sin = 1`), so exact patches are never back-face culled: a cone from
/// the vertex normals does not bound the true surface and would let faces vanish at some angles.
pub(crate) fn build_bounds_exact(ctrl: &[crate::limit::PatchCtrl]) -> Vec<PBGpu> {
    ctrl.iter()
        .map(|p| {
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for c in p {
                lo = lo.min(*c);
                hi = hi.max(*c);
            }
            let c = (lo + hi) * 0.5;
            let rad = p.iter().map(|q| (*q - c).length()).fold(0.0f32, f32::max) * 1.01 + 1e-30;
            PBGpu { c: [c.x, c.y, c.z, rad], cone: [0.0, 0.0, 0.0, 1.0] }
        })
        .collect()
}

/// Coarse bounding spheres, one per 64 patches (`cbs` buffer, tested before the patch sphere).
pub(crate) fn build_coarse(pb: &[PBGpu]) -> Vec<[f32; 4]> {
    pb.chunks(64)
        .map(|chunk| {
            let mut c = Vec3::ZERO;
            for p in chunk {
                c += Vec3::new(p.c[0], p.c[1], p.c[2]);
            }
            c /= chunk.len() as f32;
            let mut r = 0.0f32;
            for p in chunk {
                r = r.max((Vec3::new(p.c[0], p.c[1], p.c[2]) - c).length() + p.c[3]);
            }
            [c.x, c.y, c.z, r * 1.01 + 1e-30]
        })
        .collect()
}

/// Indices of a (r x r)-quad tile grid, two triangles per quad.
pub(crate) fn build_indices(r: u32) -> Vec<u32> {
    let s = r + 1;
    let mut v = Vec::with_capacity((r * r * 6) as usize);
    for j in 0..r {
        for i in 0..r {
            let a = j * s + i;
            let b = a + 1;
            let c = a + s;
            let d = c + 1;
            v.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }
    v
}

/// Left, right, bottom, top and far planes of a reverse-Z projection (no near plane: infinite).
pub(crate) fn frustum_planes(m: &Mat4) -> [Vec4; 5] {
    let (r0, r1, r2, r3) = (m.row(0), m.row(1), m.row(2), m.row(3));
    let mut p = [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r3 - r2];
    for pl in p.iter_mut() {
        let l = pl.truncate().length();
        *pl /= l;
    }
    p
}

/// infinimesh's `auto_subdiv`: the subdivision level at which a patch edge is about
/// `target_px` pixels, so the deepest level follows the zoom.
///
/// `s0 = 3.5 / sqrt(patch_count)` is the typical patch size in world units for a model of about
/// 3.5 units across, `px_per_unit = viewport_h * p11 * 0.5 / dist` how many pixels one world unit
/// covers at the camera distance. Never lowers `base_lmax`; capped at `SHADER_MAX_LEVEL`.
pub fn auto_subdiv_level(base_lmax: u32, patch_count: u32, viewport_h: f32, p11: f32, dist: f32, target_px: f32) -> u32 {
    let base = base_lmax.min(SHADER_MAX_LEVEL);
    let ok = |v: f32| v.is_finite() && v > 0.0;
    if patch_count == 0 || !ok(viewport_h) || !ok(p11) || !ok(dist) || !ok(target_px) {
        return base;
    }
    let s0 = 3.5 / (patch_count as f32).sqrt();
    let px_per_unit = viewport_h * p11 * 0.5 / dist;
    let need = (s0 * px_per_unit / target_px).max(1.0).log2().ceil() as u32 + 1;
    base.max(need.min(SHADER_MAX_LEVEL))
}

/// Budget controller: nudges the LOD scale so the drawn quad count tracks `QUAD_BUDGET`.
pub(crate) fn next_lod_scale(scale: f32, drawn_quads: f64) -> f32 {
    let f = if drawn_quads > QUAD_BUDGET * 2.0 {
        1.3
    } else if drawn_quads > QUAD_BUDGET {
        1.06
    } else if drawn_quads < QUAD_BUDGET * 0.6 {
        0.92
    } else {
        1.0
    };
    (scale * f).clamp(1.0, 4096.0)
}

/// Quads drawn according to the per-level instance counters (a tile at level `l` is 4^l quads).
pub(crate) fn drawn_quads(args: &[u32]) -> f64 {
    (0..NL)
        .map(|l| args[l * 5 + 1] as f64 * 4f64.powi(l as i32))
        .sum()
}

// ---------------------------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------------------------

/// A perspective camera looking at `target`.
#[derive(Debug, Clone, Copy)]
pub struct PatchView {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub fov_y: f32,
    /// Near distance of the (infinite, reverse-Z) projection; the cull and LOD maths use it.
    pub near: f32,
}

impl PatchView {
    pub fn looking_at(eye: Vec3, target: Vec3) -> Self {
        Self {
            eye,
            target,
            up: Vec3::Y,
            fov_y: std::f32::consts::FRAC_PI_4,
            near: 0.01,
        }
    }
}

/// A ready-made camera: the matrix and the few numbers the shaders derive from it.
/// Use this when the host's camera is not a plain look-at (off-centre, Z-up, pixel focal length).
#[derive(Debug, Clone, Copy)]
pub struct PatchProjection {
    /// World to clip, reverse-Z with an infinite far plane (depth = near / distance).
    pub view_proj: Mat4,
    pub eye: Vec3,
    pub near: f32,
    /// `view_proj`'s x and y scale at unit distance (`2 * focal_px / width`, `2 * focal_px / height`).
    pub p00: f32,
    pub p11: f32,
    /// Distance from the camera to what it looks at (orbit distance). Only the automatic
    /// `lmax` uses it; 0 = unknown, which switches that off.
    pub focus_dist: f32,
}

impl PatchProjection {
    /// Sets [`focus_dist`](Self::focus_dist).
    pub fn with_focus_dist(mut self, dist: f32) -> Self {
        self.focus_dist = dist;
        self
    }

    /// From a camera basis and a pinhole in pixels: `focal_px` is the focal length and
    /// `center_px` the principal point measured from the top-left of a `width` x `height` image.
    /// `forward` is the viewing direction; `right`, `up` and `forward` must be orthonormal.
    #[allow(clippy::too_many_arguments)]
    pub fn from_screen(
        eye: Vec3,
        right: Vec3,
        up: Vec3,
        forward: Vec3,
        focal_px: f32,
        center_px: [f32; 2],
        width: f32,
        height: f32,
        near: f32,
    ) -> Self {
        let sx = 2.0 * focal_px / width;
        let sy = 2.0 * focal_px / height;
        let row0 = right * sx + forward * (2.0 * center_px[0] / width - 1.0);
        let row1 = up * sy + forward * (1.0 - 2.0 * center_px[1] / height);
        let row = |v: Vec3| Vec4::new(v.x, v.y, v.z, -v.dot(eye));
        let rows = [row(row0), row(row1), Vec4::new(0.0, 0.0, 0.0, near), row(forward)];
        let col = |f: fn(&Vec4) -> f32| Vec4::new(f(&rows[0]), f(&rows[1]), f(&rows[2]), f(&rows[3]));
        let view_proj = Mat4::from_cols(col(|r| r.x), col(|r| r.y), col(|r| r.z), col(|r| r.w));
        Self { view_proj, eye, near, p00: sx, p11: sy, focus_dist: 0.0 }
    }
}

impl PatchView {
    /// The symmetric perspective projection of this look-at camera.
    pub fn projection(&self, width: f32, height: f32) -> PatchProjection {
        let proj = Mat4::perspective_infinite_reverse_rh(self.fov_y, width / height, self.near);
        PatchProjection {
            view_proj: proj * Mat4::look_at_rh(self.eye, self.target, self.up),
            eye: self.eye,
            near: self.near,
            p00: proj.x_axis.x,
            p11: proj.y_axis.y,
            focus_dist: (self.eye - self.target).length(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PatchParams {
    /// Target tile-edge length in pixels per segment (smaller = finer).
    pub target_px: f32,
    /// Deepest subdivision level (<= `SHADER_MAX_LEVEL`). With `auto_lmax` this is the floor.
    pub lmax: u32,
    /// Raise `lmax` per frame so zooming in keeps adding detail (see [`auto_subdiv_level`]).
    /// Needs `PatchProjection::focus_dist`; off by default.
    pub auto_lmax: bool,
    /// Adaptive per-edge LOD (off = every tile at `lmax`, only for debugging).
    pub lod: bool,
    /// Hi-Z occlusion culling against the previous frame's depth.
    pub occlusion: bool,
    /// 0 = solid, 1 = LOD heat tint, 2 = LOD heat only.
    pub shading: u32,
    /// Surface colour (linear RGB); all zero keeps the shader's dark default.
    pub base_color: [f32; 3],
    pub background: [f32; 4],
    /// Distance fog: `[r, g, b, distance]`. The surface is about 98% fogged at `distance` world units;
    /// `distance <= 0` turns the fog off (the default).
    pub fog: [f32; 4],
}

impl Default for PatchParams {
    fn default() -> Self {
        Self {
            target_px: 3.0,
            lmax: 5,
            auto_lmax: false,
            lod: true,
            occlusion: true,
            shading: 0,
            base_color: [0.0; 3],
            background: [0.1, 0.1, 0.12, 1.0],
            fog: [0.0; 4],
        }
    }
}

/// What the GPU decided to draw in one frame.
#[derive(Debug, Clone)]
pub struct FrameStats {
    /// Tiles drawn per level (index = tile level).
    pub tiles_per_level: [u32; NL],
    /// Quads drawn (sum of tiles * 4^level).
    pub drawn_quads: f64,
    /// The six raw counters after the per-level args (see `STAT` in cull.wgsl).
    pub raw_stats: [u32; 6],
    /// LOD scale used for this frame (the budget controller moves it between frames).
    pub lod_scale: f32,
    /// Deepest level the cull shader was allowed this frame (after `auto_lmax`).
    pub lmax: u32,
    pub hiz_used: bool,
}

#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub stats: FrameStats,
}

/// A cage uploaded to the GPU.
pub struct GpuCage {
    verts: wgpu::Buffer,
    quads: wgpu::Buffer,
    pbs: wgpu::Buffer,
    dmax: wgpu::Buffer,
    lists: wgpu::Buffer,
    cbs: wgpu::Buffer,
    caps: wgpu::Buffer,
    ptable: wgpu::Buffer,
    /// The displacement tiles of this cage (`PatchRenderer::set_displacement`); `None` = no tiles, the shared dummy is bound.
    disp: Option<wgpu::Buffer>,
    /// CPU copy of what `ptable` / `dmax` hold, and how many tile slots `disp` has room for / has handed out, so
    /// `update_displacement` can rewrite single tiles in place.
    disp_ptable: Vec<u32>,
    disp_dmax: Vec<u32>,
    disp_cap: u32,
    disp_used: u32,
    patch_count: u32,
    list_cap: u32,
    exact: bool,
}

impl GpuCage {
    pub fn patch_count(&self) -> u32 {
        self.patch_count
    }

    /// Whether the exact Catmull-Clark limit patches are in use (false for a quick preview upload).
    pub fn is_exact(&self) -> bool {
        self.exact
    }
}

struct Hiz {
    all: wgpu::TextureView,
    w: u32,
    h: u32,
    mips: u32,
}

struct Target {
    w: u32,
    h: u32,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    hiz: Hiz,
    hiz_bgs: Vec<(wgpu::BindGroup, u32, u32)>,
}

pub struct PatchRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bgl_render: wgpu::BindGroupLayout,
    bgl_cull: wgpu::BindGroupLayout,
    bgl_hiz_depth: wgpu::BindGroupLayout,
    bgl_hiz_mip: wgpu::BindGroupLayout,
    cs_reset: wgpu::ComputePipeline,
    cs_cull: wgpu::ComputePipeline,
    // Quadtree node queue (used when `lmax` goes below `TILE_LEVEL`): see `ensure_queue` and the cull passes in `render_with`.
    cs_qreset: wgpu::ComputePipeline,
    cs_seed: wgpu::ComputePipeline,
    cs_next: wgpu::ComputePipeline,
    cs_expand: wgpu::ComputePipeline,
    cs_drain: wgpu::ComputePipeline,
    cs_hiz_depth: wgpu::ComputePipeline,
    cs_hiz_mip: wgpu::ComputePipeline,
    pipe: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    args_buf: wgpu::Buffer,
    level_bg: wgpu::BindGroup,
    index_bufs: Vec<wgpu::Buffer>,
    // Buffers the cull shader declares but this path does not use.
    q_nodes: [wgpu::Buffer; 2],
    /// Nodes each `q_nodes` buffer holds (0 = still the 64-byte dummies, the queue is allocated on first use).
    q_cap: u32,
    q_ctl: wgpu::Buffer,
    /// Copy of `q_ctl`'s dispatch words: wgpu does not let one dispatch read a buffer as indirect arguments and write it as storage.
    q_indirect: wgpu::Buffer,
    /// Use the per-patch DFS for every `lmax`, with no clamp: the reference the node queue is checked against in the tests.
    pub(crate) dfs_only: bool,
    args2: wgpu::Buffer,
    lists2: wgpu::Buffer,
    hz_rej: wgpu::Buffer,
    disp: wgpu::Buffer,
    args_rb: wgpu::Buffer,
    target: Option<Target>,
    lod_scale: f32,
    prev_vp: Mat4,
    prev_p: (f32, f32),
    prev_near: f32,
    have_prev: bool,
}

fn be(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: b.as_entire_binding(),
    }
}
fn ent(binding: u32, vis: wgpu::ShaderStages, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty,
        count: None,
    }
}
fn uni() -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}
fn sto(read_only: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}
fn tex_float() -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: false },
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    }
}
fn storage_tex() -> wgpu::BindingType {
    wgpu::BindingType::StorageTexture {
        access: wgpu::StorageTextureAccess::WriteOnly,
        format: wgpu::TextureFormat::R32Float,
        view_dimension: wgpu::TextureViewDimension::D2,
    }
}

impl PatchRenderer {
    /// Headless renderer (no window); works on any backend, including software Vulkan.
    pub fn new() -> Result<Self, RenderError> {
        pollster::block_on(Self::new_async())
    }

    async fn new_async() -> Result<Self, RenderError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .map_err(|_| RenderError::NoAdapter)?;
        // The cull shader binds 14 storage buffers; the default limit is 8.
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|e| RenderError::Device(e.to_string()))?;
        Ok(Self::with_device(device, queue))
    }

    /// Build the pipelines on an existing device. The device must have been created with
    /// limits that allow 14 storage buffers per compute stage (use `adapter.limits()`).
    pub fn with_device(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        use wgpu::ShaderStages as S;
        let (vs, vf, cs) = (S::VERTEX, S::VERTEX | S::FRAGMENT, S::COMPUTE);

        let bgl_render = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("patch_render"),
            entries: &[
                ent(0, vf, uni()),
                ent(1, vs, sto(true)),
                ent(2, vs, sto(true)),
                ent(3, vs, sto(true)),
                ent(4, vs, sto(true)),
                ent(5, vs, sto(true)),
            ],
        });
        let bgl_level = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("patch_level"),
            entries: &[ent(
                0,
                vs,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(16),
                },
            )],
        });
        let bgl_cull = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("patch_cull"),
            entries: &[
                ent(0, cs, uni()),
                ent(1, cs, sto(true)),
                ent(2, cs, sto(true)),
                ent(3, cs, sto(true)),
                ent(4, cs, sto(true)),
                ent(5, cs, sto(false)),
                ent(6, cs, sto(false)),
                ent(7, cs, tex_float()),
                ent(8, cs, sto(true)),
                ent(9, cs, sto(true)),
                ent(10, cs, sto(false)),
                ent(11, cs, sto(false)),
                ent(12, cs, sto(false)),
                ent(13, cs, sto(false)),
                ent(14, cs, sto(false)),
                ent(15, cs, sto(true)),
            ],
        });
        let bgl_hiz_depth = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("patch_hiz_depth"),
            entries: &[
                ent(
                    0,
                    cs,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                ent(1, cs, storage_tex()),
            ],
        });
        let bgl_hiz_mip = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("patch_hiz_mip"),
            entries: &[ent(2, cs, tex_float()), ent(1, cs, storage_tex())],
        });

        let module = |label: &str, src: String| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            })
        };
        let render_sm = module("patch_render", shaders::render_source());
        let cull_sm = module("patch_cull", shaders::cull_source());
        let hiz_sm = module("patch_hiz", shaders::hiz_source());

        let mk_compute =
            |label: &str, bgl: &wgpu::BindGroupLayout, sm: &wgpu::ShaderModule, entry: &str| {
                let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(label),
                    bind_group_layouts: &[Some(bgl)],
                    immediate_size: 0,
                });
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pl),
                    module: sm,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
            };
        let cs_reset = mk_compute("reset", &bgl_cull, &cull_sm, "reset");
        let cs_cull = mk_compute("cull", &bgl_cull, &cull_sm, "cull");
        let cs_qreset = mk_compute("qreset", &bgl_cull, &cull_sm, "qreset");
        let cs_seed = mk_compute("seed", &bgl_cull, &cull_sm, "seed");
        let cs_next = mk_compute("next_round", &bgl_cull, &cull_sm, "next_round");
        let cs_expand = mk_compute("expand", &bgl_cull, &cull_sm, "expand");
        let cs_drain = mk_compute("drain", &bgl_cull, &cull_sm, "drain");
        let cs_hiz_depth = mk_compute("hiz_depth", &bgl_hiz_depth, &hiz_sm, "from_depth");
        let cs_hiz_mip = mk_compute("hiz_mip", &bgl_hiz_mip, &hiz_sm, "from_mip");

        let rpl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("patch_render_layout"),
            bind_group_layouts: &[Some(&bgl_render), Some(&bgl_level)],
            immediate_size: 0,
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("patch_mesh"),
            layout: Some(&rpl),
            vertex: wgpu::VertexState {
                module: &render_sm,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &render_sm,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let buf = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let init = |label: &str, data: &[u8], usage: wgpu::BufferUsages| {
            let b = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: data.len() as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&b, 0, data);
            b
        };

        let uniform_buf = buf(
            "patch_uniforms",
            std::mem::size_of::<Uniforms>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let mut args_init = vec![0u32; ARGS_U32];
        for l in 0..NL {
            args_init[l * 5] = 6 * 4u32.pow(l as u32);
        }
        let args_usage = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::INDIRECT
            | wgpu::BufferUsages::COPY_SRC;
        let args_buf = init("patch_args", bytemuck::cast_slice(&args_init), args_usage);
        let args2 = init("patch_args2", bytemuck::cast_slice(&args_init), args_usage);
        let args_rb = buf(
            "patch_args_rb",
            (ARGS_U32 * 4) as u64,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );

        // One 16-byte slot per level at a 256-byte stride (dynamic offset): x = level, y = 1 for
        // procedural (non-indexed) indices. Every level here is indexed.
        let mut level_init = vec![0u32; NL * 64];
        for l in 0..NL {
            level_init[l * 64] = l as u32;
            if l > IDX_MAX {
                level_init[l * 64 + 1] = 1;
            }
        }
        let level_buf = init(
            "patch_levels",
            bytemuck::cast_slice(&level_init),
            wgpu::BufferUsages::UNIFORM,
        );
        let level_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("patch_level_bg"),
            layout: &bgl_level,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &level_buf,
                    offset: 0,
                    size: wgpu::BufferSize::new(16),
                }),
            }],
        });
        let index_bufs = (0..=IDX_MAX)
            .map(|l| {
                init(
                    "patch_indices",
                    bytemuck::cast_slice(&build_indices(1 << l)),
                    wgpu::BufferUsages::INDEX,
                )
            })
            .collect();

        let dummy = |label: &str, size: u64| {
            buf(
                label,
                size,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            )
        };
        Self {
            bgl_render,
            bgl_cull,
            bgl_hiz_depth,
            bgl_hiz_mip,
            cs_reset,
            cs_cull,
            cs_qreset,
            cs_seed,
            cs_next,
            cs_expand,
            cs_drain,
            cs_hiz_depth,
            cs_hiz_mip,
            pipe,
            uniform_buf,
            args_buf,
            level_bg,
            index_bufs,
            q_nodes: [dummy("q_nodes0", 64), dummy("q_nodes1", 64)],
            q_cap: 0,
            dfs_only: false,
            q_ctl: buf(
                "q_ctl",
                32,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            ),
            q_indirect: buf(
                "q_indirect",
                16,
                wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            ),
            args2,
            lists2: dummy("lists2", 16),
            hz_rej: dummy("hz_rej", 16),
            disp: dummy("disp", 16),
            args_rb,
            target: None,
            lod_scale: 1.0,
            prev_vp: Mat4::IDENTITY,
            prev_p: (1.0, 1.0),
            prev_near: 0.01,
            have_prev: false,
            device,
            queue,
        }
    }

    /// Allocates the two node-queue buffers the first time a frame needs them (so a renderer that never goes below
    /// `TILE_LEVEL` keeps its 64-byte dummies). The capacity is what the device can bind, at most `QUEUE_NODES_MAX`,
    /// a multiple of 4 (a split pushes 4 children at once). Returns the capacity.
    fn ensure_queue(&mut self) -> u32 {
        if self.q_cap == 0 {
            let lim = self.device.limits();
            let bytes = lim.max_storage_buffer_binding_size.min(lim.max_buffer_size).min(u64::from(QUEUE_NODES_MAX) * 16);
            let cap = ((bytes / 16) as u32) & !3;
            if cap >= 4 {
                let mk = |label: &str| {
                    self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some(label),
                        size: u64::from(cap) * 16,
                        usage: wgpu::BufferUsages::STORAGE,
                        mapped_at_creation: false,
                    })
                };
                self.q_nodes = [mk("q_nodes0"), mk("q_nodes1")];
                self.q_cap = cap;
            }
        }
        self.q_cap
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Current budget-controller LOD scale (1 = full detail for `target_px`).
    pub fn lod_scale(&self) -> f32 {
        self.lod_scale
    }

    /// Gives patches of `cage` a displacement tile each: `tiles` is `(patch id, DISP_TILE_SAMPLES heights)`, heights as a
    /// fraction of the patch's size (`patch_s` in the shaders), moved along the surface normal, bicubic in the patch's uv.
    /// Patches not listed keep no tile (0). Replaces every earlier tile of this cage; an empty list clears them.
    /// Heights are stored as f16 (|h| above 65504 is clamped). Errors (nothing changes): a patch id out of range, a patch
    /// listed twice, a tile of the wrong length or with a NaN / infinite height, or tiles that do not fit the GPU's
    /// storage-buffer limit.
    pub fn set_displacement(&self, cage: &mut GpuCage, tiles: &[(u32, &[f32])]) -> Result<(), RenderError> {
        let pc = cage.patch_count as usize;
        let mut ptable = vec![NO_TILE; pc];
        let mut dmax = vec![0u32; pc];
        // The cheap structural checks first, in tile order; the heights are checked while they are packed below.
        for (slot, (pid, h)) in tiles.iter().enumerate() {
            let pid = *pid as usize;
            if pid >= pc {
                return Err(RenderError::BadDisplacement(format!("patch {pid} does not exist (cage has {pc})")));
            }
            if ptable[pid] != NO_TILE {
                return Err(RenderError::BadDisplacement(format!("patch {pid} listed twice")));
            }
            if h.len() != DISP_TILE_SAMPLES {
                return Err(RenderError::BadDisplacement(format!("tile of patch {pid} has {} samples, needs {DISP_TILE_SAMPLES}", h.len())));
            }
            ptable[pid] = slot as u32;
        }
        let bytes = (tiles.len() * DISP_TILE_WORDS * 4) as u64;
        let limits = self.device.limits();
        if bytes > limits.max_storage_buffer_binding_size as u64 || bytes > limits.max_buffer_size {
            return Err(RenderError::BadDisplacement(format!("{} tiles need {bytes} bytes, over this GPU's storage-buffer limit", tiles.len())));
        }
        // Every dab of a Multires stroke lands here with ALL the tiles made so far, so this is the cost that grows as the
        // sculpt does: packed in one pass per tile, on several threads.
        let (words, peaks) = pack_tiles(tiles, pack_threads(tiles.len()));
        for ((pid, _), peak) in tiles.iter().zip(&peaks) {
            let Some(peak) = peak else {
                return Err(RenderError::BadDisplacement(format!("tile of patch {pid} has a NaN or infinite height")));
            };
            // The cull pass pads a patch's bounds by this (times `patch_s`); from the stored f16 values, so it is exact.
            dmax[*pid as usize] = *peak;
        }
        // Room for more tiles than there are, so the next dabs that reach new patches can be added in place
        // (`update_displacement`) instead of repacking everything; never past the GPU's limit.
        let slot_bytes = (DISP_TILE_WORDS * 4) as u64;
        let max_slots = (limits.max_storage_buffer_binding_size as u64).min(limits.max_buffer_size) / slot_bytes;
        let cap = (tiles.len() as u64 + (tiles.len() as u64 / 2).max(DISP_SPARE_SLOTS)).min(max_slots).max(tiles.len() as u64);
        if tiles.is_empty() {
            cage.disp = None;
            cage.disp_cap = 0;
        } else {
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("disp"),
                size: cap * slot_bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buf, 0, bytemuck::cast_slice(&words));
            cage.disp = Some(buf);
            cage.disp_cap = cap as u32;
        }
        cage.disp_used = tiles.len() as u32;
        self.queue.write_buffer(&cage.ptable, 0, bytemuck::cast_slice(&ptable));
        self.queue.write_buffer(&cage.dmax, 0, bytemuck::cast_slice(&dmax));
        cage.disp_ptable = ptable;
        cage.disp_dmax = dmax;
        Ok(())
    }

    /// Brings this cage's tiles up to date by rewriting only the patches in `changes` (each with its tile now, `None`
    /// = it has no tile any more): the per-dab path of a Multires stroke, so a dab costs the tiles it touched, not every
    /// tile made so far. Returns `Ok(false)` with NOTHING changed when it cannot do it in place (no full
    /// [`set_displacement`](Self::set_displacement) yet, or more new patches than spare slots): then call
    /// `set_displacement` with all the tiles. Same checks as `set_displacement` on what it is given. A removed tile's
    /// slot stays unused until the next full upload.
    pub fn update_displacement(&self, cage: &mut GpuCage, changes: &[(u32, Option<&[f32]>)]) -> Result<bool, RenderError> {
        let pc = cage.patch_count as usize;
        if cage.disp_ptable.len() != pc {
            return Ok(false);
        }
        let mut new_slots = 0u32;
        let mut seen = std::collections::BTreeSet::new();
        for (pid, h) in changes {
            let p = *pid as usize;
            if p >= pc {
                return Err(RenderError::BadDisplacement(format!("patch {p} does not exist (cage has {pc})")));
            }
            if !seen.insert(p) {
                return Err(RenderError::BadDisplacement(format!("patch {p} listed twice")));
            }
            if let Some(h) = h {
                if h.len() != DISP_TILE_SAMPLES {
                    return Err(RenderError::BadDisplacement(format!("tile of patch {p} has {} samples, needs {DISP_TILE_SAMPLES}", h.len())));
                }
                if cage.disp_ptable[p] == NO_TILE {
                    new_slots += 1;
                }
            }
        }
        if new_slots > 0 && (cage.disp.is_none() || cage.disp_used + new_slots > cage.disp_cap) {
            return Ok(false);
        }
        // Pack first, so a NaN refuses before anything is written.
        let live: Vec<(u32, &[f32])> = changes.iter().filter_map(|(p, h)| h.map(|h| (*p, h))).collect();
        let (words, peaks) = pack_tiles(&live, pack_threads(live.len()));
        for ((pid, _), peak) in live.iter().zip(&peaks) {
            if peak.is_none() {
                return Err(RenderError::BadDisplacement(format!("tile of patch {pid} has a NaN or infinite height")));
            }
        }
        let slot_bytes = (DISP_TILE_WORDS * 4) as u64;
        let mut packed = live.iter().zip(words.chunks(DISP_TILE_WORDS)).zip(&peaks);
        for (pid, h) in changes {
            let p = *pid as usize;
            if h.is_none() {
                cage.disp_ptable[p] = NO_TILE;
                cage.disp_dmax[p] = 0;
                continue;
            }
            let Some(((_, w), peak)) = packed.next() else { break };
            if cage.disp_ptable[p] == NO_TILE {
                cage.disp_ptable[p] = cage.disp_used;
                cage.disp_used += 1;
            }
            let slot = cage.disp_ptable[p] as u64;
            if let Some(buf) = cage.disp.as_ref() {
                self.queue.write_buffer(buf, slot * slot_bytes, bytemuck::cast_slice(w));
            }
            cage.disp_dmax[p] = peak.unwrap_or(0);
        }
        // Single entries of the two small tables (4 bytes each), or the whole table when many changed.
        let write_entries = |buf: &wgpu::Buffer, table: &[u32]| {
            if changes.len() * 8 > pc {
                self.queue.write_buffer(buf, 0, bytemuck::cast_slice(table));
            } else {
                for (pid, _) in changes {
                    let p = *pid as usize;
                    self.queue.write_buffer(buf, (p * 4) as u64, bytemuck::cast_slice(&table[p..p + 1]));
                }
            }
        };
        write_entries(&cage.ptable, &cage.disp_ptable);
        write_entries(&cage.dmax, &cage.disp_dmax);
        Ok(true)
    }

    /// Upload a cage. Allocates the per-level tile lists the cull pass writes into.
    pub fn upload(&self, cage: &Cage) -> Result<GpuCage, RenderError> {
        self.upload_inner(cage, true, None, None)
    }

    /// [`upload`](Self::upload) with the exact limit patches already built (`crate::limit::build`, which is
    /// pure CPU work and can run on another thread). `None` means the cage was too big for them.
    pub fn upload_exact(&self, cage: &Cage, ctrl: Option<Vec<crate::limit::PatchCtrl>>) -> Result<GpuCage, RenderError> {
        self.upload_inner(cage, true, None, ctrl)
    }

    /// Quick upload for a cage that is changing every frame (dragging a vertex in Edit Mode): skips the
    /// exact limit-patch fit (the expensive CPU step) and, when `reuse` has the same list capacity, keeps
    /// its big tile-list buffer instead of allocating a new one. The surface is then the cheaper
    /// approximation; call [`upload`](Self::upload) once the cage is at rest.
    pub fn upload_preview(&self, cage: &Cage, reuse: Option<GpuCage>) -> Result<GpuCage, RenderError> {
        self.upload_inner(cage, false, reuse, None)
    }

    fn upload_inner(&self, cage: &Cage, want_exact: bool, reuse: Option<GpuCage>, prebuilt: Option<Vec<crate::limit::PatchCtrl>>) -> Result<GpuCage, RenderError> {
        let pc = cage.patch_count() as u32;
        let lim = self.device.limits();
        let maxb = lim.max_storage_buffer_binding_size.min(lim.max_buffer_size);
        let list_cap = pc.max(LIST_CAP_MIN);
        let lists_bytes = NL as u64 * list_cap as u64 * 16;
        if lists_bytes > maxb {
            return Err(RenderError::TooLarge);
        }
        let make = |label: &str, data: &[u8], usage: wgpu::BufferUsages| {
            let b = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: data.len().max(16) as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&b, 0, data);
            b
        };
        let st = wgpu::BufferUsages::STORAGE;
        // Exact limit patches ride behind the quad indices in the `quads` buffer (no extra
        // bindings). A cage too big for them keeps the old evaluator.
        let mut quad_words = cage.quad_buffer();
        let mut exact = if want_exact { prebuilt.or_else(|| crate::limit::build(cage)) } else { None };
        if let Some(ctrl) = &exact {
            let words = ctrl.len() as u64 * 48 + quad_words.len() as u64;
            if words * 4 > maxb {
                exact = None;
            }
        }
        let pb = match &exact {
            Some(ctrl) => {
                quad_words.extend(crate::limit::ctrl_floats(ctrl).into_iter().map(f32::to_bits));
                build_bounds_exact(ctrl)
            }
            None => build_bounds(cage),
        };
        let coarse = build_coarse(&pb);
        let verts = make("verts", bytemuck::cast_slice(&cage.vertex_buffer()), st);
        let quads = make("quads", bytemuck::cast_slice(&quad_words), st);
        let pbs = make("pbs", bytemuck::cast_slice(&pb), st);
        let cbs = make("cbs", bytemuck::cast_slice(&coarse), st);
        let dmax = make("dmax", &vec![0u8; pc as usize * 4], st);
        let caps = make(
            "caps",
            bytemuck::cast_slice(&vec![CAP_NONE; pc as usize]),
            st,
        );
        let ptable = make(
            "ptable",
            bytemuck::cast_slice(&vec![NO_TILE; pc as usize]),
            st,
        );
        // The tile lists are rewritten by every cull pass, so a buffer of the right size can be reused.
        let lists = match reuse {
            Some(old) if old.list_cap == list_cap => old.lists,
            _ => self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lists"),
                size: lists_bytes,
                usage: st,
                mapped_at_creation: false,
            }),
        };
        Ok(GpuCage {
            verts,
            quads,
            pbs,
            dmax,
            lists,
            cbs,
            caps,
            ptable,
            disp: None,
            disp_ptable: vec![],
            disp_dmax: vec![],
            disp_cap: 0,
            disp_used: 0,
            patch_count: pc,
            list_cap,
            exact: exact.is_some(),
        })
    }

    fn make_target(&self, w: u32, h: u32) -> Target {
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let color = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("patch_color"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("patch_depth"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let color_view = color.create_view(&Default::default());
        let depth_view = depth.create_view(&Default::default());

        let hw = (w / 2).max(1);
        let hh = (h / 2).max(1);
        let mips = 32 - hw.max(hh).leading_zeros();
        let hz = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("patch_hiz"),
            size: wgpu::Extent3d {
                width: hw,
                height: hh,
                depth_or_array_layers: 1,
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let all = hz.create_view(&Default::default());
        let mip_views: Vec<_> = (0..mips)
            .map(|k| {
                hz.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: k,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let mut hiz_bgs = Vec::new();
        for k in 0..mips as usize {
            let dw = (hw >> k).max(1);
            let dh = (hh >> k).max(1);
            let bg = if k == 0 {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("hiz_bg0"),
                    layout: &self.bgl_hiz_depth,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&depth_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&mip_views[0]),
                        },
                    ],
                })
            } else {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("hiz_bgk"),
                    layout: &self.bgl_hiz_mip,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&mip_views[k - 1]),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&mip_views[k]),
                        },
                    ],
                })
            };
            hiz_bgs.push((bg, dw, dh));
        }
        Target {
            w,
            h,
            color,
            color_view,
            depth_view,
            hiz: Hiz {
                all,
                w: hw,
                h: hh,
                mips,
            },
            hiz_bgs,
        }
    }

    fn read_buffer(&self, buf: &wgpu::Buffer) -> Vec<u8> {
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map failed"));
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range().expect("map range").to_vec();
        buf.unmap();
        data
    }

    /// Render one frame offscreen and read it back. Call repeatedly (same size) to let the
    /// budget controller settle and the Hi-Z pyramid warm up.
    pub fn render(
        &mut self,
        cage: &GpuCage,
        view: &PatchView,
        params: &PatchParams,
        width: u32,
        height: u32,
    ) -> Frame {
        let camera = view.projection(width.max(2) as f32, height.max(2) as f32);
        self.render_with(cage, &camera, params, width, height)
    }

    /// Like [`render`](Self::render) with an explicit camera.
    pub fn render_with(
        &mut self,
        cage: &GpuCage,
        view: &PatchProjection,
        params: &PatchParams,
        width: u32,
        height: u32,
    ) -> Frame {
        let (width, height) = (width.max(2), height.max(2));
        if self.target.as_ref().map(|t| (t.w, t.h)) != Some((width, height)) {
            self.target = Some(self.make_target(width, height));
            self.have_prev = false;
        }
        let (w, h) = (width as f32, height as f32);
        let vp = view.view_proj;
        let (p00, p11) = (view.p00, view.p11);
        let planes = frustum_planes(&vp);
        let mut pl = [[0.0f32; 4]; 5];
        for (i, p) in planes.iter().enumerate() {
            pl[i] = p.to_array();
        }
        let pc = cage.patch_count;
        // Down to `TILE_LEVEL` a patch is one tile and the cheap per-patch DFS finds it. Below that the quadtree node queue
        // (cull.wgsl seed / expand / drain) spreads the splitting over many threads, up to `SHADER_MAX_LEVEL`.
        let lmax = if params.auto_lmax {
            auto_subdiv_level(params.lmax, pc, h, p11, view.focus_dist, params.target_px)
        } else {
            params.lmax
        }
        .min(SHADER_MAX_LEVEL);
        let q_cap = if lmax > TILE_LEVEL && !self.dfs_only { self.ensure_queue() } else { 0 };
        // No queue memory (a tiny device): fall back to the tile level, as before.
        let lmax = if lmax > TILE_LEVEL && q_cap == 0 && !self.dfs_only { TILE_LEVEL } else { lmax };
        let t = self.target.as_ref().expect("target");
        let use_hiz = params.occlusion
            && self.have_prev
            && (view.near - self.prev_near).abs() <= self.prev_near * 0.001;
        let uni = Uniforms {
            view_proj: vp.to_cols_array_2d(),
            prev_vp: self.prev_vp.to_cols_array_2d(),
            planes: pl,
            cam: [view.eye.x, view.eye.y, view.eye.z, view.near],
            screen: [w, h, t.hiz.w as f32, t.hiz.h as f32],
            proj: [
                p00,
                p11,
                if self.have_prev { self.prev_p.0 } else { p00 },
                if self.have_prev { self.prev_p.1 } else { p11 },
            ],
            cfg0: [
                lmax as f32,
                params.target_px * self.lod_scale,
                DISP_RES,
                pc as f32,
            ],
            cfg1: [
                0.0,
                0.0,
                if params.lod { 1.0 } else { 0.0 },
                if use_hiz { 1.0 } else { 0.0 },
            ],
            // No sculpt tiles, so no displacement padding in the cull bounds.
            cfg2: [params.shading as f32, t.hiz.mips as f32, 0.25, 0.0],
            cfg3: [cage.list_cap as f32, TILE_LEVEL as f32, q_cap as f32, 0.0],
            vpr: [0.0, 0.0, 1.0, 1.0],
            // eval_pos patch blend (0.75, see infinimesh `blend_for`).
            cfg4: [0.75, params.base_color[0], params.base_color[1], params.base_color[2]],
            fog: params.fog,
        };
        self.queue
            .write_buffer(&self.uniform_buf, 0, bytemuck::bytes_of(&uni));

        let bg = |label: &str, layout: &wgpu::BindGroupLayout, entries: &[wgpu::BindGroupEntry]| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries,
            })
        };
        let render_bg = bg(
            "patch_render_bg",
            &self.bgl_render,
            &[
                be(0, &self.uniform_buf),
                be(1, &cage.verts),
                be(2, &cage.quads),
                be(3, cage.disp.as_ref().unwrap_or(&self.disp)),
                be(4, &cage.lists),
                be(5, &cage.ptable),
            ],
        );
        // `cull_bg(k)` reads the queue from `q_nodes[k]` and writes the next round into `q_nodes[1 - k]` (ping-pong).
        let cull_bg = |k: usize| {
            bg(
            "patch_cull_bg",
            &self.bgl_cull,
            &[
                be(0, &self.uniform_buf),
                be(1, &cage.verts),
                be(2, &cage.quads),
                be(3, &cage.pbs),
                be(4, &cage.dmax),
                be(5, &cage.lists),
                be(6, &self.args_buf),
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(&t.hiz.all),
                },
                be(8, &cage.cbs),
                be(9, &self.q_nodes[k]),
                be(10, &self.q_nodes[1 - k]),
                be(11, &self.q_ctl),
                be(12, &self.hz_rej),
                be(13, &self.lists2),
                be(14, &self.args2),
                be(15, &cage.caps),
            ],
            )
        };
        let cull_bgs = [cull_bg(0), cull_bg(1)];

        let padded = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let color_rb = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("patch_color_rb"),
            size: (padded * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let bgc = params.background;
        let clear = wgpu::Color {
            r: bgc[0] as f64,
            g: bgc[1] as f64,
            b: bgc[2] as f64,
            a: bgc[3] as f64,
        };

        let mut enc = self.device.create_command_encoder(&Default::default());
        let seed_groups = pc.div_ceil(64);
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cull"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, &cull_bgs[0], &[]);
            pass.set_pipeline(&self.cs_reset);
            pass.dispatch_workgroups(1, 1, 1);
            if q_cap == 0 {
                pass.set_pipeline(&self.cs_cull);
                pass.dispatch_workgroups(seed_groups.min(32768), seed_groups.div_ceil(32768), 1);
            } else {
                pass.set_pipeline(&self.cs_qreset);
                pass.dispatch_workgroups(1, 1, 1);
                // Seed writes the first round's input into `q_nodes[0]`: it is the "out" side of bind group 1.
                pass.set_bind_group(0, &cull_bgs[1], &[]);
                pass.set_pipeline(&self.cs_seed);
                pass.dispatch_workgroups(seed_groups.min(32768), seed_groups.div_ceil(32768), 1);
            }
        }
        if q_cap != 0 {
            // One expand per quadtree depth 0..=lmax - TILE_LEVEL (the deepest cannot split, it only emits its tiles, after the
            // frustum test), then a drain for anything the queue could not take. Each round is next_round (publishes the node
            // count and the indirect size), a copy of those words to the indirect buffer, and the indirect dispatch.
            let rounds = lmax - TILE_LEVEL + 1;
            for r in 0..=rounds {
                let bg = &cull_bgs[(r % 2) as usize];
                {
                    let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("queue_next"),
                        timestamp_writes: None,
                    });
                    pass.set_bind_group(0, bg, &[]);
                    pass.set_pipeline(&self.cs_next);
                    pass.dispatch_workgroups(1, 1, 1);
                }
                // qctl[2..5] = Q_DISPATCH.
                enc.copy_buffer_to_buffer(&self.q_ctl, 8, &self.q_indirect, 0, 12);
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some(if r < rounds { "queue_expand" } else { "queue_drain" }),
                    timestamp_writes: None,
                });
                pass.set_bind_group(0, bg, &[]);
                pass.set_pipeline(if r < rounds { &self.cs_expand } else { &self.cs_drain });
                pass.dispatch_workgroups_indirect(&self.q_indirect, 0);
            }
        }
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipe);
            pass.set_bind_group(0, &render_bg, &[]);
            for l in 0..NL {
                pass.set_bind_group(1, &self.level_bg, &[(l * 256) as u32]);
                pass.set_index_buffer(self.index_bufs[l].slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed_indirect(&self.args_buf, (l * 20) as u64);
            }
        }
        {
            // Hi-Z for the next frame's occlusion test.
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("hiz"),
                timestamp_writes: None,
            });
            for (k, (bg, dw, dh)) in t.hiz_bgs.iter().enumerate() {
                pass.set_pipeline(if k == 0 {
                    &self.cs_hiz_depth
                } else {
                    &self.cs_hiz_mip
                });
                pass.set_bind_group(0, bg, &[]);
                pass.dispatch_workgroups(dw.div_ceil(8), dh.div_ceil(8), 1);
            }
        }
        enc.copy_buffer_to_buffer(&self.args_buf, 0, &self.args_rb, 0, (ARGS_U32 * 4) as u64);
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &t.color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &color_rb,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([enc.finish()]);

        let raw = self.read_buffer(&self.args_rb);
        let args: &[u32] = bytemuck::cast_slice(&raw);
        let mut tiles_per_level = [0u32; NL];
        for (l, n) in tiles_per_level.iter_mut().enumerate() {
            *n = args[l * 5 + 1];
        }
        let mut raw_stats = [0u32; 6];
        raw_stats.copy_from_slice(&args[STAT_BASE..STAT_BASE + 6]);
        let dq = drawn_quads(args);
        let stats = FrameStats {
            tiles_per_level,
            drawn_quads: dq,
            raw_stats,
            lod_scale: self.lod_scale,
            lmax,
            hiz_used: use_hiz,
        };

        let data = self.read_buffer(&color_rb);
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height {
            let s = (row * padded) as usize;
            rgba.extend_from_slice(&data[s..s + (width * 4) as usize]);
        }

        self.lod_scale = next_lod_scale(self.lod_scale, dq);
        self.prev_vp = vp;
        self.prev_p = (p00, p11);
        self.prev_near = view.near;
        self.have_prev = true;
        Frame {
            width,
            height,
            rgba,
            stats,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::vec3;

    fn cube_cage() -> Cage {
        let pos = vec![
            vec3(-1.0, -1.0, -1.0),
            vec3(1.0, -1.0, -1.0),
            vec3(1.0, 1.0, -1.0),
            vec3(-1.0, 1.0, -1.0),
            vec3(-1.0, -1.0, 1.0),
            vec3(1.0, -1.0, 1.0),
            vec3(1.0, 1.0, 1.0),
            vec3(-1.0, 1.0, 1.0),
        ];
        let quads = vec![
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [2, 3, 7, 6],
            [1, 2, 6, 5],
            [0, 4, 7, 3],
        ];
        Cage::from_quads(pos, quads).unwrap()
    }

    #[test]
    fn auto_subdiv_follows_the_zoom_and_never_lowers_lmax() {
        // 6 patches, 1000 px tall, p11 = 2.414 (45 degrees), target 3 px.
        let lv = |d: f32| auto_subdiv_level(5, 6, 1000.0, 2.414, d, 3.0);
        // far: need is tiny, the floor wins
        assert_eq!(lv(1000.0), 5);
        // by hand at d = 5: s0 = 3.5/sqrt(6) = 1.429, ppu = 1000*2.414*0.5/5 = 241.4,
        // 1.429*241.4/3 = 115.0, ceil(log2) = 7, +1 = 8
        assert_eq!(lv(5.0), 8);
        // twice as close: one more level
        assert_eq!(lv(2.5), 9);
        assert!(lv(0.5) > lv(5.0));
        // capped
        assert_eq!(lv(1e-9), SHADER_MAX_LEVEL);
        // a floor above the need is kept, and above the cap is clamped
        assert_eq!(auto_subdiv_level(12, 6, 1000.0, 2.414, 1000.0, 3.0), 12);
        assert_eq!(auto_subdiv_level(99, 6, 1000.0, 2.414, 1.0, 3.0), SHADER_MAX_LEVEL);
        // unusable input falls back to the floor instead of NaN maths
        assert_eq!(auto_subdiv_level(5, 0, 1000.0, 2.414, 5.0, 3.0), 5);
        assert_eq!(auto_subdiv_level(5, 6, 1000.0, 2.414, 0.0, 3.0), 5);
        assert_eq!(auto_subdiv_level(5, 6, 1000.0, f32::NAN, 5.0, 3.0), 5);
        // more patches means smaller patches, so a lower level for the same view
        assert!(auto_subdiv_level(0, 600, 1000.0, 2.414, 5.0, 3.0) < auto_subdiv_level(0, 6, 1000.0, 2.414, 5.0, 3.0));
    }

    #[test]
    fn look_at_projection_knows_its_focus_distance() {
        let v = PatchView::looking_at(vec3(0.0, 0.0, 5.0), Vec3::ZERO);
        assert!((v.projection(100.0, 100.0).focus_dist - 5.0).abs() < 1e-6);
        let cam = PatchProjection::from_screen(vec3(0.0, 0.0, 5.0), Vec3::X, Vec3::Y, -Vec3::Z, 100.0, [50.0, 50.0], 100.0, 100.0, 0.01);
        assert_eq!(cam.focus_dist, 0.0);
        assert_eq!(cam.with_focus_dist(5.0).focus_dist, 5.0);
    }

    #[test]
    fn uniforms_are_16_byte_vec4_aligned_and_match_wgsl() {
        // 2 mat4 (128) + 5 plane vec4 (80) + 10 vec4 (160) = 368 bytes, same order as `struct U` (fog is last).
        assert_eq!(std::mem::size_of::<Uniforms>(), 368);
        assert_eq!(std::mem::size_of::<PBGpu>(), 32);
    }

    #[test]
    fn indices_cover_the_grid() {
        let i = build_indices(4);
        assert_eq!(i.len(), 4 * 4 * 6);
        assert!(i.iter().all(|&x| x < 25));
        assert_eq!(&i[..6], &[0, 1, 6, 0, 6, 5]);
    }

    #[test]
    fn bounds_contain_the_quad_and_cone_is_narrow_for_a_flat_patch() {
        let cage = cube_cage();
        let pb = build_bounds(&cage);
        assert_eq!(pb.len(), 6);
        for (q, b) in cage.quads.iter().zip(&pb) {
            let c = Vec3::new(b.c[0], b.c[1], b.c[2]);
            for &i in q {
                assert!((cage.pos[i as usize] - c).length() <= b.c[3] + 1e-5);
            }
            assert!(b.cone[3] > 0.0 && b.cone[3] <= 1.0);
        }
        let coarse = build_coarse(&pb);
        assert_eq!(coarse.len(), 1);
        for b in &pb {
            let d = (Vec3::new(b.c[0], b.c[1], b.c[2])
                - Vec3::new(coarse[0][0], coarse[0][1], coarse[0][2]))
            .length();
            assert!(d + b.c[3] <= coarse[0][3]);
        }
    }

    #[test]
    fn frustum_planes_keep_the_view_target_inside() {
        let proj = Mat4::perspective_infinite_reverse_rh(0.8, 1.5, 0.01);
        let vp = proj * Mat4::look_at_rh(vec3(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Y);
        let planes = frustum_planes(&vp);
        let inside = |p: Vec3| planes.iter().all(|pl| pl.truncate().dot(p) + pl.w >= 0.0);
        assert!(inside(Vec3::ZERO));
        assert!(!inside(vec3(100.0, 0.0, 0.0)));
        assert!(!inside(vec3(0.0, 0.0, 50.0)), "behind the camera");
    }

    #[test]
    fn from_screen_projects_like_a_pinhole() {
        // Camera on +Z looking at -Z, 200x100 image, focal 100 px, principal point off-centre.
        let (eye, right, up, fwd) = (vec3(0.0, 0.0, 5.0), Vec3::X, Vec3::Y, -Vec3::Z);
        let cam = PatchProjection::from_screen(eye, right, up, fwd, 100.0, [120.0, 40.0], 200.0, 100.0, 0.01);
        let px = |p: Vec3| {
            let c = cam.view_proj * p.extend(1.0);
            [(c.x / c.w * 0.5 + 0.5) * 200.0, (1.0 - (c.y / c.w * 0.5 + 0.5)) * 100.0]
        };
        // On the axis: lands on the principal point.
        let a = px(Vec3::ZERO);
        assert!((a[0] - 120.0).abs() < 1e-3 && (a[1] - 40.0).abs() < 1e-3, "{a:?}");
        // 1 unit right and up at distance 5: 100 * 1 / 5 = 20 px right, 20 px up (y is down).
        let b = px(vec3(1.0, 1.0, 0.0));
        assert!((b[0] - 140.0).abs() < 1e-3 && (b[1] - 20.0).abs() < 1e-3, "{b:?}");
        // Reverse-Z: depth is near / distance, bigger when closer.
        let z = |p: Vec3| {
            let c = cam.view_proj * p.extend(1.0);
            c.z / c.w
        };
        assert!((z(Vec3::ZERO) - 0.01 / 5.0).abs() < 1e-7);
        assert!(z(vec3(0.0, 0.0, 2.0)) > z(Vec3::ZERO));
        assert_eq!((cam.p00, cam.p11), (1.0, 2.0));
    }

    #[test]
    fn look_at_projection_matches_from_screen_for_a_centred_pinhole() {
        let v = PatchView::looking_at(vec3(0.0, 0.0, 5.0), Vec3::ZERO);
        let a = v.projection(200.0, 100.0);
        let focal = 0.5 * 100.0 * a.p11;
        let b = PatchProjection::from_screen(v.eye, Vec3::X, Vec3::Y, -Vec3::Z, focal, [100.0, 50.0], 200.0, 100.0, v.near);
        let p = vec3(0.7, -0.3, 1.0).extend(1.0);
        let (ca, cb) = (a.view_proj * p, b.view_proj * p);
        for (x, y) in [(ca.x, cb.x), (ca.y, cb.y), (ca.z, cb.z), (ca.w, cb.w)] {
            assert!((x - y).abs() < 1e-4, "{x} vs {y}");
        }
    }

    #[test]
    fn budget_controller_moves_toward_the_budget() {
        assert_eq!(next_lod_scale(1.0, QUAD_BUDGET * 0.8), 1.0);
        assert!(next_lod_scale(10.0, QUAD_BUDGET * 3.0) > 12.9);
        assert!(next_lod_scale(10.0, QUAD_BUDGET * 1.5) > 10.0);
        assert!(next_lod_scale(10.0, QUAD_BUDGET * 0.1) < 10.0);
        assert_eq!(next_lod_scale(1.0, 0.0), 1.0);
        assert_eq!(next_lod_scale(4096.0, 1e12), 4096.0);
    }

    #[test]
    fn drawn_quads_weights_levels_by_four_to_the_level() {
        let mut args = vec![0u32; ARGS_U32];
        args[1] = 3; // 3 tiles at level 0
        args[3 * 5 + 1] = 2; // 2 tiles at level 3 = 2 * 64 quads
        assert_eq!(drawn_quads(&args), 3.0 + 128.0);
    }

    // ---- GPU tests: skipped when the machine has no adapter ----

    fn gpu() -> Option<PatchRenderer> {
        match PatchRenderer::new() {
            Ok(r) => Some(r),
            Err(e) => {
                eprintln!("skipping GPU test: {e}");
                None
            }
        }
    }

    fn px(f: &Frame, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * f.width + x) * 4) as usize;
        [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
    }

    fn is_bg(c: [u8; 3], bg: [f32; 4]) -> bool {
        (0..3).all(|k| (c[k] as f32 - bg[k] * 255.0).abs() <= 2.0)
    }

    #[test]
    fn renders_a_cube_over_the_background() {
        let Some(mut r) = gpu() else { return };
        let cage = cube_cage().refine_to(24).unwrap();
        let gc = r.upload(&cage).unwrap();
        let view = PatchView::looking_at(vec3(3.0, 2.5, 4.0), Vec3::ZERO);
        let params = PatchParams {
            occlusion: false,
            ..Default::default()
        };
        let f = r.render(&gc, &view, &params, 96, 96);
        assert!(
            !is_bg(px(&f, 48, 48), params.background),
            "cube covers the centre"
        );
        assert!(
            is_bg(px(&f, 1, 1), params.background),
            "corner is background"
        );
        assert!(f.stats.drawn_quads > 0.0);
        assert!(f.stats.tiles_per_level.iter().sum::<u32>() > 0);
    }

    #[test]
    fn cube_renders_as_the_catmull_clark_limit_from_every_direction() {
        let Some(mut r) = gpu() else { return };
        // The raw 6-quad cube: every patch has four extraordinary corners.
        let gc = r.upload(&cube_cage()).unwrap();
        let params = PatchParams { occlusion: false, lmax: 5, base_color: [1.0; 3], ..Default::default() };
        let (size, dist) = (128u32, 3.5f32);
        // Silhouette area of a sphere of radius `rad` at `dist` for the default 45 degree fov.
        let area = |rad: f32| {
            let tan_a = rad / (dist * dist - rad * rad).sqrt();
            let px = tan_a * size as f32 / (2.0 * (std::f32::consts::FRAC_PI_4 / 2.0).tan());
            std::f32::consts::PI * px * px
        };
        let (lo, hi) = (area(0.82), area(0.89)); // true limit radius is 0.84 .. 0.87
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if dx == 0 && dy == 0 && dz == 0 {
                        continue;
                    }
                    let dir = vec3(dx as f32, dy as f32, dz as f32).normalize();
                    let mut view = PatchView::looking_at(dir * dist, Vec3::ZERO);
                    if dx == 0 && dz == 0 {
                        view.up = Vec3::Z;
                    }
                    let f = r.render(&gc, &view, &params, size, size);
                    let mut covered = 0u32;
                    for y in 0..size {
                        for x in 0..size {
                            if !is_bg(px(&f, x, y), params.background) {
                                covered += 1;
                            }
                        }
                    }
                    let (c, m) = (size / 2, 3);
                    for y in c - m..=c + m {
                        for x in c - m..=c + m {
                            assert!(!is_bg(px(&f, x, y), params.background), "hole at the centre seen from {dir:?}");
                        }
                    }
                    let cov = covered as f32;
                    assert!(cov > lo && cov < hi, "silhouette of {cov} px from {dir:?}, expected {lo:.0} .. {hi:.0}");
                }
            }
        }
    }

    #[test]
    fn base_color_sets_the_surface_brightness() {
        let Some(mut r) = gpu() else { return };
        let gc = r.upload(&cube_cage().refine_to(24).unwrap()).unwrap();
        let view = PatchView::looking_at(vec3(3.0, 2.5, 4.0), Vec3::ZERO);
        let dark = PatchParams { occlusion: false, ..Default::default() };
        let bright = PatchParams { base_color: [1.0; 3], ..dark };
        let a = px(&r.render(&gc, &view, &dark, 64, 64), 32, 32);
        let b = px(&r.render(&gc, &view, &bright, 64, 64), 32, 32);
        assert!(b[0] > a[0] + 40, "dark {a:?} vs bright {b:?}");
    }

    #[test]
    fn coverage_is_the_same_with_hiz_on_after_warm_up() {
        let Some(mut r) = gpu() else { return };
        let cage = cube_cage().refine_to(24).unwrap();
        let gc = r.upload(&cage).unwrap();
        let view = PatchView::looking_at(vec3(3.0, 2.5, 4.0), Vec3::ZERO);
        let off = PatchParams {
            occlusion: false,
            ..Default::default()
        };
        let base = r.render(&gc, &view, &off, 96, 96);
        let on = PatchParams {
            occlusion: true,
            ..Default::default()
        };
        let _warm = r.render(&gc, &view, &on, 96, 96);
        let f = r.render(&gc, &view, &on, 96, 96);
        assert!(f.stats.hiz_used);
        let covered = |f: &Frame| {
            (0..96 * 96)
                .filter(|&i| {
                    !is_bg(
                        [f.rgba[i * 4], f.rgba[i * 4 + 1], f.rgba[i * 4 + 2]],
                        on.background,
                    )
                })
                .count()
        };
        let (a, b) = (covered(&base) as i64, covered(&f) as i64);
        assert!((a - b).abs() <= a / 50, "silhouette differs: {a} vs {b}");
        assert!(
            f.stats.drawn_quads <= base.stats.drawn_quads + 1.0,
            "Hi-Z must not draw more"
        );
    }

    #[test]
    fn closer_camera_draws_finer_tiles() {
        let Some(mut r) = gpu() else { return };
        let cage = cube_cage().refine_to(24).unwrap();
        let gc = r.upload(&cage).unwrap();
        let params = PatchParams {
            occlusion: false,
            lmax: 8,
            ..Default::default()
        };
        let finest = |f: &Frame| {
            f.stats
                .tiles_per_level
                .iter()
                .rposition(|&n| n > 0)
                .unwrap_or(0)
        };
        let far = r.render(
            &gc,
            &PatchView::looking_at(vec3(0.0, 0.0, 40.0), Vec3::ZERO),
            &params,
            96,
            96,
        );
        let near = r.render(
            &gc,
            &PatchView::looking_at(vec3(0.0, 0.0, 3.0), Vec3::ZERO),
            &params,
            96,
            96,
        );
        assert!(
            finest(&near) >= finest(&far),
            "near {} vs far {}",
            finest(&near),
            finest(&far)
        );
        assert!(near.stats.drawn_quads > far.stats.drawn_quads);
    }

    #[test]
    fn auto_lmax_raises_the_finest_drawn_level_when_zooming_in() {
        let Some(mut r) = gpu() else { return };
        // The plain cube: six patches, so all detail has to come from the per-frame level.
        let gc = r.upload(&cube_cage()).unwrap();
        let finest = |f: &Frame| f.stats.tiles_per_level.iter().rposition(|&n| n > 0).unwrap_or(0);
        let fixed = PatchParams { occlusion: false, lmax: 1, ..Default::default() };
        let auto = PatchParams { auto_lmax: true, ..fixed };
        let view = |d: f32| PatchView::looking_at(vec3(0.0, 0.0, d), Vec3::ZERO);
        let (w, h) = (128, 128);

        let near_fixed = r.render(&gc, &view(3.0), &fixed, w, h);
        assert_eq!(near_fixed.stats.lmax, 1);
        assert!(finest(&near_fixed) <= 1);

        let far = r.render(&gc, &view(60.0), &auto, w, h);
        let near = r.render(&gc, &view(3.0), &auto, w, h);
        assert!(near.stats.lmax > far.stats.lmax, "lmax near {} far {}", near.stats.lmax, far.stats.lmax);
        assert!(near.stats.lmax > 1);
        assert!(
            finest(&near) > finest(&far) && finest(&near) > finest(&near_fixed),
            "finest near {} far {} fixed {}",
            finest(&near),
            finest(&far),
            finest(&near_fixed)
        );
    }

    #[test]
    fn auto_lmax_goes_below_the_tile_level_through_the_node_queue() {
        let Some(mut r) = gpu() else { return };
        let gc = r.upload(&cube_cage()).unwrap();
        let params = PatchParams { auto_lmax: true, occlusion: false, ..Default::default() };
        let view = PatchView::looking_at(vec3(0.0, 0.0, 0.3), Vec3::ZERO);
        let cam = view.projection(256.0, 256.0);
        let want = auto_subdiv_level(params.lmax, 6, 256.0, cam.p11, cam.focus_dist, params.target_px);
        assert!(want > TILE_LEVEL, "the formula alone asks for level {want}");
        let f = r.render(&gc, &view, &params, 256, 256);
        assert_eq!(f.stats.lmax, want, "the deep level is no longer clamped to the tile level");
        // Tiles are still drawn at levels 0..=TILE_LEVEL (the quadtree depth is in the tile's own address).
        assert!(f.stats.tiles_per_level.iter().rposition(|&n| n > 0).unwrap_or(0) as u32 <= TILE_LEVEL);
        assert_eq!(f.stats.raw_stats[4], 0, "queue full fallbacks");
    }

    /// Which pixels are not background.
    fn mask(f: &Frame, bg: [f32; 4]) -> Vec<bool> {
        (0..f.height).flat_map(|y| (0..f.width).map(move |x| (x, y))).map(|(x, y)| !is_bg(px(f, x, y), bg)).collect()
    }

    fn mask_diff(a: &[bool], b: &[bool]) -> f32 {
        a.iter().zip(b).filter(|(x, y)| x != y).count() as f32 / a.len() as f32
    }

    /// The same frame through the per-patch DFS (the reference) and through the node queue. `lod_scale` is put back to 1 before each
    /// (the renderer adapts it after every frame, which would make the two differ for a reason that has nothing to do with the cull).
    fn dfs_and_queue(r: &mut PatchRenderer, gc: &GpuCage, view: &PatchView, params: &PatchParams) -> (Frame, Frame) {
        r.dfs_only = true;
        r.lod_scale = 1.0;
        let dfs = r.render(gc, view, params, 128, 128);
        r.dfs_only = false;
        r.lod_scale = 1.0;
        let queue = r.render(gc, view, params, 128, 128);
        (dfs, queue)
    }

    /// A refined cube seen from just outside its surface, with a small `target_px` so that tiles are split (the plain 24-quad cube
    /// at the default 3 px never asks for a split below the tile level at this size).
    fn deep_scene(r: &mut PatchRenderer) -> (GpuCage, PatchView) {
        let gc = r.upload(&cube_cage().refine_to(24).unwrap()).unwrap();
        (gc, PatchView::looking_at(vec3(0.0, 0.0, 0.62), Vec3::ZERO))
    }

    #[test]
    fn the_node_queue_draws_the_same_tiles_as_the_dfs() {
        let Some(mut r) = gpu() else { return };
        let (gc, view) = deep_scene(&mut r);
        for (target_px, lmax) in [(1.0, 12), (0.25, 12), (0.25, 14)] {
            let params = PatchParams { occlusion: false, lmax, target_px, ..Default::default() };
            let (dfs, q) = dfs_and_queue(&mut r, &gc, &view, &params);
            assert_eq!(q.stats.lmax, lmax, "the deep level is not clamped to the tile level any more");
            assert!(q.stats.raw_stats[2] > 0);
            assert_eq!(q.stats.raw_stats[3], 0, "list overflow");
            assert_eq!(q.stats.raw_stats[4], 0, "queue overflow");
            assert_eq!(q.stats.tiles_per_level, dfs.stats.tiles_per_level, "target {target_px} lmax {lmax}");
            assert_eq!(q.stats.raw_stats[2], dfs.stats.raw_stats[2]);
            let d = mask_diff(&mask(&q, params.background), &mask(&dfs, params.background));
            assert!(d < 0.001, "{:.3} % of the pixels differ from the DFS picture", d * 100.0);
        }
    }

    #[test]
    fn the_node_queue_reaches_the_deepest_shader_level() {
        let Some(mut r) = gpu() else { return };
        let (gc, view) = deep_scene(&mut r);
        let params = PatchParams { occlusion: false, lmax: SHADER_MAX_LEVEL, target_px: 1.0, ..Default::default() };
        let (dfs, q) = dfs_and_queue(&mut r, &gc, &view, &params);
        println!("deepest queue stats {:?} levels {:?}", q.stats.raw_stats, q.stats.tiles_per_level);
        assert_eq!(q.stats.lmax, SHADER_MAX_LEVEL);
        assert!(q.stats.raw_stats[2] > 0);
        assert_eq!(q.stats.raw_stats[4], 0, "queue overflow");
        assert_eq!(q.stats.tiles_per_level, dfs.stats.tiles_per_level);
    }

    #[test]
    fn a_full_queue_still_draws_the_whole_surface() {
        let Some(mut r) = gpu() else { return };
        let (gc, view) = deep_scene(&mut r);
        let params = PatchParams { occlusion: false, lmax: 12, target_px: 0.25, ..Default::default() };
        let (dfs, _) = dfs_and_queue(&mut r, &gc, &view, &params);
        // Squeeze the queue to 8 nodes (the buffers stay big, the shader only uses `cfg3.z`): the splits that do not fit are
        // emitted as tiles instead, and are counted.
        r.ensure_queue();
        r.q_cap = 8;
        r.dfs_only = false;
        r.lod_scale = 1.0;
        let q = r.render(&gc, &view, &params, 128, 128);
        println!("tiny queue stats {:?}", q.stats.raw_stats);
        assert!(q.stats.raw_stats[4] > 0, "the squeeze should have been hit: {:?}", q.stats.raw_stats);
        // Coarser tiles where a split was refused, but nothing missing.
        let d = mask_diff(&mask(&q, params.background), &mask(&dfs, params.background));
        assert!(d < 0.01, "{:.2} % of the pixels differ", d * 100.0);
    }

    /// Camera orbiting close to an off-centre cube: patches keep entering and leaving the view, and
    /// Hi-Z (last frame's depth) must never hide one of them. The cube uses the winding of the app's
    /// own cube, which mixes outward and inward faces.
    #[test]
    fn hiz_never_hides_patches_that_enter_the_view() {
        let (Some(mut on), Some(mut off)) = (gpu(), gpu()) else { return };
        let pos = vec![
            vec3(-1.0, -1.0, -1.0), vec3(1.0, -1.0, -1.0), vec3(1.0, 1.0, -1.0), vec3(-1.0, 1.0, -1.0),
            vec3(-1.0, -1.0, 1.0), vec3(1.0, -1.0, 1.0), vec3(1.0, 1.0, 1.0), vec3(-1.0, 1.0, 1.0),
        ];
        let quads = vec![[0, 1, 2, 3], [4, 5, 6, 7], [0, 1, 5, 4], [3, 2, 6, 7], [1, 2, 6, 5], [0, 3, 7, 4]];
        let cage = Cage::from_quads(pos, quads).unwrap();
        let (gon, goff) = (on.upload(&cage).unwrap(), off.upload(&cage).unwrap());
        let (w, h) = (160u32, 120u32);
        let covered = |f: &Frame| f.rgba.chunks(4).filter(|p| p[0] != f.rgba[0] || p[1] != f.rgba[1]).count();
        for i in 0..60 {
            let (az, dist) = (i as f32 * 0.19, 1.5 + 0.1 * (i % 5) as f32);
            let eye = vec3(az.cos() * 0.8, az.sin() * 0.8, 0.6).normalize() * dist;
            let fwd = (-eye).normalize();
            let right = fwd.cross(Vec3::Z).normalize();
            let up = right.cross(fwd);
            let cam = PatchProjection::from_screen(eye, right, up, fwd, 140.0, [w as f32 * 0.5, h as f32 * 0.5], w as f32, h as f32, 0.01);
            let p_on = PatchParams { occlusion: true, ..Default::default() };
            let p_off = PatchParams { occlusion: false, ..p_on };
            let (a, b) = (on.render_with(&gon, &cam, &p_on, w, h), off.render_with(&goff, &cam, &p_off, w, h));
            let (ca, cb) = (covered(&a), covered(&b));
            assert!(ca * 100 >= cb * 99, "frame {i}: Hi-Z hid geometry ({ca} px vs {cb} px)");
        }
    }

    #[test]
    fn a_cage_behind_the_camera_draws_nothing() {
        let Some(mut r) = gpu() else { return };
        let gc = r.upload(&cube_cage().refine_to(24).unwrap()).unwrap();
        let params = PatchParams::default();
        let view = PatchView::looking_at(vec3(0.0, 0.0, 10.0), vec3(0.0, 0.0, 20.0));
        let f = r.render(&gc, &view, &params, 64, 64);
        assert_eq!(f.stats.drawn_quads, 0.0);
        assert!(is_bg(px(&f, 32, 32), params.background));
    }

    #[test]
    fn f16_conversion_matches_known_values_and_round_trips() {
        for (v, bits) in [(0.0_f32, 0x0000_u16), (1.0, 0x3C00), (-2.0, 0xC000), (0.5, 0x3800), (65504.0, 0x7BFF), (1.0 / 1024.0, 0x1400)] {
            assert_eq!(f32_to_f16(v), bits, "{v}");
            assert_eq!(f16_to_f32(bits), v, "{v}");
        }
        assert_eq!(f32_to_f16(1.0e9), 0x7BFF, "beyond the range clamps to the largest finite half");
        assert_eq!(f32_to_f16(-1.0e9), 0xFBFF);
        assert_eq!(f32_to_f16(2.0_f32.powi(-24)), 0x0001, "smallest subnormal");
        assert_eq!(f32_to_f16(1.0e-9), 0x0000, "underflow");
        // Round to nearest even: 1 + 2^-11 is exactly between 1.0 and the next half, and ties go to the even one (1.0).
        assert_eq!(f32_to_f16(1.0 + 2.0_f32.powi(-11)), 0x3C00);
        assert_eq!(f32_to_f16(1.0 + 3.0 * 2.0_f32.powi(-11)), 0x3C02);
        // Every half value survives a trip through f32.
        for h in (0u16..0x7C00).chain(0x8000..0xFC00) {
            assert_eq!(f32_to_f16(f16_to_f32(h)), h, "{h:#06x}");
        }
    }

    fn flat_tile(h: f32) -> Vec<f32> {
        vec![h; DISP_TILE_SAMPLES]
    }

    fn covered_px(f: &Frame, bg: [f32; 4]) -> i64 {
        (0..(f.width * f.height) as usize).filter(|&i| !is_bg([f.rgba[i * 4], f.rgba[i * 4 + 1], f.rgba[i * 4 + 2]], bg)).count() as i64
    }

    #[test]
    fn a_flat_displacement_tile_swells_or_shrinks_the_surface() {
        let Some(mut r) = gpu() else { return };
        let cage = cube_cage().refine_to(24).unwrap();
        let mut gc = r.upload(&cage).unwrap();
        let view = PatchView::looking_at(vec3(3.0, 2.5, 4.0), Vec3::ZERO);
        let params = PatchParams { occlusion: false, ..Default::default() };
        let base = covered_px(&r.render(&gc, &view, &params, 128, 128), params.background);
        let pc = gc.patch_count();
        let all = |h: f32| -> Vec<(u32, Vec<f32>)> { (0..pc).map(|p| (p, flat_tile(h))).collect() };
        let mut cover = |h: f32| {
            let t = all(h);
            let refs: Vec<(u32, &[f32])> = t.iter().map(|(p, v)| (*p, v.as_slice())).collect();
            r.set_displacement(&mut gc, &refs).unwrap();
            covered_px(&r.render(&gc, &view, &params, 128, 128), params.background)
        };
        let (up, down) = (cover(0.2), cover(-0.2));
        assert!(up > base + base / 20, "outward displacement must grow the silhouette: {up} vs {base}");
        assert!(down < base - base / 20, "inward displacement must shrink it: {down} vs {base}");
        // Clearing the tiles gives the undisplaced picture back.
        r.set_displacement(&mut gc, &[]).unwrap();
        let again = covered_px(&r.render(&gc, &view, &params, 128, 128), params.background);
        assert!((again - base).abs() <= base / 100, "cleared tiles must restore the surface: {again} vs {base}");
    }

    #[test]
    fn bad_displacement_is_refused_and_changes_nothing() {
        let Some(r) = gpu() else { return };
        let cage = cube_cage().refine_to(24).unwrap();
        let mut gc = r.upload(&cage).unwrap();
        let good = flat_tile(0.1);
        let short = vec![0.0_f32; 10];
        let mut nan = flat_tile(0.1);
        nan[5] = f32::NAN;
        let pc = gc.patch_count();
        for (name, tiles) in [
            ("missing patch", vec![(pc, good.as_slice())]),
            ("twice", vec![(0, good.as_slice()), (0, good.as_slice())]),
            ("short tile", vec![(0, short.as_slice())]),
            ("nan", vec![(0, nan.as_slice())]),
        ] {
            let e = r.set_displacement(&mut gc, &tiles);
            assert!(matches!(e, Err(RenderError::BadDisplacement(_))), "{name}: {e:?}");
            assert!(gc.disp.is_none(), "{name}: nothing may have been bound");
        }
    }

    /// `set_displacement`'s per-tile loop before `pack_tile` (the reference): every sample went to f16 and back for the
    /// bound and again to be packed.
    fn pack_tile_reference(h: &[f32], out: &mut [u32]) -> Option<u32> {
        if h.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let dmax = h.iter().map(|v| f16_to_f32(f32_to_f16(*v)).abs()).fold(0.0_f32, f32::max).to_bits();
        out.fill(0);
        for (k, v) in h.iter().enumerate() {
            out[k >> 1] |= (f32_to_f16(*v) as u32) << (16 * (k & 1));
        }
        Some(dmax)
    }

    /// A tile of finite heights from the whole f16 range and beyond it: both signs, zeros, half subnormals, rounding ties,
    /// values past 65520 (clamped), all from a fixed seed.
    fn wide_tile(seed: u64) -> Vec<f32> {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..DISP_TILE_SAMPLES)
            .map(|i| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let r = (x >> 33) as u32;
                let sign = if r & 1 == 0 { 1.0 } else { -1.0 };
                match r % 11 {
                    0 => 0.0,
                    1 => -0.0,
                    2 => 70_000.0 * sign,
                    3 => 6.103_515_6e-5 * sign,
                    4 => (1.0 + (i % 2048) as f32 / 2048.0) * 2.0_f32.powi(-15) * sign,
                    5 => f16_to_f32((r >> 4) as u16 & 0x7BFF) * sign,
                    _ => sign * ((r >> 8) as f32 / (1u32 << 24) as f32) * 2.0_f32.powi((r >> 3) as i32 % 40 - 24),
                }
            })
            .collect()
    }

    #[test]
    fn one_pass_packing_is_the_old_packing_bit_for_bit() {
        for seed in 0..12 {
            let h = wide_tile(seed);
            let (mut a, mut b) = (vec![0xDEAD_BEEF_u32; DISP_TILE_WORDS], vec![0xDEAD_BEEF_u32; DISP_TILE_WORDS]);
            assert_eq!(pack_tile(&h, &mut a), pack_tile_reference(&h, &mut b), "peak, seed {seed}");
            assert_eq!(a, b, "words, seed {seed}");
        }
        // An untouched tile, and a tile whose only large value is the last (odd, lone) sample.
        let mut last = vec![0.0_f32; DISP_TILE_SAMPLES];
        last[DISP_TILE_SAMPLES - 1] = -123.456;
        for h in [vec![0.0_f32; DISP_TILE_SAMPLES], last] {
            let (mut a, mut b) = (vec![0u32; DISP_TILE_WORDS], vec![0u32; DISP_TILE_WORDS]);
            assert_eq!(pack_tile(&h, &mut a), pack_tile_reference(&h, &mut b));
            assert_eq!(a, b);
        }
        // NaN / infinity anywhere (first, middle, the lone last sample) is refused.
        for at in [0, 5, DISP_TILE_SAMPLES - 1] {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut h = wide_tile(1);
                h[at] = bad;
                let mut out = vec![0u32; DISP_TILE_WORDS];
                assert_eq!(pack_tile(&h, &mut out), None, "{bad} at {at}");
            }
        }
    }

    /// `wide_tile` saturates the bound (65504) in every tile, so it cannot see a wrong peak: here the one largest height
    /// sits at a chosen sample (an even one, an odd one, the first, the lone last) over small values, both signs.
    #[test]
    fn the_peak_is_found_wherever_the_largest_height_is() {
        for at in [0, 1, 2, 3, 4096, 4097, 33_024, 33_025, DISP_TILE_SAMPLES - 2, DISP_TILE_SAMPLES - 1] {
            for peak in [0.7321_f32, -0.7321, 1234.567, -3.0e-5] {
                let mut h: Vec<f32> = wide_tile(7).iter().map(|v| v.clamp(-1.0e-5, 1.0e-5)).collect();
                h[at] = peak;
                let (mut a, mut b) = (vec![0u32; DISP_TILE_WORDS], vec![0u32; DISP_TILE_WORDS]);
                let (got, want) = (pack_tile(&h, &mut a), pack_tile_reference(&h, &mut b));
                assert_eq!(got, want, "peak {peak} at {at}");
                assert_eq!(f32::from_bits(got.unwrap()), f16_to_f32(f32_to_f16(peak.abs())), "peak {peak} at {at} is the largest |h| as stored");
                assert_eq!(a, b, "words, peak {peak} at {at}");
            }
        }
    }

    #[test]
    fn packing_does_not_depend_on_the_thread_count() {
        let tiles: Vec<Vec<f32>> = (0..9)
            .map(|i| {
                let mut h = wide_tile(100 + i);
                if i == 6 {
                    h[77] = f32::NAN;
                }
                h
            })
            .collect();
        let list: Vec<(u32, &[f32])> = tiles.iter().enumerate().map(|(i, h)| (i as u32 * 3, h.as_slice())).collect();
        let one = pack_tiles(&list, 1);
        for threads in [2, 4, 8, 64] {
            assert_eq!(pack_tiles(&list, threads), one, "{threads} threads");
        }
        for (i, h) in tiles.iter().enumerate() {
            let mut reference = vec![0u32; DISP_TILE_WORDS];
            let peak = pack_tile_reference(h, &mut reference);
            assert_eq!(one.1[i], peak, "tile {i}");
            if peak.is_some() {
                assert_eq!(&one.0[i * DISP_TILE_WORDS..(i + 1) * DISP_TILE_WORDS], reference.as_slice(), "tile {i}");
            }
        }
        assert_eq!(one.1[6], None);
        // No tiles at all is fine too.
        assert_eq!(pack_tiles(&[], 4), (vec![], vec![]));
    }
}
