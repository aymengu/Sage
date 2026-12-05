//! Several meshes in one viewport (README What next 0, steps i and ii). The scene is a list of
//! document objects (`Blender.objs`); ONE mesh at a time is the **active** one (`mesh_slot`, the one
//! the edit session, the gizmo and G / R / S work on, and it follows the selection). Every other
//! visible mesh is read straight from the document each frame: drawn (the GPU image holds the faces,
//! `draw_other_mesh` adds the edges) and picked here.

use crate::prelude::*;
use std::rc::Rc;

/// `Blender::draw_scene` sorts objects by depth with a kind number: 0 camera, 1 active mesh, 2 light,
/// `OTHER_MESH + slot` for every other mesh.
pub(crate) const OTHER_MESH: usize = 1000;

/// Where slot `i`'s local points land in the world: scale, then the euler rotation, then the pose
/// position at the current frame, then the parent chain (identity when the object has no parent).
/// The same formula the active mesh always used (`rotv`), so an object does not change its look when
/// it becomes the active one.
pub(crate) struct SlotXf {
    scl: V3,
    rot: V3,
    pos: V3,
    par: Option<Mat4>,
}

impl SlotXf {
    pub(crate) fn apply(&self, a: V3) -> V3 {
        let s = [a[0] * self.scl[0], a[1] * self.scl[1], a[2] * self.scl[2]];
        let p = add(rotv(s, self.rot), self.pos);
        match &self.par {
            Some(m) => m.transform_point3(Vec3::from(p)).to_array(),
            None => p,
        }
    }
}

impl SlotXf {
    /// `apply` for a whole point list, with the sines and cosines worked out once (the same operations in the same
    /// order as `apply` / `rotv`, so the numbers are identical) and the list split over threads when it is big.
    pub(crate) fn apply_all(&self, pts: &[V3]) -> Vec<V3> {
        let cs_sn = |a: f32| (a.cos(), a.sin());
        let (c0, c1, c2) = (cs_sn(self.rot[0]), cs_sn(self.rot[1]), cs_sn(self.rot[2]));
        let one = |a: &V3| -> V3 {
            let (x, y, z) = (a[0] * self.scl[0], a[1] * self.scl[1], a[2] * self.scl[2]);
            let (y, z) = (y * c0.0 - z * c0.1, y * c0.1 + z * c0.0);
            let (x, z) = (x * c1.0 + z * c1.1, -x * c1.1 + z * c1.0);
            let (x, y) = (x * c2.0 - y * c2.1, x * c2.1 + y * c2.0);
            let p = add([x, y, z], self.pos);
            match &self.par {
                Some(m) => m.transform_point3(Vec3::from(p)).to_array(),
                None => p,
            }
        };
        const PAR_MIN: usize = 100_000;
        if pts.len() < PAR_MIN {
            return pts.iter().map(one).collect();
        }
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(8);
        let per = pts.len().div_ceil(threads);
        let one = &one;
        std::thread::scope(|sc| {
            let hs: Vec<_> = pts.chunks(per).map(|c| sc.spawn(move || c.iter().map(one).collect::<Vec<V3>>())).collect();
            hs.into_iter().flat_map(|h| h.join().expect("transform thread")).collect()
        })
    }
}

/// A mesh object of the document with its points already in world space.
pub(crate) struct WorldMesh {
    /// Shared with the topology cache too, per object transform (`MeshTopo.world`).
    pub(crate) verts: Rc<Vec<V3>>,
    /// Shared with the topology cache (`mesh_topo`): the faces do not depend on the object's transform.
    pub(crate) faces: Rc<Vec<Vec<usize>>>,
    pub(crate) loose: Rc<Vec<(usize, usize)>>,
}

/// What a document mesh gives that does not depend on where the object is: its faces as index lists, its loose
/// edges and (built when the GPU first needs them) its polygons as `u32`. Building these
/// costs one heap allocation per face, so they are kept per mesh instead of being rebuilt on every frame
/// (`world_mesh` / `gpu_geometry` run several times per frame for every non-active mesh).
struct MeshTopo {
    /// Held so the document cannot free this mesh and hand its address to another one: the cache is keyed on
    /// `Arc` identity, and every document op that changes a mesh stores a NEW `Arc` (`Arc::new(mesh)`).
    #[allow(dead_code)] // only held, never read: it keeps the address the cache is keyed on from being reused
    mesh: std::sync::Arc<forge_geometry::Mesh>,
    faces: Rc<Vec<Vec<usize>>>,
    loose: Rc<Vec<(usize, usize)>>,
    polys: std::cell::OnceCell<Rc<Vec<Vec<u32>>>>,
    /// Never reused (unlike an address): part of the GPU key, so a rebuilt entry just means one more upload.
    serial: u64,
    /// The points in world space, one entry per transform seen (keyed by its probe, `xf_probe`). Copies made by
    /// Shift+D share one mesh, so a single slot was overwritten by every copy in turn and all of them were
    /// recomputed each frame.
    world: std::cell::RefCell<WorldCache>,
}

#[derive(Default)]
struct WorldCache {
    map: std::collections::HashMap<[u32; 12], (Rc<Vec<V3>>, u64)>,
    tick: u64,
}

/// Points kept in world space per mesh, at most (a 1M point mesh keeps 2 transforms, a cube 16384).
const WORLD_POINTS_KEPT: usize = 2_000_000;
const WORLD_ENTRIES_MAX: usize = 16_384;

impl MeshTopo {
    fn world_get(&self, probe: &[u32; 12]) -> Option<Rc<Vec<V3>>> {
        let mut w = self.world.borrow_mut();
        w.tick += 1;
        let t = w.tick;
        w.map.get_mut(probe).map(|e| {
            e.1 = t;
            e.0.clone()
        })
    }

    fn world_put(&self, probe: [u32; 12], v: Rc<Vec<V3>>) {
        let mut w = self.world.borrow_mut();
        let cap = (WORLD_POINTS_KEPT / v.len().max(1)).clamp(1, WORLD_ENTRIES_MAX);
        w.tick += 1;
        let t = w.tick;
        w.map.insert(probe, (v, t));
        if w.map.len() > cap {
            // Drop the older half in one pass (amortised O(1) per insert; a drag adds a new entry per copy per event).
            let mut ticks: Vec<u64> = w.map.values().map(|e| e.1).collect();
            let mid = ticks.len() / 2;
            let cut = *ticks.select_nth_unstable(mid).1;
            w.map.retain(|_, e| e.1 >= cut);
        }
    }
}

/// Where an object transform sends the origin and the three unit points: the transform is affine, so two
/// transforms with the same probe place every point the same way (the same trick as the overlay keys).
fn xf_probe(xf: &SlotXf) -> [u32; 12] {
    let mut out = [0u32; 12];
    for (k, p) in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].into_iter().enumerate() {
        let w = xf.apply(p);
        for j in 0..3 {
            out[k * 3 + j] = w[j].to_bits();
        }
    }
    out
}

/// Topologies kept: at least this many (most recent first), more while the faces held stay under the budget below.
const MESH_TOPO_KEPT: usize = 8;
/// Faces held by the cached topologies together (each costs about 100 bytes once the polygons are built). A scene of
/// many meshes keeps all of them (with only 8 kept, more than 8 visible meshes rebuilt every face list and every
/// world point list on every frame); a few huge meshes still count against it, so memory stays bounded.
const MESH_TOPO_FACES_KEPT: usize = 1_000_000;

#[derive(Default)]
struct TopoCache {
    /// Keyed on the `Arc`'s address; each entry holds the `Arc` (see `MeshTopo.mesh`), so an address is never reused
    /// while it is in here. The number is when it was last asked for.
    map: std::collections::HashMap<usize, (Rc<MeshTopo>, u64)>,
    tick: u64,
    faces: usize,
}

fn mesh_topo(mesh: &std::sync::Arc<forge_geometry::Mesh>) -> Rc<MeshTopo> {
    thread_local! {
        static CACHE: std::cell::RefCell<TopoCache> = std::cell::RefCell::new(TopoCache::default());
    }
    thread_local! {
        static SERIAL: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.tick += 1;
        let tick = c.tick;
        let key = std::sync::Arc::as_ptr(mesh) as usize;
        if let Some(e) = c.map.get_mut(&key) {
            e.1 = tick;
            return e.0.clone();
        }
        let t = Rc::new(MeshTopo {
            mesh: mesh.clone(),
            faces: Rc::new(mesh.iter_faces().map(|f| f.iter().map(|k| *k as usize).collect()).collect()),
            loose: Rc::new(mesh.loose_edges().iter().map(|(a, b)| (*a as usize, *b as usize)).collect()),
            polys: std::cell::OnceCell::new(),
            serial: SERIAL.with(|g| {
                g.set(g.get() + 1);
                g.get()
            }),
            world: std::cell::RefCell::new(WorldCache::default()),
        });
        c.faces += t.faces.len();
        c.map.insert(key, (t.clone(), tick));
        // Over the budget: drop the least recently asked for, down to the budget but never below MESH_TOPO_KEPT
        // entries (and never the one just made).
        while c.faces > MESH_TOPO_FACES_KEPT && c.map.len() > MESH_TOPO_KEPT {
            let Some(old) = c.map.iter().filter(|(k, _)| **k != key).min_by_key(|(_, e)| e.1).map(|(k, _)| *k) else { break };
            if let Some((gone, _)) = c.map.remove(&old) {
                c.faces -= gone.faces.len();
            }
        }
        t
    })
}

fn in_tri(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    let s = |p1: [f32; 2], p2: [f32; 2], p3: [f32; 2]| (p1[0] - p3[0]) * (p2[1] - p3[1]) - (p2[0] - p3[0]) * (p1[1] - p3[1]);
    let (d1, d2, d3) = (s(p, a, b), s(p, b, c), s(p, c, a));
    !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
}

/// The nearest depth at which screen point `p` is inside a face of the mesh (`verts` in world space),
/// or `None` when the point misses the mesh.
pub(crate) fn mesh_hit(pr: &Proj, p: [f32; 2], verts: &[V3], faces: &[Vec<usize>]) -> Option<f32> {
    let qs: Vec<V3> = verts.iter().map(|v| pr.q(*v)).collect();
    let mut best: Option<f32> = None;
    for f in faces {
        if f.len() < 3 || f.iter().any(|k| *k >= qs.len() || !pr.ok(qs[*k])) {
            continue;
        }
        let sp: Vec<[f32; 2]> = f.iter().map(|k| pr.s(qs[*k])).collect();
        for t in 1..f.len() - 1 {
            if in_tri(p, sp[0], sp[t], sp[t + 1]) {
                let z = (qs[f[0]][2] + qs[f[t]][2] + qs[f[t + 1]][2]) / 3.0;
                best = Some(best.map_or(z, |b| b.min(z)));
            }
        }
    }
    best
}

impl Blender {
    /// The world transform of slot `i` (see `SlotXf`).
    pub(crate) fn slot_xf(&self, i: usize) -> SlotXf {
        let doc = self.proj.doc();
        let id = self.objs[i];
        let t = doc.pose_at(id, self.frame).unwrap_or_default();
        let par = doc.object(id).and_then(|o| o.parent).and_then(|p| doc.world_matrix_at(p, self.frame));
        SlotXf { scl: t.scale.to_array(), rot: t.euler_xyz().to_array(), pos: t.translation.to_array(), par }
    }

    /// The world matrix of slot `i`'s parent at the current frame (`None` for a top-level object).
    pub(crate) fn parent_world(&self, i: usize) -> Option<Mat4> {
        let doc = self.proj.doc();
        doc.object(self.objs[i]).and_then(|o| o.parent).and_then(|p| doc.world_matrix_at(p, self.frame))
    }

    /// The document ids of every selected object (the active one included).
    pub(crate) fn selected_ids(&self) -> std::collections::HashSet<ObjectId> {
        self.sel_slots().into_iter().filter(|k| self.exists(*k)).map(|k| self.objs[k]).collect()
    }

    /// Is an ancestor of slot `i` selected too? Such an object follows its parent when the selection moves.
    pub(crate) fn ancestor_selected(&self, i: usize) -> bool {
        self.ancestor_in(i, &self.selected_ids())
    }

    /// [`Blender::ancestor_selected`] against a selection worked out once (`selected_ids`): asking it for every
    /// selected object in turn rebuilt the list each time, so starting a move on K objects cost about K^2.
    pub(crate) fn ancestor_in(&self, i: usize, sel: &std::collections::HashSet<ObjectId>) -> bool {
        let doc = self.proj.doc();
        let mut cur = doc.object(self.objs[i]).and_then(|o| o.parent);
        while let Some(p) = cur {
            if sel.contains(&p) {
                return true;
            }
            cur = doc.object(p).and_then(|o| o.parent);
        }
        false
    }

    /// A step (direction) in world space as the same step in the space slot `i`'s own position is
    /// measured in, i.e. through its parent (G / R on a child of a moved or turned parent).
    pub(crate) fn dir_to_parent(&self, i: usize, w: V3) -> V3 {
        Transform::world_dir_to_parent(self.parent_world(i), Vec3::from(w)).to_array()
    }

    /// Where slot `i`'s origin is in the world (differs from `obj_pos` only for a child).
    pub(crate) fn obj_wpos(&self, i: usize) -> V3 {
        self.slot_xf(i).apply([0.0; 3])
    }

    /// The visible mesh slots other than the active one: what the viewport reads from the document.
    pub(crate) fn others(&self) -> Vec<usize> {
        (0..self.nslots()).filter(|i| *i != self.mesh_slot && self.is_mesh(*i) && self.visible(*i)).collect()
    }

    /// How many faces mesh slot `i` has in the document, without copying the mesh (the stats line asks every frame).
    pub(crate) fn world_face_count(&self, i: usize) -> usize {
        let doc = self.proj.doc();
        let Some(ObjectKind::Mesh(mid)) = doc.object(self.objs[i]).map(|o| &o.kind) else { return 0 };
        doc.mesh(*mid).map(|m| m.face_count()).unwrap_or(0)
    }

    /// Mesh slot `i` from the document (NOT the working copy), points in world space.
    pub(crate) fn world_mesh(&self, i: usize) -> Option<WorldMesh> {
        let doc = self.proj.doc();
        let ObjectKind::Mesh(mid) = &doc.object(self.objs[i])?.kind else { return None };
        let mesh = doc.mesh(*mid)?;
        let xf = self.slot_xf(i);
        let topo = mesh_topo(mesh);
        let probe = xf_probe(&xf);
        let verts = topo.world_get(&probe).unwrap_or_else(|| {
            let v: Rc<Vec<V3>> = Rc::new(mesh.positions().iter().map(|p| xf.apply(p.to_array())).collect());
            topo.world_put(probe, v.clone());
            v
        });
        Some(WorldMesh {
            verts,
            faces: topo.faces.clone(),
            loose: topo.loose.clone(),
        })
    }

    /// The edges of a non-active mesh (its faces come from the GPU image). In solid view an edge is
    /// drawn when a face it borders looks at the camera; X-ray and Wire + X-ray show all of them.
    pub(crate) fn draw_other_mesh(&self, d: &mut Dl, pr: &Proj, i: usize) {
        let v = &self.view;
        if !v.overlays && v.shading != 0 {
            return;
        }
        let Some(wm) = self.world_mesh(i) else { return };
        // Solid / material view: no wireframe, only the selected object's orange outline (see `draw_cube`).
        if v.shading != 0 && !v.xray && !self.wire_only() {
            if self.is_sel(i) {
                // With GPU Edit Wire the outline is in the GPU image (`gpu_outline_wanted`); only the origin mark is CPU.
                if !self.gpu_outline_drawn() {
                    let occ = self.occluder_scene(pr);
                    d.lines(&super::occlude::silhouette_segments(pr, &wm.verts, &wm.faces, None, occ.as_deref()), 2.0, c(self.sel_color(i)));
                }
                if let Some(s) = pr.pt(self.obj_wpos(i)) {
                    d.ring(s, 5.0, 1.2, c(self.sel_color(i)));
                    d.circle(s, 1.5, c(self.sel_color(i)));
                }
            }
            return;
        }
        let normals = forge_geometry::normals::outward_face_normals(&wm.verts, &wm.faces);
        let see_through = v.xray || self.wire_only();
        let mut front: BTreeMap<(usize, usize), bool> = BTreeMap::new();
        for (k, f) in wm.faces.iter().enumerate() {
            let cen = mul(f.iter().fold([0.0_f32; 3], |a, q| add(a, wm.verts[*q])), 1.0 / f.len().max(1) as f32);
            let facing = if pr.ortho { dot(normals[k], pr.b.ph) > 0.0 } else { dot(normals[k], sub(pr.e, cen)) > 0.0 };
            for j in 0..f.len() {
                let (a, b) = (f[j], f[(j + 1) % f.len()]);
                *front.entry((a.min(b), a.max(b))).or_insert(false) |= facing;
            }
        }
        let mut segs: Vec<[f32; 4]> = vec![];
        for ((a, b), seen) in &front {
            if *seen || see_through {
                segs.extend(pr.line(wm.verts[*a], wm.verts[*b]));
            }
        }
        for (a, b) in wm.loose.iter() {
            if *a < wm.verts.len() && *b < wm.verts.len() && !front.contains_key(&(*a.min(b), *a.max(b))) {
                segs.extend(pr.line(wm.verts[*a], wm.verts[*b]));
            }
        }
        let sel = self.is_sel(i);
        let orange = c(0xf5792a);
        let (w, col) = if self.wire_only() {
            (if sel { 1.4 } else { 1.0 }, if sel { orange } else { c(0xc8c8c8) })
        } else if v.xray {
            (if sel { 1.2 } else { 0.9 }, if sel && v.overlays { orange } else { c(0xd0d0d0) })
        } else {
            (if sel { 1.6 } else { 0.8 }, if sel && v.overlays { orange } else { c(0x0a0a0a) })
        };
        d.lines(&segs, w, col);
        if sel && v.overlays {
            if let Some(s) = pr.pt(self.obj_wpos(i)) {
                d.ring(s, 5.0, 1.2, c(0xff9a8a));
                d.circle(s, 1.5, c(0xffffff));
            }
        }
    }

    /// Mesh slot `i` for the GPU: a key that changes whenever its world points or polygons do. It is short on
    /// purpose (the mesh cache's generation + where the transform sends four probe points), so a frame compares a
    /// few numbers instead of three words per point; the points and polygons themselves come from
    /// `gpu_geometry_data`, only when the key changed.
    pub(crate) fn gpu_geometry(&self, i: usize) -> Option<(ObjectId, Vec<u32>)> {
        let doc = self.proj.doc();
        let ObjectKind::Mesh(mid) = &doc.object(self.objs[i])?.kind else { return None };
        let mesh = doc.mesh(*mid)?;
        let topo = mesh_topo(mesh);
        let mut key: Vec<u32> = vec![topo.serial as u32, (topo.serial >> 32) as u32];
        key.extend(xf_probe(&self.slot_xf(i)));
        Some((self.objs[i], key))
    }

    /// The world points and the polygons (`u32`) of mesh slot `i` for a GPU upload.
    pub(crate) fn gpu_geometry_data(&self, i: usize) -> Option<(Vec<Vec3>, Rc<Vec<Vec<u32>>>)> {
        let doc = self.proj.doc();
        let ObjectKind::Mesh(mid) = &doc.object(self.objs[i])?.kind else { return None };
        let mesh = doc.mesh(*mid)?;
        let topo = mesh_topo(mesh);
        let wm = self.world_mesh(i)?;
        let verts: Vec<Vec3> = wm.verts.iter().map(|p| Vec3::from(*p)).collect();
        let polys = topo.polys.get_or_init(|| Rc::new(topo.faces.iter().map(|f| f.iter().map(|k| *k as u32).collect()).collect()));
        Some((verts, polys.clone()))
    }

    /// Object-mode pick: the nearest mesh under `p` (the active one from its working copy, the others
    /// from the document), as `(slot, depth)`.
    pub(crate) fn pick_mesh(&self, pr: &Proj, p: [f32; 2]) -> Option<(usize, f32)> {
        let mut best: Option<(usize, f32)> = None;
        let mut offer = |i: usize, z: f32| {
            if best.is_none_or(|b| z < b.1) {
                best = Some((i, z));
            }
        };
        if self.visible(self.mesh_slot) {
            let verts: Vec<V3> = self.cube_world(&self.ed.mesh.pos);
            if let Some(z) = mesh_hit(pr, p, &verts, &self.ed.mesh.faces) {
                offer(self.mesh_slot, z);
            }
        }
        for i in self.others() {
            if let Some(wm) = self.world_mesh(i) {
                if let Some(z) = mesh_hit(pr, p, &wm.verts, &wm.faces) {
                    offer(i, z);
                }
            }
        }
        best
    }
}
