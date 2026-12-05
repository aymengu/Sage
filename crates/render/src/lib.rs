//! wgpu viewport renderer. Knows nothing about the UI toolkit or the document:
//! it consumes a `Mesh` (evaluated geometry) and a `Camera`, and draws into an
//! offscreen texture that a host (gpui, egui, a CLI) can present or read back.

use bytemuck::{Pod, Zeroable};
use forge_geometry::Mesh;
use glam::{Mat4, Vec3, Vec4};

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Orbit camera.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub target: Vec3,
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self { target: Vec3::ZERO, distance: 5.0, yaw: 0.6, pitch: 0.4, fov_y: 45f32.to_radians() }
    }
}

impl Camera {
    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + self.distance * Vec3::new(cy * cp, sp, sy * cp)
    }
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let view = Mat4::look_at_rh(self.eye(), self.target, Vec3::Y);
        let proj = Mat4::perspective_rh(self.fov_y, aspect.max(1e-3), 0.05, 1000.0);
        proj * view
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    pos: [f32; 3],
    normal: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    fwd: [f32; 4],
    key_dir: [f32; 4],
    up: [f32; 4],
    sky: [f32; 4],
    ground: [f32; 4],
    base: [f32; 4],
    wire: [f32; 4],
    picked_wire: [f32; 4],
    tint: [f32; 4],
    point: [f32; 4],
    picked_point: [f32; 4],
    /// width, height, point size in physical pixels, face dot size in physical pixels
    screen: [f32; 4],
    outline: [f32; 4],
    /// outline width in physical pixels, unused
    extra: [f32; 4],
}

fn premul(c: [f32; 4]) -> [f32; 4] {
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
}

/// Number of MSAA samples used by [`Renderer::new`].
pub const DEFAULT_SAMPLES: u32 = 4;

/// Projection described exactly the way the app's CPU `Proj` does it, so the GPU
/// solid lines up pixel-for-pixel with the CPU-drawn lines, grid and gizmos.
///
/// Camera space is `q = (dot(p-eye, right), dot(p-eye, up), dot(p-eye, forward))`
/// and the pixel position is
/// * perspective: `(cx + qx/qz*focal_px, cy - qy/qz*focal_px)`
/// * orthographic: `(cx + qx*k, cy - qy*k)` with `k = focal_px / dist`
///
/// `center_px` is relative to the top-left of the render target.
#[derive(Clone, Copy, Debug)]
pub struct ScreenView {
    pub eye: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    pub focal_px: f32,
    pub center_px: [f32; 2],
    pub ortho: bool,
    pub dist: f32,
    pub near: f32,
    pub far: f32,
}

impl ScreenView {
    fn to_camera(&self, p: Vec3) -> Vec3 {
        let d = p - self.eye;
        Vec3::new(d.dot(self.right), d.dot(self.up), d.dot(self.forward))
    }

    /// CPU reference projection (same formulas as the app's `Proj::pt`).
    /// `None` when the point is behind the near plane in perspective mode.
    pub fn project(&self, p: Vec3) -> Option<[f32; 2]> {
        let q = self.to_camera(p);
        if self.ortho {
            let k = self.focal_px / self.dist;
            Some([self.center_px[0] + q.x * k, self.center_px[1] - q.y * k])
        } else if q.z > self.near {
            Some([
                self.center_px[0] + q.x / q.z * self.focal_px,
                self.center_px[1] - q.y / q.z * self.focal_px,
            ])
        } else {
            None
        }
    }

    /// What the overlay's CPU depth test calls nearness (`1 / z` in perspective, `-z` orthographic, `z` = distance along
    /// `forward`) for a hardware depth value `d` in 0..1 as `render_depth` returns it; `-inf` where nothing was drawn
    /// (`d >= 1`).
    pub fn nearness_from_depth(&self, d: f32) -> f32 {
        if !(d < 1.0) {
            return f32::NEG_INFINITY;
        }
        if self.ortho {
            -((d - 0.5) * 2.0 * self.far)
        } else {
            let (n, f) = (self.near, self.far);
            (f - d * (f - n)) / (f * n)
        }
    }

    /// World -> clip matrix for a `width` x `height` target (wgpu depth range 0..1).
    pub fn view_proj(&self, width: f32, height: f32) -> Mat4 {
        let view = Mat4::from_cols(
            Vec4::new(self.right.x, self.up.x, self.forward.x, 0.0),
            Vec4::new(self.right.y, self.up.y, self.forward.y, 0.0),
            Vec4::new(self.right.z, self.up.z, self.forward.z, 0.0),
            Vec4::new(-self.right.dot(self.eye), -self.up.dot(self.eye), -self.forward.dot(self.eye), 1.0),
        );
        let (hw, hh) = (width * 0.5, height * 0.5);
        let ox = (self.center_px[0] - hw) / hw;
        let oy = (hh - self.center_px[1]) / hh;
        // Rows of the projection matrix, written row-wise then transposed into columns.
        let rows: [[f32; 4]; 4] = if self.ortho {
            let k = self.focal_px / self.dist;
            let far = self.far;
            [
                [k / hw, 0.0, 0.0, ox],
                [0.0, k / hh, 0.0, oy],
                [0.0, 0.0, 1.0 / (2.0 * far), 0.5],
                [0.0, 0.0, 0.0, 1.0],
            ]
        } else {
            let (n, f) = (self.near, self.far);
            [
                [self.focal_px / hw, 0.0, ox, 0.0],
                [0.0, self.focal_px / hh, oy, 0.0],
                [0.0, 0.0, f / (f - n), -f * n / (f - n)],
                [0.0, 0.0, 1.0, 0.0],
            ]
        };
        let proj = Mat4::from_cols(
            Vec4::new(rows[0][0], rows[1][0], rows[2][0], rows[3][0]),
            Vec4::new(rows[0][1], rows[1][1], rows[2][1], rows[3][1]),
            Vec4::new(rows[0][2], rows[1][2], rows[2][2], rows[3][2]),
            Vec4::new(rows[0][3], rows[1][3], rows[2][3], rows[3][3]),
        );
        proj * view
    }
}

/// Look and lighting of one draw. Output pixels are premultiplied RGBA8: where nothing
/// is drawn they equal `background`, so a transparent background (alpha 0) can be
/// composited over other UI.
#[derive(Clone, Copy, Debug)]
pub struct RenderParams {
    pub background: [f32; 4],
    pub base_color: [f32; 3],
    /// 1.0 = opaque (depth tested and written). Below 1.0 the mesh is blended with no
    /// depth writes, so it reads as see-through ("X-ray").
    pub opacity: f32,
    /// Direction towards the key light, world space (need not be normalised).
    pub key_dir: Vec3,
    pub key_strength: f32,
    /// World-space up used by the hemisphere fill light.
    pub world_up: Vec3,
    pub sky: [f32; 3],
    pub ground: [f32; 3],
}

impl Default for RenderParams {
    fn default() -> Self {
        Self {
            background: [0.1, 0.1, 0.12, 1.0],
            base_color: [0.72, 0.74, 0.80],
            opacity: 1.0,
            key_dir: Vec3::new(0.4, 0.8, 0.5),
            key_strength: 0.45,
            world_up: Vec3::Y,
            sky: [0.62, 0.62, 0.66],
            ground: [0.30, 0.30, 0.32],
        }
    }
}

#[derive(Debug)]
pub enum RenderError {
    NoAdapter,
    Device(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAdapter => write!(f, "no suitable GPU adapter found"),
            Self::Device(e) => write!(f, "device error: {e}"),
        }
    }
}
impl std::error::Error for RenderError {}

/// A face corner: an index into the point list.
pub trait Index: Copy + Sync {
    fn ix(self) -> usize;
}
impl Index for u32 {
    fn ix(self) -> usize {
        self as usize
    }
}
impl Index for usize {
    fn ix(self) -> usize {
        self
    }
}

/// A point of a mesh.
pub trait Point: Copy + Sync {
    fn xyz(self) -> [f32; 3];
}
impl Point for Vec3 {
    fn xyz(self) -> [f32; 3] {
        self.to_array()
    }
}
impl Point for [f32; 3] {
    fn xyz(self) -> [f32; 3] {
        self
    }
}

/// Where a vertex's data comes from, so moved points can be written again without rebuilding anything:
/// (point, face whose normal it carries or `NONE`).
type Source = (u32, u32);

const NONE: u32 = u32::MAX;

/// Newell's normal of a polygon, normalised (the same sums as `Mesh::face_normal`).
fn face_normal<P: Point, I: Index>(pos: &[P], f: &[I]) -> Vec3 {
    let mut n = Vec3::ZERO;
    for k in 0..f.len() {
        let a = Vec3::from_array(pos[f[k].ix()].xyz());
        let b = Vec3::from_array(pos[f[(k + 1) % f.len()].ix()].xyz());
        n.x += (a.y - b.y) * (a.z + b.z);
        n.y += (a.z - b.z) * (a.x + b.x);
        n.z += (a.x - b.x) * (a.y + b.y);
    }
    n.normalize_or_zero()
}

/// Flat-shaded, indexed triangles (fan triangulation, one normal per face) in parts of at most `max_verts` vertices and
/// `max_indices` indices, each handed to `emit`.
///
/// The shader takes the normal from each triangle's FIRST vertex (`@interpolate(flat)`), so only that vertex has to
/// carry the face's normal and every other corner can be shared with the neighbouring faces. A face claims one of its
/// points as its provoking vertex (a corner that is in all of its fan triangles) and its triangles are written rotated
/// so that corner comes first; only a face whose candidates are taken gets a copy of a point. A closed quad mesh needs
/// about one vertex per face instead of six, with the same triangles, winding and normals.
fn build_parts<'a, P: Point, I: Index + 'a>(
    pos: &[P],
    faces: impl Iterator<Item = &'a [I]>,
    max_verts: usize,
    max_indices: usize,
    mut emit: impl FnMut(&[Vertex], &[u32], &[Source]),
) {
    let mut sources: Vec<Source> = Vec::with_capacity((pos.len() + pos.len() / 8).min(max_verts));
    let mut local = vec![NONE; pos.len()];
    let mut used: Vec<u32> = Vec::new();
    let mut verts: Vec<Vertex> = Vec::with_capacity((pos.len() + pos.len() / 8).min(max_verts));
    let mut claimed: Vec<bool> = Vec::with_capacity(verts.capacity());
    let mut idx: Vec<u32> = Vec::with_capacity((pos.len() * 6).min(max_indices));
    let mut li: Vec<u32> = Vec::with_capacity(8);
    for (fi, face) in faces.enumerate() {
        let m = face.len();
        if m < 3 || face.iter().any(|&i| i.ix() >= pos.len()) {
            continue;
        }
        // A face too big for an empty part cannot be drawn at all.
        if m + 1 > max_verts || 3 * (m - 2) > max_indices {
            continue;
        }
        if verts.len() + m + 1 > max_verts || idx.len() + 3 * (m - 2) > max_indices {
            emit(&verts, &idx, &sources);
            verts.clear();
            sources.clear();
            claimed.clear();
            idx.clear();
            for p in used.drain(..) {
                local[p as usize] = NONE;
            }
        }
        li.clear();
        for &p in face {
            let p = p.ix();
            let mut v = local[p];
            if v == NONE {
                v = verts.len() as u32;
                local[p] = v;
                used.push(p as u32);
                verts.push(Vertex { pos: pos[p].xyz(), normal: [0.0; 3] });
                sources.push((p as u32, NONE));
                claimed.push(false);
            }
            li.push(v);
        }
        let n = face_normal(pos, face).to_array();
        let first = if !claimed[li[0] as usize] {
            0
        } else if m == 4 && !claimed[li[2] as usize] {
            2
        } else {
            li[0] = verts.len() as u32;
            verts.push(Vertex { pos: pos[face[0].ix()].xyz(), normal: [0.0; 3] });
            sources.push((face[0].ix() as u32, NONE));
            claimed.push(false);
            0
        };
        let v = li[first] as usize;
        verts[v].normal = n;
        sources[v].1 = fi as u32;
        claimed[v] = true;
        if first == 0 {
            for k in 1..m - 1 {
                idx.extend_from_slice(&[li[0], li[k], li[k + 1]]);
            }
        } else {
            // Quad (0,1,2) + (0,2,3), both rotated so corner 2 leads.
            idx.extend_from_slice(&[li[2], li[0], li[1], li[2], li[3], li[0]]);
        }
    }
    if !idx.is_empty() {
        emit(&verts, &idx, &sources);
    }
}

/// The vertices of a part again, from moved points and the same faces. Split over threads when there are many.
fn refresh_vertices<P: Point, I: Index>(pos: &[P], faces: &[Vec<I>], sources: &[Source]) -> Vec<Vertex> {
    let mut out = vec![Vertex { pos: [0.0; 3], normal: [0.0; 3] }; sources.len()];
    refresh_vertices_into(&mut out, pos, faces, sources);
    out
}

/// [`refresh_vertices`] written into `out` (same length as `sources`), so the caller can reuse one buffer
/// across calls instead of allocating a new Vec each time. Every entry is fully overwritten.
fn refresh_vertices_into<P: Point, I: Index>(out: &mut [Vertex], pos: &[P], faces: &[Vec<I>], sources: &[Source]) {
    debug_assert_eq!(out.len(), sources.len());
    let fill = |out: &mut [Vertex], src: &[Source]| {
        // The corners of one face sit next to each other, so its normal is worked out once for the run instead of
        // once per corner (four times for a quad). The values are the same whatever the order.
        let (mut last_f, mut last_n) = (NONE, [0.0_f32; 3]);
        for (v, &(p, f)) in out.iter_mut().zip(src) {
            v.pos = pos[p as usize].xyz();
            v.normal = if f == NONE {
                [0.0; 3]
            } else {
                if f != last_f {
                    last_f = f;
                    last_n = face_normal(pos, &faces[f as usize]).to_array();
                }
                last_n
            };
        }
    };
    const PER_THREAD: usize = 50_000;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).min(sources.len() / PER_THREAD).max(1);
    if threads == 1 {
        fill(out, sources);
        return;
    }
    let per = sources.len().div_ceil(threads);
    std::thread::scope(|scope| {
        for (o, s) in out.chunks_mut(per).zip(sources.chunks(per)) {
            let fill = &fill;
            scope.spawn(move || fill(o, s));
        }
    });
}

/// Vertices per block when looking for what changed, and the gap (in vertices) below which two dirty blocks are
/// written as one range.
const DIRTY_BLOCK: usize = 256;
const DIRTY_GAP: usize = 1024;
/// Points per chunk of the moved-point summary.
const CHUNK: usize = 64;

/// Which points moved since the last upload, with a per-chunk running count to ask "did anything in this index
/// range move?" in constant time.
struct Moved {
    flags: Vec<bool>,
    count: usize,
    /// `prefix[c]` = moved points in chunks before `c`.
    prefix: Vec<u32>,
}

impl Moved {
    fn any_in(&self, lo: u32, hi: u32) -> bool {
        let (a, b) = (lo as usize / CHUNK, (hi as usize / CHUNK).min(self.prefix.len() - 2));
        self.prefix[b + 1] > self.prefix[a]
    }
}

/// Per point: did it move since `last`? Split over threads when there are many.
fn moved_points<P: Point>(pos: &[P], last: &[[f32; 3]]) -> Moved {
    let n = pos.len();
    let nch = n.div_ceil(CHUNK);
    let mut flags = vec![false; n];
    let mut counts = vec![0u32; nch];
    let fill = |fl: &mut [bool], ct: &mut [u32], pp: &[P], ll: &[[f32; 3]]| {
        for (((f, c), p), l) in fl.chunks_mut(CHUNK).zip(ct.iter_mut()).zip(pp.chunks(CHUNK)).zip(ll.chunks(CHUNK)) {
            let mut k = 0;
            for ((fi, pi), li) in f.iter_mut().zip(p).zip(l) {
                let m = pi.xyz() != *li;
                *fi = m;
                k += m as u32;
            }
            *c = k;
        }
    };
    let threads = std::thread::available_parallelism().map_or(1, |t| t.get()).min(8).min(n / 200_000).max(1);
    if threads == 1 {
        fill(&mut flags, &mut counts, pos, last);
    } else {
        let per = nch.div_ceil(threads); // chunks per thread
        std::thread::scope(|scope| {
            let parts = flags.chunks_mut(per * CHUNK).zip(counts.chunks_mut(per)).zip(pos.chunks(per * CHUNK).zip(last.chunks(per * CHUNK)));
            for ((fl, ct), (pp, ll)) in parts {
                let fill = &fill;
                scope.spawn(move || fill(fl, ct, pp, ll));
            }
        });
    }
    let mut prefix = Vec::with_capacity(nch + 1);
    let mut acc = 0u32;
    prefix.push(0);
    for c in counts {
        acc += c;
        prefix.push(acc);
    }
    Moved { flags, count: acc as usize, prefix }
}

/// For each block of vertices, the lowest and highest point index it reads (its own points and the points of the
/// faces whose normals it carries), so a block whose index range holds no moved point is skipped without looking at
/// a single face.
fn block_spans<I: Index>(faces: &[Vec<I>], sources: &[Source]) -> Vec<(u32, u32)> {
    let span = |b: &[Source]| {
        let (mut lo, mut hi) = (u32::MAX, 0u32);
        for &(p, f) in b {
            lo = lo.min(p);
            hi = hi.max(p);
            if f != NONE {
                for i in &faces[f as usize] {
                    let i = i.ix() as u32;
                    lo = lo.min(i);
                    hi = hi.max(i);
                }
            }
        }
        (lo, hi)
    };
    let blocks = sources.len().div_ceil(DIRTY_BLOCK);
    let mut out = vec![(0u32, 0u32); blocks];
    let threads = std::thread::available_parallelism().map_or(1, |t| t.get()).min(8).min(blocks / 512).max(1);
    if threads == 1 {
        for (o, b) in out.iter_mut().zip(sources.chunks(DIRTY_BLOCK)) {
            *o = span(b);
        }
    } else {
        let per = blocks.div_ceil(threads);
        std::thread::scope(|scope| {
            for (o, src) in out.chunks_mut(per).zip(sources.chunks(per * DIRTY_BLOCK)) {
                let span = &span;
                scope.spawn(move || {
                    for (o, b) in o.iter_mut().zip(src.chunks(DIRTY_BLOCK)) {
                        *o = span(b);
                    }
                });
            }
        });
    }
    out
}

/// Ranges of vertices (whole blocks) whose data is out of date: the vertex's point moved, or the face whose normal it
/// carries has a moved point. Blocks close together are joined.
fn dirty_ranges<I: Index>(faces: &[Vec<I>], sources: &[Source], spans: &[(u32, u32)], moved: &Moved) -> Vec<std::ops::Range<usize>> {
    let flags = &moved.flags;
    let dirty_block = |bi: usize, b: &[Source]| {
        if let Some(&(lo, hi)) = spans.get(bi) {
            if lo <= hi && !moved.any_in(lo, hi) {
                return false;
            }
        }
        b.iter().any(|&(p, f)| flags[p as usize] || (f != NONE && faces[f as usize].iter().any(|i| flags[i.ix()])))
    };
    let blocks = sources.len().div_ceil(DIRTY_BLOCK);
    let mut dirty = vec![false; blocks];
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).min(blocks / 512).max(1);
    if threads == 1 {
        for (bi, (d, b)) in dirty.iter_mut().zip(sources.chunks(DIRTY_BLOCK)).enumerate() {
            *d = dirty_block(bi, b);
        }
    } else {
        let per = blocks.div_ceil(threads); // blocks per thread
        std::thread::scope(|scope| {
            for (t, (d, src)) in dirty.chunks_mut(per).zip(sources.chunks(per * DIRTY_BLOCK)).enumerate() {
                let dirty_block = &dirty_block;
                scope.spawn(move || {
                    for (k, (d, b)) in d.iter_mut().zip(src.chunks(DIRTY_BLOCK)).enumerate() {
                        *d = dirty_block(t * per + k, b);
                    }
                });
            }
        });
    }
    let mut out: Vec<std::ops::Range<usize>> = vec![];
    for i in (0..blocks).filter(|&i| dirty[i]) {
        let (a, b) = (i * DIRTY_BLOCK, ((i + 1) * DIRTY_BLOCK).min(sources.len()));
        match out.last_mut() {
            Some(r) if a <= r.end + DIRTY_GAP => r.end = b,
            _ => out.push(a..b),
        }
    }
    out
}

struct Part {
    verts: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
    /// Kept only for meshes made by `upload_faces` (see `update_points`).
    sources: Vec<Source>,
    /// Per block of `DIRTY_BLOCK` vertices, the range of point indices it reads (see `block_spans`).
    spans: Vec<(u32, u32)>,
}

/// A mesh already uploaded to the GPU. Re-use it across frames so orbiting a large model
/// costs no vertex rebuild or upload.
pub struct GpuMesh {
    /// One part unless the mesh is too big for a single buffer of this device.
    parts: Vec<Part>,
    triangles: usize,
    bytes: u64,
    /// Points and faces it was built from, for `update_points`.
    points: usize,
    faces: usize,
    /// Positions as last written to the buffers (only for meshes made by `upload_faces`), so `update_points` can
    /// rewrite just the vertices a sculpt stroke touched.
    last: Vec<[f32; 3]>,
}

impl GpuMesh {
    /// Number of triangles after fan triangulation.
    pub fn triangle_count(&self) -> usize {
        self.triangles
    }
    /// Bytes of vertex and index buffers this mesh holds on the GPU.
    pub fn buffer_bytes(&self) -> u64 {
        self.bytes
    }
}

/// The edges of a mesh on the GPU: its points once (12 bytes each) and a line index pair per unique edge.
pub struct GpuWire {
    points: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
    npoints: usize,
    /// One u32 per point: 0 = not drawn, 1 = point, 2 = picked point.
    flags: wgpu::Buffer,
    picked: Option<wgpu::Buffer>,
    picked_count: u32,
    /// Triangle indices of the picked faces (`set_tint_triangles`).
    tint: Option<wgpu::Buffer>,
    tint_count: u32,
    /// X-ray face dots (`set_face_dots`): their own positions and flags, drawn without a depth test.
    fdots: Option<FaceDots>,
}

/// Thick silhouette segments of the selected objects (`Renderer::upload_outline`), depth-tested against the meshes.
pub struct GpuOutline {
    segs: wgpu::Buffer,
    count: u32,
}

struct FaceDots {
    pos: wgpu::Buffer,
    flags: wgpu::Buffer,
    count: u32,
}

/// Colours (straight RGBA, alpha 1 = solid) and size of the GPU edit overlay. An alpha of 0 switches a part off.
#[derive(Clone, Copy, Debug, Default)]
pub struct WireStyle {
    pub edge: [f32; 4],
    pub picked_edge: [f32; 4],
    pub point: [f32; 4],
    pub picked_point: [f32; 4],
    /// Translucent fill of the picked faces.
    pub tint: [f32; 4],
    /// Diameter of a point in physical pixels (0 = no points).
    pub point_px: f32,
    /// Diameter of a face dot in physical pixels (0 = no face dots). They use `point` / `picked_point` colours.
    pub face_dot_px: f32,
    /// Colour (straight RGBA) and width in physical pixels of the outline segments (`GpuOutline`); 0 = off.
    pub outline: [f32; 4],
    pub outline_px: f32,
}

impl GpuWire {
    /// Number of line segments.
    pub fn edge_count(&self) -> usize {
        self.count as usize / 2
    }
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    opaque: wgpu::RenderPipeline,
    translucent: wgpu::RenderPipeline,
    /// Depth only, one sample, no colour: `render_depth` (the depth the overlay's picking reads back).
    depth_only: wgpu::RenderPipeline,
    wire: wgpu::RenderPipeline,
    picked_wire: wgpu::RenderPipeline,
    tint: wgpu::RenderPipeline,
    points: wgpu::RenderPipeline,
    /// Like `points` but with no depth test (X-ray face dots).
    face_dots: wgpu::RenderPipeline,
    outline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    samples: u32,
    info: String,
    /// The device can copy a depth texture into a buffer (`render_depth`); a software or GL device may not.
    depth_copy: bool,
    /// Vertex scratch reused by `update_points`, so a sculpt stroke does not allocate and zero tens of MB each time.
    scratch: std::sync::Mutex<Vec<Vertex>>,
}

impl Renderer {
    /// GPU name, backend, device type and driver, for benchmark reports.
    /// Whether [`Renderer::render_depth`] works on this device. When it does not (some software and GL devices cannot copy
    /// a depth texture into a buffer) calling it would be a wgpu validation panic: use the CPU depth fill instead.
    pub fn can_render_depth(&self) -> bool {
        self.depth_copy
    }

    pub fn adapter_info(&self) -> &str {
        &self.info
    }

    /// Headless renderer (no window), 4x MSAA. Works with any backend, including
    /// software Vulkan.
    pub fn new() -> Result<Self, RenderError> {
        Self::with_samples(DEFAULT_SAMPLES)
    }

    /// `samples` must be 1 or 4 (the counts every adapter supports for these formats).
    pub fn with_samples(samples: u32) -> Result<Self, RenderError> {
        let samples = if samples >= 4 { 4 } else { 1 };
        pollster::block_on(Self::new_async(samples))
    }

    async fn new_async(samples: u32) -> Result<Self, RenderError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .map_err(|_| RenderError::NoAdapter)?;
        let ai = adapter.get_info();
        let depth_copy = adapter.get_downlevel_capabilities().flags.contains(wgpu::DownlevelFlags::DEPTH_TEXTURE_AND_BUFFER_COPIES);
        let info = format!("{} | {:?} | {:?} | driver {} {}", ai.name, ai.backend, ai.device_type, ai.driver, ai.driver_info);
        // The default limits cap a buffer at 256 MiB, which a mesh of a few million polygons passes: take what the
        // adapter really offers (`upload` splits anything bigger still).
        let limits = wgpu::Limits { max_buffer_size: adapter.limits().max_buffer_size, ..Default::default() };
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() })
            .await
            .map_err(|e| RenderError::Device(e.to_string()))?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals_layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals_bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh_layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });

        // No face culling: imported meshes have no guaranteed winding, and the shader
        // lights both sides. Depth testing hides back faces of closed meshes.
        let make = |label: &str, translucent: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend: translucent.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(!translucent),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
                multiview_mask: None,
                cache: None,
            })
        };
        let opaque = make("mesh_opaque", false);
        let translucent = make("mesh_translucent", true);
        let depth_only = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mesh_depth_only"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                })],
            },
            fragment: None,
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: 1, mask: !0, alpha_to_coverage_enabled: false },
            multiview_mask: None,
            cache: None,
        });

        // The wire: line list over plain points, drawn after the solid in the same pass, blended, never written to
        // depth. wgpu allows no depth bias on lines, so `vs_wire` pulls the line toward the camera itself (z-fighting).
        let make_wire = |label: &'static str, fs: &'static str, topology: wgpu::PrimitiveTopology| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_wire"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: 12,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                multiview_mask: None,
                cache: None,
            })
        };
        let wire = make_wire("mesh_wire", "fs_wire", wgpu::PrimitiveTopology::LineList);
        let picked_wire = make_wire("mesh_picked_wire", "fs_picked_wire", wgpu::PrimitiveTopology::LineList);
        // The tint of the picked faces: triangles over the wire's points, same depth rule as the wire (it is drawn first,
        // so the lines and points lie on top of it).
        let tint = make_wire("mesh_tint", "fs_tint", wgpu::PrimitiveTopology::TriangleList);

        // Points: one instance per mesh point (position + flag), a screen-space quad of 6 vertices each, round in the
        // fragment shader. Same depth rule as the wire.
        let make_points = |label: &str, vs: &str, compare: wgpu::CompareFunction| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 12,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: 4,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![1 => Uint32],
                    }),
                ],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_point"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(compare),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
            multiview_mask: None,
            cache: None,
        });
        let points = make_points("mesh_points", "vs_point", wgpu::CompareFunction::LessEqual);
        // X-ray face dots sit on the faces' middles and show through everything, like the CPU ones.
        let face_dots = make_points("mesh_face_dots", "vs_face_dot", wgpu::CompareFunction::Always);

        // Outline: one instance per segment (two world points), a screen-space quad of 6 vertices each.
        let outline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mesh_outline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_outline"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 24,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_outline"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
            multiview_mask: None,
            cache: None,
        });

        Ok(Self {
            device,
            queue,
            opaque,
            translucent,
            depth_only,
            wire,
            picked_wire,
            tint,
            points,
            face_dots,
            outline,
            globals,
            bind_group,
            samples,
            info,
            depth_copy,
            scratch: std::sync::Mutex::new(Vec::new()),
        })
    }

    /// Render with the simple orbit camera and default look. Returns tightly packed
    /// RGBA8 pixels (`width * height * 4`).
    pub fn render_to_rgba(&self, mesh: &Mesh, camera: &Camera, width: u32, height: u32) -> Vec<u8> {
        let vp = camera.view_proj(width as f32 / height as f32);
        let params = RenderParams::default();
        self.draw(
            &[&self.upload(mesh)],
            &[],
            &WireStyle::default(),
            vp,
            camera.eye(),
            camera.target - camera.eye(),
            true,
            &params,
            width,
            height,
        )
    }

    /// Render with the app's projection (`ScreenView`) and an explicit look.
    pub fn render_view(&self, mesh: &Mesh, view: &ScreenView, params: &RenderParams, width: u32, height: u32) -> Vec<u8> {
        let vp = view.view_proj(width as f32, height as f32);
        self.draw(
            &[&self.upload(mesh)],
            &[],
            &WireStyle::default(),
            vp,
            view.eye,
            view.forward,
            !view.ortho,
            params,
            width,
            height,
        )
    }

    /// Triangulate `mesh` and upload it once.
    pub fn upload(&self, mesh: &Mesh) -> GpuMesh {
        let (mv, mi) = self.part_limits();
        self.upload_limited(mesh, mv, mi)
    }

    /// Upload a mesh given as points and faces, without building a [`Mesh`] first, remembering enough for
    /// [`Renderer::update_points`] when only the points move.
    pub fn upload_faces<P: Point, I: Index>(&self, pos: &[P], faces: &[Vec<I>]) -> GpuMesh {
        let (mv, mi) = self.part_limits();
        let mut out = GpuMesh { parts: vec![], triangles: 0, bytes: 0, points: pos.len(), faces: faces.len(), last: pos.iter().map(|p| p.xyz()).collect() };
        build_parts(pos, faces.iter().map(|f| f.as_slice()), mv, mi, |v, i, s| self.push_part(&mut out, v, i, s.to_vec()));
        for part in &mut out.parts {
            part.spans = block_spans(faces, &part.sources);
        }
        out
    }

    /// Move the points of a mesh made by [`Renderer::upload_faces`]: positions and normals are rewritten in the
    /// buffers it already has, indices stay. `faces` MUST be the ones it was uploaded with (the caller knows when
    /// its topology changed). Returns false, doing nothing, if the counts do not match: upload it again then.
    pub fn update_points<P: Point, I: Index>(&self, mesh: &mut GpuMesh, pos: &[P], faces: &[Vec<I>]) -> bool {
        if mesh.points != pos.len() || mesh.faces != faces.len() || mesh.parts.iter().any(|p| p.sources.is_empty()) {
            return false;
        }
        let last = std::mem::take(&mut mesh.last);
        // Which points moved? A stroke touches a small part of a big mesh: then only the vertices that depend on
        // them are rebuilt and written. Many moved points (or no record of the last ones) rewrite everything.
        let moved = if last.len() == pos.len() { Some(moved_points(pos, &last)) } else { None };
        let count = moved.as_ref().map_or(usize::MAX, |m| m.count);
        let size = std::mem::size_of::<Vertex>();
        let partial = count != usize::MAX && count * 4 <= pos.len();
        if partial && count == 0 {
            mesh.last = last;
            return true;
        }
        for part in &mesh.parts {
            let mut scratch = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
            if partial {
                for r in dirty_ranges(faces, &part.sources, &part.spans, moved.as_ref().expect("partial update has moved points")) {
                    scratch.resize(r.len(), Vertex { pos: [0.0; 3], normal: [0.0; 3] });
                    refresh_vertices_into(&mut scratch, pos, faces, &part.sources[r.clone()]);
                    self.queue.write_buffer(&part.verts, (r.start * size) as u64, bytemuck::cast_slice(&scratch));
                }
            } else {
                scratch.resize(part.sources.len(), Vertex { pos: [0.0; 3], normal: [0.0; 3] });
                refresh_vertices_into(&mut scratch, pos, faces, &part.sources);
                self.queue.write_buffer(&part.verts, 0, bytemuck::cast_slice(&scratch));
            }
        }
        mesh.last = last;
        if partial {
            if let Some(m) = &moved {
                for i in (0..m.flags.len()).filter(|&i| m.flags[i]) {
                    mesh.last[i] = pos[i].xyz();
                }
            }
        } else {
            mesh.last.clear();
            mesh.last.extend(pos.iter().map(|p| p.xyz()));
        }
        true
    }

    fn part_limits(&self) -> (usize, usize) {
        let max = self.device.limits().max_buffer_size;
        let max_verts = (max / std::mem::size_of::<Vertex>() as u64).min(u32::MAX as u64 - 1) as usize;
        let max_indices = (max / 4).min(u32::MAX as u64 - 1) as usize;
        (max_verts, max_indices)
    }

    fn upload_limited(&self, mesh: &Mesh, max_verts: usize, max_indices: usize) -> GpuMesh {
        let mut out = GpuMesh { parts: vec![], triangles: 0, bytes: 0, points: mesh.point_count(), faces: mesh.face_count(), last: vec![] };
        build_parts(mesh.positions(), mesh.iter_faces(), max_verts, max_indices, |v, i, _| self.push_part(&mut out, v, i, vec![]));
        out
    }

    fn push_part(&self, mesh: &mut GpuMesh, verts: &[Vertex], idx: &[u32], sources: Vec<Source>) {
        let make = |label, data: &[u8], usage| {
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: data.len() as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buf, 0, data);
            buf
        };
        let vb = make("verts", bytemuck::cast_slice(verts), wgpu::BufferUsages::VERTEX);
        let ib = make("indices", bytemuck::cast_slice(idx), wgpu::BufferUsages::INDEX);
        mesh.bytes += vb.size() + ib.size();
        mesh.triangles += idx.len() / 3;
        mesh.parts.push(Part { verts: vb, indices: ib, count: idx.len() as u32, sources, spans: vec![] });
    }

    /// Like [`Renderer::render_view`] but for a mesh uploaded earlier.
    pub fn render_view_uploaded(&self, meshes: &[&GpuMesh], view: &ScreenView, params: &RenderParams, width: u32, height: u32) -> Vec<u8> {
        let vp = view.view_proj(width as f32, height as f32);
        self.draw(
            meshes,
            &[],
            &WireStyle::default(),
            vp,
            view.eye,
            view.forward,
            !view.ortho,
            params,
            width,
            height,
        )
    }

    /// Like [`Renderer::render_view_uploaded`] plus the edges of `wires` drawn as 1 px GPU lines of `wire_color`
    /// (straight RGBA, alpha 1 = solid). The lines are depth-tested against the solid faces (nudged toward the camera,
    /// so an edge lying ON a face shows and one behind another face does not); with a translucent mesh
    /// (`params.opacity < 1`, X-ray) nothing hides them. This is how Blender draws the wire: no CPU depth buffer.
    #[allow(clippy::too_many_arguments)]
    pub fn render_view_wire(
        &self,
        meshes: &[&GpuMesh],
        wires: &[&GpuWire],
        wire_color: [f32; 4],
        view: &ScreenView,
        params: &RenderParams,
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let style = WireStyle {
            edge: wire_color,
            ..Default::default()
        };
        self.render_view_overlay(meshes, wires, &style, view, params, width, height)
    }

    /// Like [`Renderer::render_view_wire`] with the full GPU overlay: edges, picked edges (`set_picked_edges`), points
    /// and picked points (`set_point_flags`), all depth-tested the same way and all drawn inside the same image.
    #[allow(clippy::too_many_arguments)]
    pub fn render_view_overlay(
        &self,
        meshes: &[&GpuMesh],
        wires: &[&GpuWire],
        style: &WireStyle,
        view: &ScreenView,
        params: &RenderParams,
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let vp = view.view_proj(width as f32, height as f32);
        self.draw(
            meshes,
            wires,
            style,
            vp,
            view.eye,
            view.forward,
            !view.ortho,
            params,
            width,
            height,
        )
    }

    /// Like [`Renderer::render_view_overlay`] plus the thick `outlines` (`WireStyle::outline` / `outline_px`), depth-tested
    /// against `meshes` (so another object in front hides them). `wires` may be empty (Object Mode).
    #[allow(clippy::too_many_arguments)]
    pub fn render_view_outline(
        &self,
        meshes: &[&GpuMesh],
        wires: &[&GpuWire],
        outlines: &[&GpuOutline],
        style: &WireStyle,
        view: &ScreenView,
        params: &RenderParams,
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let vp = view.view_proj(width as f32, height as f32);
        self.draw_with(meshes, wires, outlines, style, vp, view.eye, view.forward, !view.ortho, params, width, height)
    }

    /// Uploads segments (pairs of world points) to be drawn as a thick outline. `None` for an empty list or one that would
    /// not fit this device.
    pub fn upload_outline(&self, segs: &[([f32; 3], [f32; 3])]) -> Option<GpuOutline> {
        if segs.is_empty() || (segs.len() * 24) as u64 > self.device.limits().max_buffer_size {
            return None;
        }
        let flat: Vec<[f32; 3]> = segs.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("outline_segs"),
            size: (segs.len() * 24) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buf, 0, bytemuck::cast_slice(&flat));
        Some(GpuOutline { segs: buf, count: segs.len() as u32 })
    }

    /// Uploads the unique edges of a mesh as line indices over its own points. `None` when the buffers would not fit
    /// this device (the caller keeps its CPU overlay then).
    pub fn upload_wire<P: Point>(&self, pos: &[P], edges: &[(u32, u32)]) -> Option<GpuWire> {
        let limit = self.device.limits().max_buffer_size;
        let (pb, ib) = ((pos.len() * 12) as u64, (edges.len() * 8) as u64);
        if pos.is_empty() || edges.is_empty() || pb > limit || ib > limit {
            return None;
        }
        let pts: Vec<[f32; 3]> = pos.iter().map(|p| p.xyz()).collect();
        let idx: Vec<u32> = edges.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let make = |label, data: &[u8], usage| {
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: data.len() as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buf, 0, data);
            buf
        };
        let points = make(
            "wire_points",
            bytemuck::cast_slice(&pts),
            wgpu::BufferUsages::VERTEX,
        );
        let indices = make(
            "wire_indices",
            bytemuck::cast_slice(&idx),
            wgpu::BufferUsages::INDEX,
        );
        let flags = make(
            "wire_flags",
            &vec![0u8; pos.len() * 4],
            wgpu::BufferUsages::VERTEX,
        );
        Some(GpuWire {
            points,
            indices,
            count: idx.len() as u32,
            npoints: pos.len(),
            flags,
            picked: None,
            picked_count: 0,
            tint: None,
            tint_count: 0,
            fdots: None,
        })
    }

    /// Rewrites the points of a wire made by `upload_wire` (a sculpt stamp, a drag). `false` when the point count
    /// changed: the edges no longer match, upload a new one.
    pub fn update_wire_points<P: Point>(&self, wire: &GpuWire, pos: &[P]) -> bool {
        if pos.len() != wire.npoints {
            return false;
        }
        let pts: Vec<[f32; 3]> = pos.iter().map(|p| p.xyz()).collect();
        self.queue.write_buffer(&wire.points, 0, bytemuck::cast_slice(&pts));
        true
    }

    /// Sets what is drawn at each point of a wire: 0 = nothing, 1 = a point, 2 = a picked point. `false` when
    /// `flags` is not one entry per point.
    pub fn set_point_flags(&self, wire: &GpuWire, flags: &[u32]) -> bool {
        if flags.len() != wire.npoints {
            return false;
        }
        self.queue
            .write_buffer(&wire.flags, 0, bytemuck::cast_slice(flags));
        true
    }

    /// Replaces the picked edges (index pairs into the wire's points) drawn in `WireStyle::picked_edge`.
    /// An empty slice, or a list that would not fit this device, clears them.
    pub fn set_picked_edges(&self, wire: &mut GpuWire, edges: &[(u32, u32)]) {
        wire.picked = None;
        wire.picked_count = 0;
        let n = wire.npoints as u32;
        let idx: Vec<u32> = edges
            .iter()
            .filter(|(a, b)| *a < n && *b < n)
            .flat_map(|(a, b)| [*a, *b])
            .collect();
        if idx.is_empty() || (idx.len() * 4) as u64 > self.device.limits().max_buffer_size {
            return;
        }
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wire_picked"),
            size: (idx.len() * 4) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buf, 0, bytemuck::cast_slice(&idx));
        wire.picked = Some(buf);
        wire.picked_count = idx.len() as u32;
    }

    /// Replaces the triangles (index triples into the wire's points) filled with `WireStyle::tint`: the picked faces,
    /// fanned like the solid. An empty slice, or a list that would not fit this device, clears them.
    pub fn set_tint_triangles(&self, wire: &mut GpuWire, tris: &[u32]) {
        wire.tint = None;
        wire.tint_count = 0;
        let n = wire.npoints as u32;
        if tris.len() < 3 || tris.len() % 3 != 0 || tris.iter().any(|i| *i >= n) || (tris.len() * 4) as u64 > self.device.limits().max_buffer_size {
            return;
        }
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wire_tint"),
            size: (tris.len() * 4) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buf, 0, bytemuck::cast_slice(tris));
        wire.tint = Some(buf);
        wire.tint_count = tris.len() as u32;
    }

    /// Replaces the X-ray face dots: one 3D position and one flag per dot (0 = not drawn, 1 = dot, 2 = picked dot, the
    /// `point` / `picked_point` colours at `WireStyle::face_dot_px`). They are drawn with no depth test. An empty list,
    /// a length mismatch or a list that would not fit this device clears them.
    pub fn set_face_dots<P: Point>(&self, wire: &mut GpuWire, pos: &[P], flags: &[u32]) {
        wire.fdots = None;
        if pos.is_empty() || pos.len() != flags.len() || (pos.len() * 12) as u64 > self.device.limits().max_buffer_size {
            return;
        }
        let pts: Vec<[f32; 3]> = pos.iter().map(|p| p.xyz()).collect();
        let make = |label, data: &[u8]| {
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: data.len() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buf, 0, data);
            buf
        };
        wire.fdots = Some(FaceDots { pos: make("face_dot_pos", bytemuck::cast_slice(&pts)), flags: make("face_dot_flags", bytemuck::cast_slice(flags)), count: pos.len() as u32 });
    }

    /// The depth of `meshes` alone, no colour, no multisampling: `width * height` values row-major (row 0 on top), each
    /// the hardware depth 0..1 at the pixel's centre, `1.0` where nothing is drawn. Turn a value into the overlay's
    /// nearness with [`ScreenView::nearness_from_depth`]. Faces are not culled and nothing is shaded, so this costs a
    /// vertex pass plus the rasteriser; the same `view` the picture was drawn with gives the depth of that picture.
    pub fn render_depth(&self, meshes: &[&GpuMesh], view: &ScreenView, width: u32, height: u32) -> Vec<f32> {
        let (width, height) = (width.max(1), height.max(1));
        let g = Globals {
            view_proj: view.view_proj(width as f32, height as f32).to_cols_array_2d(),
            eye: [view.eye.x, view.eye.y, view.eye.z, if view.ortho { 0.0 } else { 1.0 }],
            fwd: [view.forward.x, view.forward.y, view.forward.z, 0.0],
            key_dir: [0.0; 4],
            up: [0.0; 4],
            sky: [0.0; 4],
            ground: [0.0; 4],
            base: [0.0; 4],
            wire: [0.0; 4],
            picked_wire: [0.0; 4],
            tint: [0.0; 4],
            point: [0.0; 4],
            picked_point: [0.0; 4],
            screen: [width as f32, height as f32, 0.0, 0.0],
            outline: [0.0; 4],
            extra: [0.0; 4],
        };
        self.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let depth = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth_only"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let dview = depth.create_view(&Default::default());
        let padded = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("depth_readback"),
            size: (padded * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &dview,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.depth_only);
            pass.set_bind_group(0, &self.bind_group, &[]);
            for part in meshes.iter().flat_map(|m| m.parts.iter()) {
                pass.set_vertex_buffer(0, part.verts.slice(..));
                pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..part.count, 0, 0..1);
            }
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &depth, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::DepthOnly },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(height) },
            },
            size,
        );
        self.queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map failed"));
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range().expect("map range");
        let mut out = Vec::with_capacity((width * height) as usize);
        for row in 0..height {
            let s = (row * padded) as usize;
            out.extend(data[s..s + (width * 4) as usize].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
        }
        drop(data);
        readback.unmap();
        out
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn draw(&self, meshes: &[&GpuMesh], wires: &[&GpuWire], style: &WireStyle, vp: Mat4, eye: Vec3, fwd: Vec3, perspective: bool, p: &RenderParams, width: u32, height: u32) -> Vec<u8> {
        self.draw_with(meshes, wires, &[], style, vp, eye, fwd, perspective, p, width, height)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_with(
        &self,
        meshes: &[&GpuMesh],
        wires: &[&GpuWire],
        outlines: &[&GpuOutline],
        style: &WireStyle,
        view_proj: Mat4,
        eye: Vec3,
        fwd: Vec3,
        perspective: bool,
        p: &RenderParams,
        width: u32,
        height: u32,
    ) -> Vec<u8> {
        let (width, height) = (width.max(1), height.max(1));
        let v4 = |v: Vec3, w: f32| [v.x, v.y, v.z, w];
        let c4 = |c: [f32; 3]| [c[0], c[1], c[2], 0.0];
        let g = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            eye: v4(eye, if perspective { 1.0 } else { 0.0 }),
            fwd: v4(fwd.normalize_or_zero(), 0.0),
            key_dir: v4(p.key_dir, 0.0),
            up: v4(p.world_up, p.key_strength),
            sky: c4(p.sky),
            ground: c4(p.ground),
            base: [
                p.base_color[0],
                p.base_color[1],
                p.base_color[2],
                p.opacity.clamp(0.0, 1.0),
            ],
            wire: premul(style.edge),
            picked_wire: premul(style.picked_edge),
            tint: premul(style.tint),
            point: premul(style.point),
            picked_point: premul(style.picked_point),
            screen: [width as f32, height as f32, style.point_px.max(0.0), style.face_dot_px.max(0.0)],
            outline: premul(style.outline),
            extra: [style.outline_px.max(0.0), 0.0, 0.0, 0.0],
        };
        self.queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));

        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let tex = |label: &'static str, samples: u32, format, usage| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let msaa = self.samples > 1;
        // `resolved` is what we read back; with MSAA it is the resolve target of `ms_color`.
        let resolved = tex(
            "color",
            1,
            COLOR_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let ms_color = msaa.then(|| tex("color_ms", self.samples, COLOR_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT));
        let depth = tex("depth", self.samples, DEPTH_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let resolved_view = resolved.create_view(&Default::default());
        let ms_view = ms_color.as_ref().map(|t| t.create_view(&Default::default()));
        let dview = depth.create_view(&Default::default());

        let padded = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        // Premultiplied clear colour.
        let bg = p.background;
        let clear = wgpu::Color {
            r: (bg[0] * bg[3]) as f64,
            g: (bg[1] * bg[3]) as f64,
            b: (bg[2] * bg[3]) as f64,
            a: bg[3] as f64,
        };

        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let (view, resolve_target) = match &ms_view {
                Some(ms) => (ms, Some(&resolved_view)),
                None => (&resolved_view, None),
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        // With MSAA only the resolved image is needed.
                        store: if msaa { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store },
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &dview,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(if p.opacity < 1.0 { &self.translucent } else { &self.opaque });
            pass.set_bind_group(0, &self.bind_group, &[]);
            for part in meshes.iter().flat_map(|m| m.parts.iter()) {
                pass.set_vertex_buffer(0, part.verts.slice(..));
                pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..part.count, 0, 0..1);
            }
            if !wires.is_empty() {
                if style.tint[3] > 0.0 {
                    pass.set_pipeline(&self.tint);
                    for w in wires {
                        if let (Some(ib), true) = (&w.tint, w.tint_count > 0) {
                            pass.set_vertex_buffer(0, w.points.slice(..));
                            pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                            pass.draw_indexed(0..w.tint_count, 0, 0..1);
                        }
                    }
                }
                if style.edge[3] > 0.0 {
                    pass.set_pipeline(&self.wire);
                    for w in wires {
                        pass.set_vertex_buffer(0, w.points.slice(..));
                        pass.set_index_buffer(w.indices.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..w.count, 0, 0..1);
                    }
                }
                if style.picked_edge[3] > 0.0 {
                    pass.set_pipeline(&self.picked_wire);
                    for w in wires {
                        if let (Some(ib), true) = (&w.picked, w.picked_count > 0) {
                            pass.set_vertex_buffer(0, w.points.slice(..));
                            pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                            pass.draw_indexed(0..w.picked_count, 0, 0..1);
                        }
                    }
                }
                if style.point_px > 0.0 && (style.point[3] > 0.0 || style.picked_point[3] > 0.0) {
                    pass.set_pipeline(&self.points);
                    for w in wires {
                        pass.set_vertex_buffer(0, w.points.slice(..));
                        pass.set_vertex_buffer(1, w.flags.slice(..));
                        pass.draw(0..6, 0..w.npoints as u32);
                    }
                }
                if style.face_dot_px > 0.0 && (style.point[3] > 0.0 || style.picked_point[3] > 0.0) {
                    pass.set_pipeline(&self.face_dots);
                    for w in wires {
                        if let Some(fd) = &w.fdots {
                            pass.set_vertex_buffer(0, fd.pos.slice(..));
                            pass.set_vertex_buffer(1, fd.flags.slice(..));
                            pass.draw(0..6, 0..fd.count);
                        }
                    }
                }
            }
            if style.outline[3] > 0.0 && style.outline_px > 0.0 {
                pass.set_pipeline(&self.outline);
                pass.set_bind_group(0, &self.bind_group, &[]);
                for o in outlines {
                    if o.count > 0 {
                        pass.set_vertex_buffer(0, o.segs.slice(..));
                        pass.draw(0..6, 0..o.count);
                    }
                }
            }
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &resolved,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            size,
        );
        self.queue.submit([enc.finish()]);

        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.expect("map failed"));
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range().expect("map range");
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height {
            let s = (row * padded) as usize;
            out.extend_from_slice(&data[s..s + (width * 4) as usize]);
        }
        drop(data);
        readback.unmap();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BG: [u8; 3] = [26, 26, 31];

    fn px(img: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2]]
    }

    #[test]
    fn renders_cube_over_background() {
        let r = match Renderer::new() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
        };
        let (w, h) = (128, 128);
        let img = r.render_to_rgba(&Mesh::cube(1.0), &Camera::default(), w, h);
        assert_eq!(img.len(), (w * h * 4) as usize);
        let center = px(&img, w, w / 2, h / 2);
        let corner = px(&img, w, 1, 1);
        let close = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2);
        assert!(close(corner, BG), "corner should be background, got {corner:?}");
        assert!(!close(center, BG), "cube should cover the center, got {center:?}");
    }

    #[test]
    fn render_depth_gives_the_distance_of_what_is_drawn() {
        let r = match Renderer::new() {
            Ok(r) => r,
            Err(_) => return,
        };
        // A device that cannot copy a depth texture into a buffer (some software devices) has nothing to check.
        if !r.can_render_depth() {
            return;
        }
        let m = Mesh::cube(1.0);
        let h = 1.0_f32; // `Mesh::cube(1.0)` reaches 1 on every axis
        let gm = r.upload(&m);
        let (w, hh) = (64u32, 64u32);
        for ortho in [false, true] {
            let view = ScreenView {
                eye: Vec3::new(0.0, 0.0, -5.0),
                right: Vec3::X,
                up: Vec3::Y,
                forward: Vec3::Z,
                focal_px: 60.0,
                center_px: [32.0, 32.0],
                ortho,
                dist: 5.0,
                near: 0.05,
                far: 1000.0,
            };
            let d = r.render_depth(&[&gm], &view, w, hh);
            assert_eq!(d.len(), (w * hh) as usize);
            let at = |x: u32, y: u32| view.nearness_from_depth(d[(y * w + x) as usize]);
            // The corner sees nothing, the middle sees the front face, `5 - h` away.
            assert_eq!(at(0, 0), f32::NEG_INFINITY);
            let z = 5.0 - h;
            let want = if ortho { -z } else { 1.0 / z };
            let got = at(32, 32);
            assert!((got - want).abs() < want.abs() * 1e-3, "ortho {ortho}: nearness {got}, wanted {want}");
        }
        // Nothing uploaded: all background.
        let d = r.render_depth(&[], &ScreenView { eye: Vec3::ZERO, right: Vec3::X, up: Vec3::Y, forward: Vec3::Z, focal_px: 10.0, center_px: [4.0, 4.0], ortho: false, dist: 1.0, near: 0.05, far: 1000.0 }, 8, 8);
        assert!(d.iter().all(|v| *v == 1.0));
    }

    /// The overlay's picking reads a depth buffer; the GPU's (`render_depth` + `DepthBuffer::from_nearness`) must tell
    /// the same points hidden or visible as the CPU triangle fill, on a scene where one cube partly hides another.
    #[test]
    fn the_gpu_depth_buffer_agrees_with_the_cpu_fill() {
        use forge_geometry::raster::{fill_projected, DepthBuffer};
        let r = match Renderer::new() {
            Ok(r) => r,
            Err(_) => return,
        };
        // A device that cannot copy a depth texture into a buffer (some software devices) has nothing to check.
        if !r.can_render_depth() {
            return;
        }
        let cube = Mesh::cube(1.0);
        let (mut pos, mut polys) = (vec![], vec![]);
        for off in [Vec3::new(-0.6, 0.0, 0.0), Vec3::new(1.4, 0.3, 2.5)] {
            let base = pos.len() as u32;
            pos.extend(cube.positions().iter().map(|p| *p + off));
            polys.extend(cube.iter_faces().map(|f| f.iter().map(|&i| i + base).collect::<Vec<u32>>()));
        }
        let refs: Vec<&[u32]> = polys.iter().map(|p| p.as_slice()).collect();
        let two = Mesh::from_polygons(pos.clone(), &refs).unwrap();
        let gm = r.upload(&two);
        // An off-axis perspective view of 128 x 128 units, one buffer cell per 2 units (64 x 64 pixels on the GPU).
        let (cell, units) = (2.0_f32, 128.0_f32);
        let fwd = Vec3::new(0.25, 0.9, 0.35).normalize();
        let right = fwd.cross(Vec3::Z).normalize();
        let up = right.cross(fwd);
        let eye = Vec3::new(0.0, -9.0, -3.0) - Vec3::new(0.0, -1.0, 0.0);
        let mk = |k: f32| ScreenView { eye, right, up, forward: fwd, focal_px: 150.0 / k, center_px: [64.0 / k, 64.0 / k], ortho: false, dist: 9.0, near: 0.05, far: 1000.0 };
        let (unit_view, gpu_view) = (mk(1.0), mk(cell));
        let n = (units / cell) as u32;
        let near: Vec<f32> = r.render_depth(&[&gm], &gpu_view, n, n).iter().map(|&d| gpu_view.nearness_from_depth(d)).collect();
        let gpu = DepthBuffer::from_nearness(0.0, 0.0, cell, n as usize, n as usize, near).unwrap();
        // The CPU buffer, filled the way the app does.
        let sv: Vec<[f32; 3]> = pos
            .iter()
            .map(|p| {
                let d = *p - unit_view.eye;
                let q = Vec3::new(d.dot(right), d.dot(up), d.dot(fwd));
                [unit_view.center_px[0] + q.x / q.z * unit_view.focal_px, unit_view.center_px[1] - q.y / q.z * unit_view.focal_px, 1.0 / q.z]
            })
            .collect();
        let faces: Vec<Vec<usize>> = polys.iter().map(|f| f.iter().map(|&i| i as usize).collect()).collect();
        let mut cpu = DepthBuffer::new(0.0, 0.0, units, units, cell);
        assert!(fill_projected(&mut cpu, &sv, &faces).is_empty());
        // Points all through the volume; hidden-or-visible must match nearly everywhere (the two rasterisers may differ
        // on a cell the triangle edge only just touches).
        let (mut total, mut differ, mut hidden) = (0, 0, 0);
        let mut seed = 12345u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        for _ in 0..4000 {
            let p = Vec3::new(rnd() * 5.0 - 2.0, rnd() * 3.0 - 1.5, rnd() * 5.0 - 1.5);
            let d = p - unit_view.eye;
            let q = Vec3::new(d.dot(right), d.dot(up), d.dot(fwd));
            if q.z < 0.2 {
                continue;
            }
            let (x, y, nn) = (unit_view.center_px[0] + q.x / q.z * unit_view.focal_px, unit_view.center_px[1] - q.y / q.z * unit_view.focal_px, 1.0 / q.z);
            if !(0.0..units).contains(&x) || !(0.0..units).contains(&y) {
                continue;
            }
            let bias = nn.abs() * 0.004 + 1e-6;
            total += 1;
            hidden += !cpu.visible(x, y, nn, bias) as u32;
            differ += (cpu.visible(x, y, nn, bias) != gpu.visible(x, y, nn, bias)) as u32;
        }
        assert!(total > 1500, "the sample should cover the screen: {total}");
        assert!(hidden > 150 && hidden < total - 150, "the scene must hide some points and show some: {hidden} of {total} hidden");
        eprintln!("gpu depth vs cpu fill: {differ} of {total} differ, {hidden} hidden");
        assert!(differ * 100 <= total, "{differ} of {total} points are hidden on one buffer and visible on the other");
        // The cubes' own corners: the front cube's are seen by both buffers, never hidden by themselves.
        let seen = |b: &DepthBuffer, p: Vec3| {
            let d = p - unit_view.eye;
            let q = Vec3::new(d.dot(right), d.dot(up), d.dot(fwd));
            let nn = 1.0 / q.z;
            b.visible(unit_view.center_px[0] + q.x / q.z * unit_view.focal_px, unit_view.center_px[1] - q.y / q.z * unit_view.focal_px, nn, nn.abs() * 0.004 + 1e-6)
        };
        let both = pos.iter().filter(|&&p| seen(&cpu, p) == seen(&gpu, p)).count();
        assert!(both >= pos.len() - 1, "corners: {both} of {} agree", pos.len());
    }

    #[test]
    fn empty_mesh_is_just_background() {
        let r = match Renderer::new() {
            Ok(r) => r,
            Err(_) => return,
        };
        let m = Mesh::from_polygons(vec![], &[]).unwrap();
        let img = r.render_to_rgba(&m, &Camera::default(), 32, 32);
        assert!(img.chunks(4).all(|p| (p[0] as i32 - 26).abs() <= 2));
    }

    // ---- ScreenView / RenderParams tests -------------------------------------------

    /// Same construction as the app's `basis(yaw, pit)` + `Blender::proj` (Z-up world).
    fn app_view(yaw: f32, pit: f32, dist: f32, target: Vec3, focal: f32, c: [f32; 2], ortho: bool) -> ScreenView {
        let (a, b) = (yaw.cos(), yaw.sin());
        let (c2, d) = (pit.cos(), pit.sin());
        let ph = Vec3::new(b * c2, -a * c2, d);
        ScreenView {
            eye: target + ph * dist,
            right: Vec3::new(a, b, 0.0),
            up: Vec3::new(-b * d, a * d, c2),
            forward: Vec3::new(-b * c2, a * c2, -d),
            focal_px: focal,
            center_px: c,
            ortho,
            dist,
            near: 0.05,
            far: 1000.0,
        }
    }

    fn transparent() -> RenderParams {
        RenderParams { background: [0.0, 0.0, 0.0, 0.0], world_up: Vec3::Z, ..Default::default() }
    }

    fn offset_cube(h: f32, at: Vec3) -> Mesh {
        let mut m = Mesh::cube(h);
        for p in m.positions_mut() {
            *p += at;
        }
        m
    }

    /// Bounding box (min_x, min_y, max_x, max_y) of pixels whose alpha is above `thr`.
    fn alpha_bbox(img: &[u8], w: u32, h: u32, thr: u8) -> Option<(u32, u32, u32, u32)> {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        let mut any = false;
        for y in 0..h {
            for x in 0..w {
                if img[((y * w + x) * 4 + 3) as usize] > thr {
                    any = true;
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        any.then_some((x0, y0, x1, y1))
    }

    /// The old upload: six unshared vertices per quad. Kept as the reference for the indexed one.
    fn soup(r: &Renderer, mesh: &Mesh) -> GpuMesh {
        let pos = mesh.positions();
        let mut v = Vec::new();
        for (fi, face) in mesh.iter_faces().enumerate() {
            let n = mesh.face_normal(fi).to_array();
            for k in 1..face.len() - 1 {
                for &i in &[face[0], face[k], face[k + 1]] {
                    v.push(Vertex { pos: pos[i as usize].to_array(), normal: n });
                }
            }
        }
        let idx: Vec<u32> = (0..v.len() as u32).collect();
        let mut out = GpuMesh { parts: vec![], triangles: 0, bytes: 0, points: pos.len(), faces: mesh.face_count(), last: vec![] };
        r.push_part(&mut out, &v, &idx, vec![]);
        out
    }

    /// A bumpy grid (non-planar quads, so the diagonal matters) with a few triangles and pentagons.
    fn bumpy(n: u32) -> Mesh {
        let mut pos = vec![];
        for j in 0..=n {
            for i in 0..=n {
                let (x, y) = (i as f32 / n as f32 * 2.0 - 1.0, j as f32 / n as f32 * 2.0 - 1.0);
                pos.push(Vec3::new(x, y, 0.25 * (x * 13.0).sin() * (y * 11.0).cos()));
            }
        }
        let at = |i: u32, j: u32| j * (n + 1) + i;
        let mut faces: Vec<Vec<u32>> = vec![];
        for j in 0..n {
            for i in 0..n {
                let q = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
                match (i + 3 * j) % 7 {
                    0 => faces.extend([vec![q[0], q[1], q[2]], vec![q[0], q[2], q[3]]]),
                    _ => faces.push(q.to_vec()),
                }
            }
        }
        // Pentagons stacked on shared points, so some faces find their candidates taken.
        faces.push(vec![at(0, 0), at(2, 0), at(3, 2), at(1, 3), at(0, 2)]);
        faces.push(vec![at(0, 0), at(3, 0), at(3, 3), at(1, 3), at(0, 1)]);
        let refs: Vec<&[u32]> = faces.iter().map(|f| f.as_slice()).collect();
        Mesh::from_polygons(pos, &refs).unwrap()
    }

    #[test]
    fn indexed_upload_draws_the_same_pixels_as_the_soup() {
        let Some(r) = renderer() else { return };
        let (w, h) = (320u32, 240u32);
        for mesh in [bumpy(24), Mesh::cube(1.0)] {
            for (yaw, pit, ortho) in [(0.5f32, 0.7f32, false), (2.4, 0.3, false), (1.0, 1.2, true)] {
                let view = app_view(yaw, pit, 5.0, Vec3::ZERO, 400.0, [160.0, 120.0], ortho);
                for opacity in [1.0, 0.28] {
                    let p = RenderParams { opacity, ..transparent() };
                    let reference = r.render_view_uploaded(&[&soup(&r, &mesh)], &view, &p, w, h);
                    // Whole, and cut into many tiny parts (what happens past the device's buffer size).
                    for (mv, mi) in [(usize::MAX, usize::MAX), (40, 60)] {
                        let g = r.upload_limited(&mesh, mv, mi);
                        let got = r.render_view_uploaded(&[&g], &view, &p, w, h);
                        let off = got.iter().zip(&reference).filter(|(a, b)| a.abs_diff(**b) > 1).count();
                        // Writing a triangle rotated may move a sample lying exactly on a shared edge to the neighbour
                        // (a cube in ortho: 2 pixels): allow a handful of edge pixels, nothing more.
                        assert!(off <= 12, "{off} channels differ: yaw {yaw} ortho {ortho} opacity {opacity} limits {mv}");
                    }
                }
            }
        }
    }

    #[test]
    fn indexed_upload_shares_vertices() {
        let (mut verts, mut tris) = (0, 0);
        let m = bumpy(64);
        build_parts(m.positions(), m.iter_faces(), usize::MAX, usize::MAX, |v, i, _| {
            verts += v.len();
            tris += i.len() / 3;
        });
        assert_eq!(tris, m.iter_faces().map(|f| f.len() - 2).sum::<usize>());
        assert!(verts < m.point_count() * 5 / 4, "{verts} vertices for {} points", m.point_count());
    }

    #[test]
    fn moved_points_match_a_fresh_upload() {
        let Some(r) = renderer() else { return };
        let (w, h) = (320u32, 240u32);
        let mesh = bumpy(24);
        let faces: Vec<Vec<usize>> = mesh.iter_faces().map(|f| f.iter().map(|&i| i as usize).collect()).collect();
        let mut pos: Vec<[f32; 3]> = mesh.positions().iter().map(|p| p.to_array()).collect();
        let mut kept = r.upload_faces(&pos, &faces);
        for (i, p) in pos.iter_mut().enumerate() {
            p[2] += 0.2 * (i as f32 * 0.37).sin();
            p[0] *= 0.9;
        }
        assert!(r.update_points(&mut kept, &pos, &faces));
        let fresh = r.upload_faces(&pos, &faces);
        let view = app_view(0.5, 0.7, 5.0, Vec3::ZERO, 400.0, [160.0, 120.0], false);
        let a = r.render_view_uploaded(&[&kept], &view, &transparent(), w, h);
        let b = r.render_view_uploaded(&[&fresh], &view, &transparent(), w, h);
        assert!(a == b, "updated mesh differs from a fresh one");
        assert!(a.chunks(4).any(|p| p[3] > 0), "something was drawn");
        // A different mesh is refused.
        assert!(!r.update_points(&mut kept, &pos[1..], &faces));
        assert!(!r.update_points(&mut kept, &pos, &faces[1..]));
    }

    #[test]
    fn threaded_refresh_matches_the_builder() {
        let m = bumpy(300); // enough vertices for several threads
        let faces: Vec<Vec<u32>> = m.iter_faces().map(|f| f.to_vec()).collect();
        build_parts(m.positions(), m.iter_faces(), usize::MAX, usize::MAX, |v, _, s| {
            let again = refresh_vertices(m.positions(), &faces, s);
            // Vertices that carry no face's normal keep a zero one in both.
            assert!(bytemuck::cast_slice::<Vertex, u8>(v) == bytemuck::cast_slice::<Vertex, u8>(&again));
        });
    }

    #[test]
    fn partial_refresh_matches_a_full_one() {
        let m = bumpy(120);
        let faces: Vec<Vec<u32>> = m.iter_faces().map(|f| f.to_vec()).collect();
        let before: Vec<[f32; 3]> = m.positions().iter().map(|p| p.to_array()).collect();
        let mut after = before.clone();
        for p in after.iter_mut().skip(5000).take(300) {
            p[2] += 0.1; // a small patch moves
        }
        build_parts(&before, faces.iter().map(|f| f.as_slice()), usize::MAX, usize::MAX, |v, _, s| {
            let moved = moved_points(&after, &before);
            assert_eq!(moved.count, 300);
            let spans = block_spans(&faces, s);
            let mut verts = v.to_vec();
            let ranges = dirty_ranges(&faces, s, &spans, &moved);
            assert!(!ranges.is_empty());
            assert!(ranges.iter().map(|r| r.len()).sum::<usize>() < s.len() / 2, "only part of the mesh is rewritten");
            for r in ranges {
                refresh_vertices_into(&mut verts[r.clone()], &after, &faces, &s[r]);
            }
            let full = refresh_vertices(&after, &faces, s);
            assert!(bytemuck::cast_slice::<Vertex, u8>(&verts) == bytemuck::cast_slice::<Vertex, u8>(&full));
        });
    }

    fn renderer() -> Option<Renderer> {
        match Renderer::new() {
            Ok(r) => Some(r),
            Err(e) => {
                eprintln!("skipping GPU test: {e}");
                None
            }
        }
    }

    /// The GPU image must cover the same pixel box that the CPU formulas predict.
    fn check_parity(ortho: bool, yaw: f32, pit: f32) {
        let Some(r) = renderer() else { return };
        let (w, h) = (320u32, 240u32);
        // Deliberately off-centre principal point, like a viewport that is not the whole window.
        let c = [w as f32 * 0.42, h as f32 * 0.58];
        let dist = 9.0;
        let focal = if ortho { 700.0 } else { 520.0 };
        let view = app_view(yaw, pit, dist, Vec3::new(0.3, -0.2, 0.1), focal, c, ortho);
        let mesh = offset_cube(1.0, Vec3::new(0.4, 0.2, 0.3));

        // CPU prediction from the mesh's own corners.
        let (mut px0, mut py0, mut px1, mut py1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in mesh.positions() {
            let s = view.project(*p).expect("cube is in front of the camera");
            px0 = px0.min(s[0]);
            py0 = py0.min(s[1]);
            px1 = px1.max(s[0]);
            py1 = py1.max(s[1]);
        }

        let img = r.render_view(&mesh, &view, &transparent(), w, h);
        let (x0, y0, x1, y1) = alpha_bbox(&img, w, h, 127).expect("cube should be visible");
        // Pixel (x, y) covers [x, x+1); allow 1.5 px for rasterisation + MSAA edge pixels.
        let tol = 1.5;
        let got = [x0 as f32, y0 as f32, (x1 + 1) as f32, (y1 + 1) as f32];
        let want = [px0.max(0.0), py0.max(0.0), px1.min(w as f32), py1.min(h as f32)];
        for i in 0..4 {
            assert!(
                (got[i] - want[i]).abs() <= tol,
                "ortho={ortho} yaw={yaw} pit={pit}: GPU box {got:?} vs CPU box {want:?}"
            );
        }
    }

    #[test]
    fn gpu_projection_matches_cpu_perspective() {
        check_parity(false, 66f32.to_radians(), 27f32.to_radians());
        check_parity(false, -2.1, 0.9);
        check_parity(false, 3.0, -0.5);
    }

    #[test]
    fn gpu_projection_matches_cpu_orthographic() {
        check_parity(true, 66f32.to_radians(), 27f32.to_radians());
        check_parity(true, 0.0, 0.0);
        check_parity(true, 1.2, 1.1);
    }

    #[test]
    fn transparent_background_and_opaque_solid() {
        let Some(r) = renderer() else { return };
        let (w, h) = (96u32, 96u32);
        let view = app_view(1.1, 0.5, 8.0, Vec3::ZERO, 300.0, [48.0, 48.0], false);
        let img = r.render_view(&Mesh::cube(1.0), &view, &transparent(), w, h);
        assert_eq!(img[3], 0, "corner pixel must stay fully transparent");
        let mid = ((48 * w + 48) * 4) as usize;
        assert_eq!(img[mid + 3], 255, "centre of the cube must be fully opaque");
        assert!(img[mid] > 20, "lit surface should not be black, got {}", img[mid]);
    }

    #[test]
    fn face_winding_does_not_change_the_image() {
        let view = app_view(0.8, 0.6, 8.0, Vec3::ZERO, 300.0, [48.0, 48.0], false);
        let a = Mesh::cube(1.0);
        // Same cube with every face's corner order reversed (inside-out winding).
        let flipped_faces: Vec<Vec<u32>> =
            a.iter_faces().map(|f| f.iter().rev().copied().collect()).collect();
        let refs: Vec<&[u32]> = flipped_faces.iter().map(|f| f.as_slice()).collect();
        let b = Mesh::from_polygons(a.positions().to_vec(), &refs).unwrap();
        for samples in [1u32, 4] {
            let Ok(r) = Renderer::with_samples(samples) else { return };
            let ia = r.render_view(&a, &view, &transparent(), 96, 96);
            let ib = r.render_view(&b, &view, &transparent(), 96, 96);
            let differing = ia.iter().zip(&ib).filter(|(x, y)| x.abs_diff(**y) > 2).count();
            // Without MSAA the images must match exactly. With MSAA a sample lying exactly on
            // a shared cube edge is a depth tie whose winner depends on triangle orientation,
            // so a few edge pixels may differ; the interior never may.
            let allowed = if samples == 1 { 0 } else { 12 };
            assert!(differing <= allowed, "samples={samples}: {differing} channel values differ");
        }
    }

    #[test]
    fn msaa_produces_partial_coverage_on_edges() {
        let view = app_view(0.7, 0.45, 8.0, Vec3::ZERO, 300.0, [48.0, 48.0], false);
        let count_partial = |r: &Renderer| {
            let img = r.render_view(&Mesh::cube(1.0), &view, &transparent(), 96, 96);
            img.chunks(4).filter(|p| p[3] > 0 && p[3] < 255).count()
        };
        let Some(ms) = renderer() else { return };
        let Ok(plain) = Renderer::with_samples(1) else { return };
        let (n_ms, n_plain) = (count_partial(&ms), count_partial(&plain));
        assert!(n_ms > 10, "MSAA should blend edge pixels, got {n_ms}");
        assert_eq!(n_plain, 0, "without MSAA edges are hard, got {n_plain} partial pixels");
    }

    #[test]
    fn translucent_mesh_shows_back_faces_and_stays_see_through() {
        let Some(r) = renderer() else { return };
        let (w, h) = (96u32, 96u32);
        let view = app_view(0.8, 0.6, 8.0, Vec3::ZERO, 300.0, [48.0, 48.0], false);
        let mid = ((48 * w + 48) * 4 + 3) as usize;
        let solid = r.render_view(&Mesh::cube(1.0), &view, &transparent(), w, h);
        let ghost_params = RenderParams { opacity: 0.28, ..transparent() };
        let ghost = r.render_view(&Mesh::cube(1.0), &view, &ghost_params, w, h);
        assert_eq!(solid[mid], 255);
        // Front + back face both blend: 1 - (1-.28)^2 ~= 0.48 -> alpha about 123.
        assert!((100..=150).contains(&ghost[mid]), "ghost centre alpha {}", ghost[mid]);
    }

    #[test]
    fn uploaded_mesh_renders_identically_and_is_reusable() {
        let Some(r) = renderer() else { return };
        let view = app_view(0.8, 0.6, 8.0, Vec3::ZERO, 300.0, [48.0, 48.0], false);
        let m = Mesh::cube(1.0);
        let direct = r.render_view(&m, &view, &transparent(), 96, 96);
        let up = r.upload(&m);
        assert_eq!(up.triangle_count(), 12);
        let a = r.render_view_uploaded(&[&up], &view, &transparent(), 96, 96);
        let b = r.render_view_uploaded(&[&up], &view, &transparent(), 96, 96);
        assert_eq!(direct, a);
        assert_eq!(a, b);
    }

    /// OBJ text -> parse -> place_on_ground -> upload -> render, end to end, on a dense sphere.
    #[test]
    fn imported_obj_lands_where_the_cpu_projection_says() {
        let Some(r) = renderer() else { return };
        let (rings, segs) = (100usize, 100usize);
        let mut obj = String::new();
        for i in 0..=rings {
            let th = std::f32::consts::PI * i as f32 / rings as f32;
            for j in 0..segs {
                let ph = std::f32::consts::TAU * j as f32 / segs as f32;
                // Y-up sphere, radius 3, centred well away from the origin.
                obj.push_str(&format!("v {} {} {}\n", 5.0 + 3.0 * th.sin() * ph.cos(), 7.0 + 3.0 * th.cos(), -2.0 + 3.0 * th.sin() * ph.sin()));
            }
        }
        for i in 0..rings {
            for j in 0..segs {
                let (a, b) = (i * segs + j + 1, i * segs + (j + 1) % segs + 1);
                obj.push_str(&format!("f {} {} {} {}\n", a, b, b + segs, a + segs));
            }
        }
        let mut m = forge_geometry::parse_obj(&obj).unwrap();
        assert_eq!(m.face_count(), rings * segs);
        assert!(forge_geometry::place_on_ground(&mut m, 2.0, [4.0, 0.0]));
        let (lo, hi) = m.bounds().unwrap();
        assert!((lo.z).abs() < 1e-4 && (hi.z - 2.0).abs() < 1e-3, "sphere should rest on the floor: {lo:?} {hi:?}");

        let (w, h) = (200u32, 160u32);
        let view = app_view(66f32.to_radians(), 27f32.to_radians(), 14.0, Vec3::new(2.0, 0.0, 1.0), 420.0, [100.0, 80.0], false);
        let up = r.upload(&m);
        assert_eq!(up.triangle_count(), rings * segs * 2);
        let img = r.render_view_uploaded(&[&up], &view, &transparent(), w, h);

        let centre = Vec3::new(4.0, 0.0, 1.0); // sphere centre after placement
        let s = view.project(centre).unwrap();
        let (cx, cy) = (s[0] as u32, s[1] as u32);
        assert_eq!(img[((cy * w + cx) * 4 + 3) as usize], 255, "sphere centre must be covered at {s:?}");
        // Silhouette width must match the CPU projection of the sphere's left/right extremes
        // (radius 1 after placement). Perspective bends the true tangent points slightly, hence the slack.
        let l = view.project(centre - view.right).unwrap();
        let rt = view.project(centre + view.right).unwrap();
        let want = (rt[0] - l[0]).abs();
        let (x0, _, x1, _) = alpha_bbox(&img, w, h, 127).unwrap();
        let width = (x1 + 1 - x0) as f32;
        assert!((width - want).abs() < 4.0, "silhouette width {width} vs CPU estimate {want}");
    }

    /// The 12 edges of an axis-aligned cube: every pair of corners one side apart.
    fn cube_edges(m: &Mesh) -> Vec<(u32, u32)> {
        let p = m.positions();
        let side = p.iter().flat_map(|a| p.iter().map(move |b| a.distance(*b))).filter(|d| *d > 1e-4).fold(f32::MAX, f32::min);
        let mut e = vec![];
        for i in 0..p.len() {
            for j in i + 1..p.len() {
                if (p[i].distance(p[j]) - side).abs() < 1e-3 {
                    e.push((i as u32, j as u32));
                }
            }
        }
        e
    }

    #[test]
    fn gpu_wire_shows_front_edges_and_hides_back_ones() {
        let Some(r) = renderer() else { return };
        let (w, h) = (160u32, 160u32);
        let m = Mesh::cube(1.0);
        let edges = cube_edges(&m);
        assert_eq!(edges.len(), 12);
        let view = app_view(0.7, 0.5, 8.0, Vec3::ZERO, 500.0, [80.0, 80.0], false);
        let solid = r.upload(&m);
        let wire = r.upload_wire(m.positions(), &edges).expect("wire fits");
        assert_eq!(wire.edge_count(), 12);
        let red = [1.0, 0.0, 0.0, 1.0];
        let img = r.render_view_wire(&[&solid], &[&wire], red, &view, &transparent(), w, h);
        let plain = r.render_view_uploaded(&[&solid], &view, &transparent(), w, h);
        let is_red = |px: &[u8]| px[0] > 200 && px[1] < 60 && px[2] < 60 && px[3] > 200;
        let count = |im: &[u8]| im.chunks(4).filter(|p| is_red(p)).count();
        assert_eq!(count(&plain), 0, "no wire without wires");
        let front = count(&img);
        assert!(front > 100, "front edges must show, got {front} red pixels");
        // Same edges seen through the solid (X-ray, nothing hides them) must show MORE lines than the opaque view:
        // the three back edges at the far corner are hidden by the faces in front.
        let xray = RenderParams { opacity: 0.3, ..transparent() };
        let img_x = r.render_view_wire(&[&solid], &[&wire], red, &view, &xray, w, h);
        let all = count(&img_x);
        assert!(all > front + 50, "X-ray shows the hidden edges too: {all} vs {front}");
        // Rewriting the points in place works for the same count and is refused for another.
        assert!(r.update_wire_points(&wire, m.positions()));
        assert!(!r.update_wire_points(&wire, &m.positions()[..4]));
    }

    #[test]
    fn gpu_points_and_picked_edges_are_depth_tested() {
        let Some(r) = renderer() else { return };
        let (w, h) = (200u32, 200u32);
        let m = Mesh::cube(1.0);
        let edges = cube_edges(&m);
        let view = app_view(0.7, 0.5, 8.0, Vec3::ZERO, 500.0, [100.0, 100.0], false);
        let solid = r.upload(&m);
        let mut wire = r.upload_wire(m.positions(), &edges).expect("wire fits");
        let n = m.positions().len();
        let blue = [0.0, 0.0, 1.0, 1.0];
        let green = [0.0, 1.0, 0.0, 1.0];
        let style = WireStyle {
            edge: [0.0; 4],
            picked_edge: green,
            point: [0.0; 4],
            picked_point: blue,
            tint: [0.0; 4],
            point_px: 11.0,
            face_dot_px: 0.0,
            outline: [0.0; 4],
            outline_px: 0.0,
        };
        let is_blue = |p: &[u8]| p[2] > 200 && p[0] < 60 && p[1] < 60 && p[3] > 200;
        let is_green = |p: &[u8]| p[1] > 200 && p[0] < 60 && p[2] < 60 && p[3] > 200;
        let count = |im: &[u8], f: &dyn Fn(&[u8]) -> bool| im.chunks(4).filter(|p| f(p)).count();
        // Nothing flagged, nothing picked: nothing drawn.
        let img = r.render_view_overlay(&[&solid], &[&wire], &style, &view, &transparent(), w, h);
        assert_eq!(count(&img, &is_blue) + count(&img, &is_green), 0);
        // Wrong length is refused.
        assert!(!r.set_point_flags(&wire, &vec![2; n - 1]));
        // All points picked: the front corners show, the far ones are hidden by the solid, X-ray shows all of them.
        assert!(r.set_point_flags(&wire, &vec![2; n]));
        let img = r.render_view_overlay(&[&solid], &[&wire], &style, &view, &transparent(), w, h);
        let front = count(&img, &is_blue);
        assert!(front > 100, "front points must show, got {front}");
        let xray = RenderParams {
            opacity: 0.3,
            ..transparent()
        };
        let img_x = r.render_view_overlay(&[&solid], &[&wire], &style, &view, &xray, w, h);
        let all = count(&img_x, &is_blue);
        assert!(
            all > front + 100,
            "X-ray shows the hidden points too: {all} vs {front}"
        );
        // Flag 0 hides a point.
        assert!(r.set_point_flags(&wire, &vec![0; n]));
        let img = r.render_view_overlay(&[&solid], &[&wire], &style, &view, &transparent(), w, h);
        assert_eq!(count(&img, &is_blue), 0);
        // Picked edges: all twelve in green show the front ones; none picked shows nothing.
        r.set_picked_edges(&mut wire, &edges);
        let img = r.render_view_overlay(&[&solid], &[&wire], &style, &view, &transparent(), w, h);
        let g = count(&img, &is_green);
        assert!(g > 100, "picked edges must show, got {g}");
        let img_x = r.render_view_overlay(&[&solid], &[&wire], &style, &view, &xray, w, h);
        assert!(count(&img_x, &is_green) > g + 50);
        r.set_picked_edges(&mut wire, &[]);
        let img = r.render_view_overlay(&[&solid], &[&wire], &style, &view, &transparent(), w, h);
        assert_eq!(count(&img, &is_green), 0);
    }

    #[test]
    fn gpu_face_dots_show_through_the_solid() {
        let Some(r) = renderer() else { return };
        let (w, h) = (200u32, 200u32);
        let m = Mesh::cube(1.0);
        let edges = cube_edges(&m);
        let view = app_view(0.7, 0.5, 8.0, Vec3::ZERO, 500.0, [100.0, 100.0], false);
        let solid = r.upload(&m);
        let mut wire = r.upload_wire(m.positions(), &edges).expect("wire fits");
        let blue = [0.0, 0.0, 1.0, 1.0];
        let style = WireStyle { point: blue, picked_point: blue, face_dot_px: 16.0, ..Default::default() };
        let is_blue = |p: &[u8]| p[2] > 200 && p[0] < 60 && p[1] < 60 && p[3] > 200;
        let count = |im: &[u8]| im.chunks(4).filter(|p| is_blue(p)).count();
        let draw = |wire: &GpuWire| r.render_view_overlay(&[&solid], &[wire], &style, &view, &transparent(), w, h);
        assert_eq!(count(&draw(&wire)), 0, "no dots until set");
        // A dot in the middle of the opaque cube is hidden by every face, a normal point there would not show: the
        // face dot has no depth test.
        r.set_face_dots(&mut wire, &[[0.0f32, 0.0, 0.0], [0.5, 0.5, 0.5]], &[2, 1]);
        let n = count(&draw(&wire));
        assert!(n > 200, "face dots show through the solid, got {n}");
        // Flag 0 hides a dot; a length mismatch and an empty list clear them.
        r.set_face_dots(&mut wire, &[[0.0f32, 0.0, 0.0]], &[0]);
        assert_eq!(count(&draw(&wire)), 0);
        r.set_face_dots(&mut wire, &[[0.0f32, 0.0, 0.0]], &[1, 1]);
        assert_eq!(count(&draw(&wire)), 0);
        r.set_face_dots(&mut wire, &[[0.0f32, 0.0, 0.0]], &[1]);
        assert!(count(&draw(&wire)) > 100);
        r.set_face_dots::<[f32; 3]>(&mut wire, &[], &[]);
        assert_eq!(count(&draw(&wire)), 0);
        // face_dot_px 0 switches them off.
        r.set_face_dots(&mut wire, &[[0.0f32, 0.0, 0.0]], &[1]);
        let off = WireStyle { face_dot_px: 0.0, ..style };
        let img = r.render_view_overlay(&[&solid], &[&wire], &off, &view, &transparent(), w, h);
        assert_eq!(count(&img), 0);
    }

    #[test]
    fn gpu_outline_is_thick_and_hidden_behind_solids() {
        let Some(r) = renderer() else { return };
        let (w, h) = (200u32, 200u32);
        let m = Mesh::cube(1.0);
        let view = app_view(0.7, 0.5, 8.0, Vec3::ZERO, 500.0, [100.0, 100.0], false);
        let solid = r.upload(&m);
        let orange = [1.0, 0.5, 0.0, 1.0];
        let style = WireStyle { outline: orange, outline_px: 4.0, ..Default::default() };
        let is_orange = |p: &[u8]| p[0] > 200 && p[1] > 90 && p[1] < 170 && p[2] < 60 && p[3] > 200;
        let count = |im: &[u8]| im.chunks(4).filter(|p| is_orange(p)).count();
        let draw = |o: &[&GpuOutline], meshes: &[&GpuMesh]| r.render_view_outline(meshes, &[], o, &style, &view, &transparent(), w, h);
        // A segment in empty space on the left of the cube: 4 px wide, about 60 px long.
        let free = ([-2.5f32, 0.0, -1.0], [-2.5f32, 0.0, 1.0]);
        let o = r.upload_outline(&[free]).expect("fits");
        let n = count(&draw(&[&o], &[&solid]));
        assert!(n > 100, "a thick segment shows, got {n}");
        // The same segment a little behind the cube's far corner is hidden by the solid, and shows with no solid.
        let behind = r.upload_outline(&[([-0.3f32, 2.0, -0.3], [0.3f32, 2.0, 0.3])]).expect("fits");
        let with_solid = count(&draw(&[&behind], &[&solid]));
        let without = count(&draw(&[&behind], &[]));
        assert!(without > 20, "visible alone: {without}");
        assert!(with_solid < without, "the cube hides part of it: {with_solid} vs {without}");
        // Off by width or colour alpha; an empty list uploads nothing.
        let off = WireStyle { outline_px: 0.0, ..style };
        assert_eq!(count(&r.render_view_outline(&[&solid], &[], &[&o], &off, &view, &transparent(), w, h)), 0);
        assert!(r.upload_outline(&[]).is_none());
    }

    #[test]
    fn gpu_tint_fills_front_faces_only() {
        let Some(r) = renderer() else { return };
        let (w, h) = (200u32, 200u32);
        let m = Mesh::cube(1.0);
        let edges = cube_edges(&m);
        let view = app_view(0.7, 0.5, 8.0, Vec3::ZERO, 500.0, [100.0, 100.0], false);
        let solid = r.upload(&m);
        let mut wire = r.upload_wire(m.positions(), &edges).expect("wire fits");
        // Every face of the cube as two triangles, found as the triples of corners that are mutually one side apart.
        let p = m.positions();
        let side = edges.iter().map(|(a, b)| p[*a as usize].distance(p[*b as usize])).fold(f32::MAX, f32::min);
        let near = |a: usize, b: usize| (p[a].distance(p[b]) - side).abs() < 1e-3;
        let mut tris: Vec<u32> = vec![];
        let n = p.len();
        for a in 0..n {
            for b in a + 1..n {
                for c in b + 1..n {
                    // Two sides one apart and the diagonal between the ends: half of a face (both halves, so a face is covered twice).
                    let (ab, bc, ac) = (near(a, b), near(b, c), near(a, c));
                    if (ab && bc && !ac) || (ab && ac && !bc) || (bc && ac && !ab) {
                        tris.extend_from_slice(&[a as u32, b as u32, c as u32]);
                    }
                }
            }
        }
        assert_eq!(tris.len(), 24 * 3, "four corner triples per face, six faces");
        let style = WireStyle { tint: [1.0, 0.0, 1.0, 1.0], ..Default::default() };
        let is_pink = |p: &[u8]| p[0] > 200 && p[2] > 200 && p[1] < 60 && p[3] > 200;
        let count = |im: &[u8]| im.chunks(4).filter(|p| is_pink(p)).count();
        let img = r.render_view_overlay(&[&solid], &[&wire], &style, &view, &transparent(), w, h);
        assert_eq!(count(&img), 0, "nothing without tint triangles");
        r.set_tint_triangles(&mut wire, &tris);
        let img = r.render_view_overlay(&[&solid], &[&wire], &style, &view, &transparent(), w, h);
        let front = count(&img);
        assert!(front > 2000, "the visible faces are filled, got {front}");
        let xray = RenderParams { opacity: 0.3, ..transparent() };
        let all = count(&r.render_view_overlay(&[&solid], &[&wire], &style, &view, &xray, w, h));
        assert!(all >= front, "X-ray shows at least as much: {all} vs {front}");
        // A bad list (not a multiple of 3, or an index out of range) clears the tint.
        r.set_tint_triangles(&mut wire, &[0, 1]);
        assert_eq!(count(&r.render_view_overlay(&[&solid], &[&wire], &style, &view, &transparent(), w, h)), 0);
    }
}
