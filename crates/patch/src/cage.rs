//! The quad cage the GPU pipeline renders, and its construction from a polygon mesh.
//!
//! Every patch is one quad. A mesh that is already all quads is used as it is; anything else
//! (triangles, n-gons, mixed) goes through one Catmull-Clark step, which turns every polygon
//! into quads. Further steps are available through [`Cage::refine`].

use std::collections::HashMap;
use std::fmt;

use forge_geometry::Mesh;
use glam::Vec3;

/// The patch id uses 26 bits in the shaders' `lists` encoding (see infinimesh ARCHITECTURE.md).
pub const MAX_PATCHES: usize = 1 << 26;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CageError {
    /// No faces to render.
    Empty,
    /// A face refers to a vertex that does not exist.
    BadIndex { quad: usize, index: u32 },
    /// More patches than the shaders can address.
    TooManyPatches(usize),
}

impl fmt::Display for CageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CageError::Empty => write!(f, "the mesh has no faces"),
            CageError::BadIndex { quad, index } => write!(f, "quad {quad} uses missing vertex {index}"),
            CageError::TooManyPatches(n) => write!(f, "{n} patches is over the limit of {MAX_PATCHES}"),
        }
    }
}

impl std::error::Error for CageError {}

/// Sharpness at or above this value is infinite: the crease never softens, however deep the
/// refinement (OpenSubdiv's `SHARPNESS_INFINITE`; Blender's crease 1.0 maps to exactly this).
pub const SHARPNESS_INFINITE: f32 = 10.0;

/// Sharpness (subdivision steps a crease survives) for a Blender edge crease value in 0..=1.
/// Blender stores `crease` but hands OpenSubdiv `crease² * 10`: crease 1.0 is infinitely sharp,
/// crease 0.5 stays sharp for 2.5 steps.
pub fn blender_crease_to_sharpness(crease: f32) -> f32 {
    let c = crease.clamp(0.0, 1.0);
    c * c * SHARPNESS_INFINITE
}

/// A semi-sharp crease: the edge's two vertex indices (low, high) and its sharpness.
pub type Crease = ((u32, u32), f32);

/// Quad patches with per-vertex normals and optional semi-sharp creases on edges.
#[derive(Debug, Clone, PartialEq)]
pub struct Cage {
    pub pos: Vec<Vec3>,
    pub nrm: Vec<Vec3>,
    pub quads: Vec<[u32; 4]>,
    /// Edges with sharpness > 0, sorted by vertex pair (deterministic). Empty for a smooth cage.
    pub creases: Vec<Crease>,
}

impl Cage {
    /// Build from positions and quads; normals are computed (area-weighted, unit length).
    pub fn from_quads(pos: Vec<Vec3>, quads: Vec<[u32; 4]>) -> Result<Self, CageError> {
        if quads.is_empty() {
            return Err(CageError::Empty);
        }
        if quads.len() > MAX_PATCHES {
            return Err(CageError::TooManyPatches(quads.len()));
        }
        for (qi, q) in quads.iter().enumerate() {
            if let Some(&index) = q.iter().find(|&&i| i as usize >= pos.len()) {
                return Err(CageError::BadIndex { quad: qi, index });
            }
        }
        let nrm = vertex_normals(&pos, &quads);
        Ok(Self { pos, nrm, quads, creases: vec![] })
    }

    /// The same cage with semi-sharp creases. Each item is an edge (either vertex order) and its
    /// sharpness (0 = smooth, [`SHARPNESS_INFINITE`] = never softens; use
    /// [`blender_crease_to_sharpness`] for Blender's values). Edges that are not in the cage are
    /// ignored, repeated edges keep the largest sharpness.
    pub fn with_creases(mut self, edges: impl IntoIterator<Item = ((u32, u32), f32)>) -> Self {
        let mut have: HashMap<(u32, u32), ()> = HashMap::new();
        for q in &self.quads {
            for j in 0..4 {
                let (a, b) = (q[j], q[(j + 1) % 4]);
                have.insert((a.min(b), a.max(b)), ());
            }
        }
        let mut map: HashMap<(u32, u32), f32> = HashMap::new();
        for ((a, b), sharp) in edges {
            let key = (a.min(b), a.max(b));
            if sharp > 0.0 && have.contains_key(&key) {
                let e = map.entry(key).or_insert(0.0);
                *e = e.max(sharp.min(SHARPNESS_INFINITE));
            }
        }
        let mut v: Vec<Crease> = map.into_iter().collect();
        v.sort_by_key(|c| c.0);
        self.creases = v;
        self
    }

    /// Creases as a lookup table.
    pub fn crease_map(&self) -> HashMap<(u32, u32), f32> {
        self.creases.iter().copied().collect()
    }

    /// Cage of a polygon mesh: all-quad meshes are taken as they are, anything else gets one
    /// Catmull-Clark step.
    pub fn from_mesh(mesh: &Mesh) -> Result<Self, CageError> {
        let faces: Vec<Vec<u32>> = mesh.iter_faces().map(|f| f.to_vec()).collect();
        if faces.is_empty() {
            return Err(CageError::Empty);
        }
        let pos = mesh.positions().to_vec();
        // The mesh stores Blender-style creases (0..=1); the cage works in sharpness steps.
        let sharp: HashMap<(u32, u32), f32> =
            mesh.creases().iter().map(|&(k, c)| (k, blender_crease_to_sharpness(c))).collect();
        if faces.iter().all(|f| f.len() == 4) {
            let quads = faces.iter().map(|f| [f[0], f[1], f[2], f[3]]).collect();
            return Ok(Self::from_quads(pos, quads)?.with_creases(sharp));
        }
        let (pos, quads, creases) = subdivide_creased(&pos, &faces, &sharp);
        Ok(Self::from_quads(pos, quads)?.with_creases(creases))
    }

    /// One more Catmull-Clark step (4x the patches).
    pub fn refine(&self) -> Result<Self, CageError> {
        let faces: Vec<Vec<u32>> = self.quads.iter().map(|q| q.to_vec()).collect();
        let (pos, quads, creases) = subdivide_creased(&self.pos, &faces, &self.crease_map());
        Ok(Self::from_quads(pos, quads)?.with_creases(creases))
    }

    /// Refine until there are at least `min_quads` patches (a cage already that big is unchanged).
    pub fn refine_to(mut self, min_quads: usize) -> Result<Self, CageError> {
        while self.quads.len() < min_quads {
            self = self.refine()?;
        }
        Ok(self)
    }

    pub fn patch_count(&self) -> usize {
        self.quads.len()
    }

    /// The shaders' `verts` buffer: two `vec4` per vertex, position then normal (`w` = 0).
    pub fn vertex_buffer(&self) -> Vec<[f32; 4]> {
        let mut out = Vec::with_capacity(self.pos.len() * 2);
        for (p, n) in self.pos.iter().zip(&self.nrm) {
            out.push([p.x, p.y, p.z, 0.0]);
            out.push([n.x, n.y, n.z, 0.0]);
        }
        out
    }

    /// The shaders' `quads` buffer: four vertex indices per patch.
    pub fn quad_buffer(&self) -> Vec<u32> {
        self.quads.iter().flatten().copied().collect()
    }

    /// Bounding box of the (undisplaced) cage.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for p in &self.pos {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        (lo, hi)
    }
}

/// Area-weighted vertex normals of a quad list (the cross product of the diagonals is twice the
/// quad's area normal).
fn vertex_normals(pos: &[Vec3], quads: &[[u32; 4]]) -> Vec<Vec3> {
    let mut acc = vec![Vec3::ZERO; pos.len()];
    for q in quads {
        let p = q.map(|i| pos[i as usize]);
        let n = (p[2] - p[0]).cross(p[3] - p[1]);
        for i in q {
            acc[*i as usize] += n;
        }
    }
    acc.into_iter().map(|n| if n.length_squared() > 1e-24 { n.normalize() } else { Vec3::Z }).collect()
}

/// One Catmull-Clark step on polygons. Output vertices are: the original vertices (moved),
/// then one point per face, then one point per edge; every polygon of k sides becomes k quads
/// with the winding of the input kept. Edges that do not have exactly two faces are treated as
/// boundary (midpoint edge points, cubic B-spline rule for vertices on two such edges).
pub(crate) fn subdivide(pos: &[Vec3], faces: &[Vec<u32>]) -> (Vec<Vec3>, Vec<[u32; 4]>) {
    let (p, q, _) = subdivide_creased(pos, faces, &HashMap::new());
    (p, q)
}

/// [`subdivide`] with semi-sharp creases (DeRose et al., OpenSubdiv's uniform rules). Returns the
/// creases of the refined mesh too: each crease edge splits in two and loses one unit of
/// sharpness; infinite creases stay infinite.
///
/// * Edge point: `(1 - s) * smooth + s * midpoint`, `s = min(sharpness, 1)`.
/// * A vertex with fewer than two sharp edges follows the smooth rule. With two it is a crease
///   vertex (`(6v + a + b) / 8`), with more a corner (stays put).
/// * While at least two of its sharp edges stay sharp the vertex uses that rule fully. When the
///   sharpness runs out inside the step it blends smooth and sharp rules by the average
///   `min(sharpness, 1)` of its sharp edges.
pub(crate) fn subdivide_creased(
    pos: &[Vec3],
    faces: &[Vec<u32>],
    creases: &HashMap<(u32, u32), f32>,
) -> (Vec<Vec3>, Vec<[u32; 4]>, Vec<Crease>) {
    let faces: Vec<&Vec<u32>> = faces.iter().filter(|f| f.len() >= 3).collect();
    let nv = pos.len();

    let face_pt: Vec<Vec3> =
        faces.iter().map(|f| f.iter().map(|&i| pos[i as usize]).sum::<Vec3>() / f.len() as f32).collect();

    // Edges in order of first appearance (deterministic output).
    struct Edge {
        a: u32,
        b: u32,
        faces: [usize; 2],
        count: u32,
    }
    let mut lookup: HashMap<(u32, u32), usize> = HashMap::new();
    let mut edges: Vec<Edge> = vec![];
    let mut face_edges: Vec<Vec<usize>> = Vec::with_capacity(faces.len());
    for (fi, f) in faces.iter().enumerate() {
        let mut fe = Vec::with_capacity(f.len());
        for j in 0..f.len() {
            let (a, b) = (f[j], f[(j + 1) % f.len()]);
            let key = (a.min(b), a.max(b));
            let id = *lookup.entry(key).or_insert_with(|| {
                edges.push(Edge { a: key.0, b: key.1, faces: [0; 2], count: 0 });
                edges.len() - 1
            });
            let e = &mut edges[id];
            if e.count < 2 {
                e.faces[e.count as usize] = fi;
            }
            e.count += 1;
            fe.push(id);
        }
        face_edges.push(fe);
    }

    let mid = |e: &Edge| (pos[e.a as usize] + pos[e.b as usize]) * 0.5;
    // Sharpness of every edge; only edges shared by exactly two faces can carry a crease.
    let sharp: Vec<f32> =
        edges.iter().map(|e| if e.count == 2 { creases.get(&(e.a, e.b)).copied().unwrap_or(0.0) } else { 0.0 }).collect();
    let edge_pt: Vec<Vec3> = edges
        .iter()
        .enumerate()
        .map(|(ei, e)| {
            if e.count == 2 {
                let smooth = (pos[e.a as usize] + pos[e.b as usize] + face_pt[e.faces[0]] + face_pt[e.faces[1]]) * 0.25;
                let s = sharp[ei].min(1.0);
                if s > 0.0 { smooth * (1.0 - s) + mid(e) * s } else { smooth }
            } else {
                mid(e)
            }
        })
        .collect();

    // Per original vertex: incident faces and edges.
    let mut v_faces: Vec<Vec<usize>> = vec![vec![]; nv];
    for (fi, f) in faces.iter().enumerate() {
        for &i in f.iter() {
            v_faces[i as usize].push(fi);
        }
    }
    let mut v_edges: Vec<Vec<usize>> = vec![vec![]; nv];
    for (ei, e) in edges.iter().enumerate() {
        v_edges[e.a as usize].push(ei);
        v_edges[e.b as usize].push(ei);
    }

    let mut out_pos: Vec<Vec3> = Vec::with_capacity(nv + faces.len() + edges.len());
    for v in 0..nv {
        let p = pos[v];
        let n = v_edges[v].len();
        let boundary: Vec<usize> = v_edges[v].iter().copied().filter(|&e| edges[e].count != 2).collect();
        let moved = if n == 0 {
            p
        } else if boundary.is_empty() {
            if n < 3 {
                p
            } else {
                let f_avg = v_faces[v].iter().map(|&f| face_pt[f]).sum::<Vec3>() / v_faces[v].len() as f32;
                let r_avg = v_edges[v].iter().map(|&e| mid(&edges[e])).sum::<Vec3>() / n as f32;
                let smooth = (f_avg + 2.0 * r_avg + (n as f32 - 3.0) * p) / n as f32;
                let sh: Vec<usize> = v_edges[v].iter().copied().filter(|&e| sharp[e] > 0.0).collect();
                if sh.len() < 2 {
                    smooth
                } else {
                    let other = |e: usize| {
                        let e = &edges[e];
                        pos[(if e.a as usize == v { e.b } else { e.a }) as usize]
                    };
                    let rule = if sh.len() == 2 { (6.0 * p + other(sh[0]) + other(sh[1])) / 8.0 } else { p };
                    let w = sh.iter().map(|&e| sharp[e].min(1.0)).sum::<f32>() / sh.len() as f32;
                    // Sharpness above 1 (or infinite) is still there after this step.
                    let still = sh.iter().filter(|&&e| sharp[e] > 1.0).count();
                    if still >= 2 { rule } else { smooth * (1.0 - w) + rule * w }
                }
            }
        } else if boundary.len() == 2 {
            let other = |e: usize| {
                let e = &edges[e];
                pos[(if e.a as usize == v { e.b } else { e.a }) as usize]
            };
            (6.0 * p + other(boundary[0]) + other(boundary[1])) / 8.0
        } else {
            p
        };
        out_pos.push(moved);
    }
    let face_base = nv as u32;
    out_pos.extend(face_pt.iter().copied());
    let edge_base = face_base + faces.len() as u32;
    out_pos.extend(edge_pt.iter().copied());

    let mut quads = Vec::with_capacity(faces.iter().map(|f| f.len()).sum());
    for (fi, f) in faces.iter().enumerate() {
        let k = f.len();
        for j in 0..k {
            let next = edge_base + face_edges[fi][j] as u32;
            let prev = edge_base + face_edges[fi][(j + k - 1) % k] as u32;
            quads.push([f[j], next, face_base + fi as u32, prev]);
        }
    }
    // Each crease edge becomes the two edges (end, edge point); sharpness drops by one step.
    let mut child: Vec<Crease> = vec![];
    for (ei, e) in edges.iter().enumerate() {
        let s = sharp[ei];
        let c = if s >= SHARPNESS_INFINITE { s } else { s - 1.0 };
        if c > 0.0 {
            let m = edge_base + ei as u32;
            child.push(((e.a.min(m), e.a.max(m)), c));
            child.push(((e.b.min(m), e.b.max(m)), c));
        }
    }
    child.sort_by_key(|c| c.0);
    (out_pos, quads, child)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge_counts(c: &Cage) -> HashMap<(u32, u32), u32> {
        let mut m = HashMap::new();
        for q in &c.quads {
            for j in 0..4 {
                let (a, b) = (q[j], q[(j + 1) % 4]);
                *m.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        m
    }

    fn euler(c: &Cage) -> i64 {
        c.pos.len() as i64 - edge_counts(c).len() as i64 + c.quads.len() as i64
    }

    #[test]
    fn all_quad_mesh_is_used_as_is() {
        let c = Cage::from_mesh(&Mesh::cube(1.0)).unwrap();
        assert_eq!((c.pos.len(), c.quads.len()), (8, 6));
        assert_eq!(euler(&c), 2);
    }

    #[test]
    fn cube_refines_to_24_closed_quads() {
        let c = Cage::from_mesh(&Mesh::cube(1.0)).unwrap().refine().unwrap();
        assert_eq!((c.pos.len(), c.quads.len()), (26, 24)); // 8 + 6 face + 12 edge points
        assert_eq!(euler(&c), 2);
        assert!(edge_counts(&c).values().all(|&n| n == 2), "closed manifold stays closed");
    }

    #[test]
    fn cube_corners_move_in_symmetrically_and_normals_point_out() {
        let c = Cage::from_mesh(&Mesh::cube(1.0)).unwrap().refine().unwrap();
        let corner_len: Vec<f32> = (0..8).map(|i| c.pos[i].length()).collect();
        assert!(corner_len.iter().all(|l| (l - corner_len[0]).abs() < 1e-5));
        assert!(corner_len[0] < 3f32.sqrt(), "smoothing pulls the corners in");
        for (p, n) in c.pos.iter().zip(&c.nrm) {
            assert!((n.length() - 1.0).abs() < 1e-4);
            assert!(p.dot(*n) > 0.0, "normal at {p:?} points inward");
        }
    }

    #[test]
    fn triangle_becomes_three_quads_with_midpoint_boundary() {
        let mesh = Mesh::from_polygons(
            vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            &[&[0, 1, 2]],
        )
        .unwrap();
        let c = Cage::from_mesh(&mesh).unwrap();
        assert_eq!((c.pos.len(), c.quads.len()), (3 + 1 + 3, 3));
        // Boundary edge points are exact midpoints.
        assert!(c.pos.contains(&Vec3::new(0.5, 0.0, 0.0)));
        assert!(c.pos.contains(&Vec3::new(0.5, 0.5, 0.0)));
    }

    #[test]
    fn tetrahedron_gives_twelve_quads_on_a_closed_surface() {
        let p = vec![Vec3::new(1., 1., 1.), Vec3::new(1., -1., -1.), Vec3::new(-1., 1., -1.), Vec3::new(-1., -1., 1.)];
        let mesh = Mesh::from_polygons(p, &[&[0, 2, 1], &[0, 1, 3], &[0, 3, 2], &[1, 2, 3]]).unwrap();
        let c = Cage::from_mesh(&mesh).unwrap();
        assert_eq!((c.pos.len(), c.quads.len()), (14, 12));
        assert_eq!(euler(&c), 2);
        assert!(edge_counts(&c).values().all(|&n| n == 2));
    }

    #[test]
    fn pentagon_becomes_five_quads() {
        let ring: Vec<Vec3> = (0..5)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 5.0;
                Vec3::new(a.cos(), a.sin(), 0.0)
            })
            .collect();
        let mesh = Mesh::from_polygons(ring, &[&[0, 1, 2, 3, 4]]).unwrap();
        let c = Cage::from_mesh(&mesh).unwrap();
        assert_eq!(c.quads.len(), 5);
        assert!(c.nrm.iter().all(|n| n.z > 0.99), "winding is kept, so the normal stays +Z");
    }

    #[test]
    fn refine_to_reaches_the_target_and_is_deterministic() {
        let a = Cage::from_mesh(&Mesh::cube(1.0)).unwrap().refine_to(1000).unwrap();
        let b = Cage::from_mesh(&Mesh::cube(1.0)).unwrap().refine_to(1000).unwrap();
        assert_eq!(a.quads.len(), 1536); // 6 * 4^4
        assert_eq!(a, b);
        let (lo, hi) = a.bounds();
        assert!(lo.min_element() > -1.0 && hi.max_element() < 1.0, "the limit surface stays inside the cube");
    }

    #[test]
    fn gpu_buffers_match_the_shader_layout() {
        let c = Cage::from_mesh(&Mesh::cube(1.0)).unwrap();
        let v = c.vertex_buffer();
        assert_eq!(v.len(), c.pos.len() * 2);
        assert_eq!(v[0][..3], c.pos[0].to_array());
        assert_eq!(v[1][..3], c.nrm[0].to_array());
        let q = c.quad_buffer();
        assert_eq!(q.len(), c.quads.len() * 4);
        assert_eq!(q[..4], c.quads[0]);
    }

    #[test]
    fn the_test_world_becomes_exact_patches() {
        // The app's "Test" scene: 6 * 16 * 16 quads, small enough for the exact limit fit.
        let world = forge_geometry::test_world(16, 60.0, 6.0);
        let cage = Cage::from_mesh(&world).unwrap();
        assert_eq!(cage.patch_count(), 1536);
        let t = std::time::Instant::now();
        let ctrl = crate::limit::build(&cage).expect("1536 patches fit the refinement budget");
        eprintln!("exact limit fit of the test world: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
        assert_eq!(ctrl.len(), 1536);
        assert!(ctrl.iter().flatten().all(|p| p.is_finite()));
    }

    #[test]
    fn the_endless_world_window_becomes_exact_patches() {
        // The Test world's sliding window (far from the origin, to prove the coordinates stay small).
        let (world, heights) = forge_geometry::world_window([40_000_000, -12_345_678]);
        let t = std::time::Instant::now();
        let cage = Cage::from_mesh(&world).unwrap();
        let n = forge_geometry::WORLD_N;
        assert_eq!(cage.patch_count(), 2 * n * n + 4 * n);
        let built = t.elapsed();
        let t = std::time::Instant::now();
        let ctrl = crate::limit::build(&cage).expect("the window fits the refinement budget");
        eprintln!("endless window: cage {:.0} ms, exact limit fit {:.0} ms ({} patches)", built.as_secs_f64() * 1e3, t.elapsed().as_secs_f64() * 1e3, ctrl.len());
        assert_eq!(ctrl.len(), cage.patch_count());
        assert!(ctrl.iter().flatten().all(|p| p.is_finite()));
        // The fitted surface really is the surface the player walks on: at the middle of the window the
        // patch that covers it evaluates to `surface_height`. Patch `q` of the top grid is quad
        // (i, j) = (q % n, q / n) in `window_faces` order only for the top faces, so find it by corner.
        let half = n / 2;
        let (i, j) = (half, half);
        let quad_index = cage.quads.iter().position(|q| q[0] == (j * (n + 1) + i) as u32 && q[1] == (j * (n + 1) + i + 1) as u32).expect("the middle quad");
        let c = &ctrl[quad_index];
        // Bicubic Bezier at (u, v) = (0.5, 0.5): weights 1/8, 3/8, 3/8, 1/8 per direction.
        let w = [0.125f32, 0.375, 0.375, 0.125];
        let mut p = Vec3::ZERO;
        for a in 0..4 {
            for b in 0..4 {
                p += c[a * 4 + b] * w[a] * w[b];
            }
        }
        let want = forge_geometry::surface_height(&heights, p.x, p.y).unwrap();
        assert!((p.z - want).abs() < 0.02 * want.abs().max(1.0), "patch gives {} at ({}, {}), the walking surface {want}", p.z, p.x, p.y);
    }

    #[test]
    fn invalid_input_is_rejected() {
        assert_eq!(Cage::from_quads(vec![Vec3::ZERO], vec![]).unwrap_err(), CageError::Empty);
        assert_eq!(
            Cage::from_quads(vec![Vec3::ZERO; 3], vec![[0, 1, 2, 3]]).unwrap_err(),
            CageError::BadIndex { quad: 0, index: 3 }
        );
    }
}
