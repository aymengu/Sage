//! GPU-rendered solid for the 3D viewport (on by default, toggle: Shift+G), plus OBJ import.
//! Shift+P swaps the cube's flat faces for the GPU patch surface (`sage-patch`): the edit
//! cage's quads become smooth patches that the GPU culls and subdivides per frame.
//!
//! The cube and an optional imported mesh are rendered by `forge-render` with *exactly*
//! the camera the CPU path uses (`Blender::proj`), then shown as one image under the CPU
//! overlays. Grid, cube edges, gizmos and text stay on the display list so they line up.

use crate::prelude::*;
use forge_geometry::glam::{Mat3, Vec3};
use forge_geometry::{parse_crease_json, parse_obj, place_on_ground, Mesh};
use sage_patch::{exact_fit, short_count, Cage, DispStore, GpuCage, TileDelta, PatchCtrl, PatchParams, PatchPick, PatchProjection, PatchRenderer};
use forge_render::{GpuMesh, GpuOutline, GpuWire, RenderParams, Renderer, ScreenView, WireStyle};
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

/// Upper bound on rendered pixels per frame (about 1080p). Larger or high-DPI viewports
/// are rendered at reduced scale and stretched, to stay near 60 fps.
const MAX_PIXELS: f32 = 2_100_000.0;
/// Largest import accepted (triangles after fan triangulation).
const MAX_IMPORT_TRIS: usize = 3_000_000;
/// Largest model that can become the editable object (edit mode and sculpting work per vertex on the CPU).
const MAX_EDIT_FACES: usize = 5_000;
/// Longest side of an imported model, in world units (the cube is 2 wide).
const IMPORT_EXTENT: f32 = 2.0;
/// How long the patch cage must stay still before the exact (slow) surface replaces the quick preview.
const PATCH_REST: Duration = Duration::from_millis(200);
/// Cages with more faces than this show the quick preview even the first time they appear (the exact fit of
/// 1500 patches is about 0.6 s of CPU). Smaller ones are fitted at once on first show.
const PREVIEW_FIRST_FACES: usize = 500;
/// Where an imported model is placed (next to the cube, on the ground).
const IMPORT_CENTER: [f32; 2] = [4.0, 0.0];

/// An exact limit-patch fit running on a worker thread for the cage with this geometry key.
struct ExactJob {
    key: Vec<u32>,
    rx: mpsc::Receiver<(Cage, Option<Vec<PatchCtrl>>)>,
}

pub(crate) struct Imported {
    pub(crate) name: String,
    pub(crate) mesh: Mesh,
}

/// Result of polling the native file picker.
pub(crate) enum Pick {
    Waiting,
    Done(Option<PathBuf>),
}

pub(crate) struct GpuView {
    pub(crate) on: bool,
    pub(crate) renderer: Option<Renderer>,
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
    imported: Option<Imported>,
    imp_gen: u32,
    imp_gpu: Option<(u32, GpuMesh)>,
    /// The edited mesh on the GPU: its geometry key, the fingerprint of its faces, the buffers.
    cube_gpu: Option<(Vec<u32>, u64, GpuMesh)>,
    /// What `cube_gpu` was last written for: the edit mesh's (points, faces) fingerprints and where the object transform
    /// sends the origin and the unit points. `Blender::gpu_edit_mesh` hands the mesh out only while both still match.
    cube_for: Option<((u64, u64), [V3; 4])>,
    /// The edit mesh's edges as GPU lines (`Blender::gpu_wire_wanted`): hash of faces + loose edges, the geometry key the
    /// points were written for, the buffers.
    wire_gpu: Option<(u64, Vec<u32>, GpuWire)>,
    /// The last picture was drawn with the GPU wire, so the CPU edit edges are skipped (`draw_edit`).
    pub(crate) wire_on: bool,
    /// The last picture was drawn with the GPU outline of the selected objects (Object Mode): the CPU draws none (`draw_cube`).
    pub(crate) outline_on: bool,
    /// Selection key the GPU point flags and picked edges of `wire_gpu` were written for (`None` = not written yet).
    wire_marks: Option<u64>,
    /// Key (selection + geometry + dense flag) the X-ray face dots of `wire_gpu` were written for; 0 = none are there.
    wire_dots: u64,
    /// The other mesh objects of the scene, uploaded once per change of their world points (keyed by object).
    others_gpu: BTreeMap<ObjectId, (Vec<u32>, GpuMesh)>,
    /// The Join modifier's result in world space (key = base geometry + targets + settings), drawn in place of the base and its targets.
    join_gpu: Option<(Vec<u32>, GpuMesh)>,
    pending: Option<Box<dyn FnMut() -> Pick>>,
    /// Patch-surface mode (Shift+P) and its renderer, created on first use.
    pub(crate) patch_on: bool,
    patch: Option<PatchRenderer>,
    patch_failed: bool,
    patch_gpu: Option<(Vec<u32>, GpuCage)>,
    /// Multires sculpt: the exact patches of `patch_gpu` (same key) for picking and dabs; `None` while only a preview is shown.
    pick: Option<(Vec<u32>, PatchPick)>,
    /// Multires sculpt: the height tiles per GPU-cage patch, the topology (faces fingerprint) they belong to, a counter
    /// that moves with every change, and what was last given to the GPU (cage key, counter, tiles shown).
    pub(crate) disp: DispStore,
    disp_topo: u64,
    disp_gen: u64,
    /// Undo of height-tile strokes: (the `Timeline` length when the stroke ended, what it changed). Strokes are not
    /// in the `Timeline` (the store is not a document), so the marker orders them against its steps.
    pub(crate) disp_undo: Vec<(usize, TileDelta)>,
    pub(crate) disp_redo: Vec<(usize, TileDelta)>,
    /// `Timeline::pushed` when the newest stroke went onto `disp_redo`: a new step since then ends the redo chain, as in the Timeline.
    disp_redo_at: usize,
    /// A stroke is being recorded by `disp` (from its first dab to the mouse release).
    disp_recording: bool,
    disp_applied: Option<(Vec<u32>, u64, bool)>,
    /// The last frame was drawn by the patch surface (a stroke can be picked on it).
    patch_drawn: bool,
    /// "Still fitting" was already shown for this wait.
    disp_wait_said: bool,
    exact_job: Option<ExactJob>,
    /// One-line stats of the last patch frame, for the viewport overlay.
    pub(crate) patch_info: String,
    /// Polygons of the last patch frame: (drawn this frame, the surface at its deepest level).
    pub(crate) patch_polys: Option<(f64, f64)>,
    /// While the cage is being edited, draw a quick approximate surface and build the exact one once it rests.
    pub(crate) patch_fast: bool,
    /// The exact surface was already built for the current cage (nothing left to upgrade).
    patch_exact_done: bool,
    /// When the patch cage last changed.
    patch_edit_at: Instant,
    /// The patch LOD budget controller is still converging: render again next frame.
    pub(crate) settling: bool,
    settle_frames: u32,
    /// Adaptive resolution while the picture is moving: a factor on the render scale (1.0 = full), lowered when
    /// frames miss the 60 Hz beat and raised again when they do not, and back to 1.0 once the view rests.
    pub(crate) adapt: f32,
    adapt_sig: u64,
    adapt_at: Instant,
    moved_at: Instant,
}

impl GpuView {
    /// The GPU copy of another mesh object and the geometry key it was uploaded for.
    pub(crate) fn others_gpu_entry(&self, id: ObjectId) -> Option<(&Vec<u32>, &GpuMesh)> {
        self.others_gpu.get(&id).map(|(k, m)| (k, m))
    }

    pub(crate) fn new() -> Self {
        Self {
            on: true,
            renderer: None,
            failed: false,
            key: vec![],
            frame: None,
            area: [0.0; 4],
            retired: vec![],
            scale: 1.0,
            ms: 0.0,
            size: (0, 0),
            imported: None,
            imp_gen: 0,
            imp_gpu: None,
            cube_gpu: None,
            cube_for: None,
            wire_gpu: None,
            wire_on: false,
            outline_on: false,
            wire_marks: None,
            wire_dots: 0,
            others_gpu: BTreeMap::new(),
            join_gpu: None,
            pending: None,
            patch_on: false,
            patch: None,
            patch_failed: false,
            patch_gpu: None,
            pick: None,
            disp: DispStore::new(),
            disp_undo: Vec::new(),
            disp_redo: Vec::new(),
            disp_redo_at: 0,
            disp_recording: false,
            disp_topo: 0,
            disp_gen: 0,
            disp_applied: None,
            patch_drawn: false,
            disp_wait_said: false,
            exact_job: None,
            patch_info: String::new(),
            patch_polys: None,
            patch_fast: true,
            patch_exact_done: true,
            patch_edit_at: Instant::now(),
            settling: false,
            settle_frames: 0,
            adapt: 1.0,
            adapt_sig: 0,
            adapt_at: Instant::now(),
            moved_at: Instant::now(),
        }
    }

    fn drop_frame(&mut self) {
        if let Some(old) = self.frame.take() {
            self.retired.push(old);
        }
        self.key.clear();
        self.wire_on = false;
        self.outline_on = false;
    }

    /// Bytes of mesh vertex / index buffers held on the GPU (reported by the benchmark).
    pub(crate) fn mesh_bytes(&self) -> u64 {
        let all = self.cube_gpu.iter().map(|c| &c.2).chain(self.imp_gpu.iter().map(|c| &c.1)).chain(self.others_gpu.values().map(|c| &c.1)).chain(self.join_gpu.iter().map(|c| &c.1));
        all.map(GpuMesh::buffer_bytes).sum()
    }

    pub(crate) fn has_import(&self) -> bool {
        self.imported.is_some()
    }

    pub(crate) fn import_name(&self) -> Option<&str> {
        self.imported.as_ref().map(|i| i.name.as_str())
    }
}

impl Blender {
    /// Try to create the renderer once. Returns whether a GPU renderer is available.
    fn ensure_renderer(&mut self) -> bool {
        if self.gpu.renderer.is_none() && !self.gpu.failed {
            match Renderer::new() {
                Ok(r) => self.gpu.renderer = Some(r),
                Err(e) => {
                    self.gpu.failed = true;
                    self.say(format!("GPU solid unavailable: {e}"));
                }
            }
        }
        self.gpu.renderer.is_some()
    }

    /// Shift+P: show the cube as GPU patch surface instead of its flat faces.
    pub(crate) fn toggle_patch_surface(&mut self) {
        if self.gpu.patch_on {
            self.gpu.patch_on = false;
            self.gpu.patch_polys = None;
            self.gpu.drop_frame();
            self.say("Patch surface: off");
            return;
        }
        if self.gpu.patch.is_none() && !self.gpu.patch_failed {
            match PatchRenderer::new() {
                Ok(r) => self.gpu.patch = Some(r),
                Err(e) => {
                    self.gpu.patch_failed = true;
                    self.say(format!("Patch surface unavailable: {e}"));
                    return;
                }
            }
        }
        if self.gpu.patch.is_none() {
            return self.say("Patch surface unavailable on this machine");
        }
        if !self.gpu.on {
            self.gpu.on = self.ensure_renderer();
        }
        self.gpu.patch_on = true;
        self.gpu.drop_frame();
        self.say("Patch surface: on (Shift+P to switch back; perspective only, no X-ray, no import)");
    }

    /// A sculpt stroke at a Multiresolution level: a Draw / Clay dab goes into the height tiles (`DispStore`) instead
    /// of moving cage points, so the sculpt survives SDiv changes and costs nothing on untouched patches. Returns
    /// whether it handled the stroke; `false` = nothing to do here (no Multiresolution shown, the patch surface is not
    /// what is on screen, or a Grab / Smooth brush, which still move cage points).
    ///
    /// The dab is picked on the base surface (`PatchPick`), its radius is the brush's screen radius at the hit and its
    /// height a fraction of that radius (a guess, tune on screen). Undoable, baked by Apply /
    /// Del Lower (`bake_sculpt`), not saved yet (see the Handoff).
    pub(crate) fn multires_stroke(&mut self, area: R4, pt: [f32; 2]) -> bool {
        if self.multires_level().is_none() || !self.gpu.patch_drawn || !matches!(self.brush, 0 | 1 | 8) {
            return false;
        }
        if !self.multires_ready() {
            // Only a quick preview is shown (the cage just changed): there are no exact patches to dab yet.
            if !self.gpu.disp_wait_said {
                self.gpu.disp_wait_said = true;
                self.say("Multires: the exact surface is still being fitted, dab again in a moment");
            }
            return true;
        }
        self.gpu.disp_wait_said = false;
        let pr = self.proj(area);
        let (o, d) = if pr.ortho {
            let a = (pt[0] - pr.cx) * pr.dist / pr.fp;
            let b = -(pt[1] - pr.cy) * pr.dist / pr.fp;
            ([0, 1, 2].map(|i| pr.e[i] + pr.b.r[i] * a + pr.b.u[i] * b), pr.b.f)
        } else {
            let a = (pt[0] - pr.cx) / pr.fp;
            let b = -(pt[1] - pr.cy) / pr.fp;
            (pr.e, [0, 1, 2].map(|i| pr.b.r[i] * a + pr.b.u[i] * b + pr.b.f[i]))
        };
        let rad_px = self.gv("brush_size", 100.0).max(4.0);
        let k = (self.gv("brush_str", 0.5) * 4.0 * 0.03).min(0.4);
        let sign = if self.gv("dir", 0.0) > 0.5 { -1.0_f32 } else { 1.0 };
        let (ortho, dist, fp) = (pr.ortho, pr.dist, pr.fp);
        if !self.gpu.disp_recording {
            self.gpu.disp_recording = true;
            self.gpu.disp.begin_stroke();
            self.gpu.disp_redo.clear();
        }
        let Some((_, pick)) = self.gpu.pick.as_ref() else { return true };
        let hit = pick.dab_with(&mut self.gpu.disp, Vec3::from(o), Vec3::from(d), |h| {
            // `d` has a forward component of 1, so `t` is the distance along the view direction.
            let depth = if ortho { dist } else { h.t };
            let radius = rad_px * depth.max(0.05) / fp;
            (radius, sign * k * 0.25 * radius)
        });
        if hit.is_some() {
            self.gpu.disp_gen += 1;
            self.gpu.drop_frame();
        }
        true
    }

    /// The exact patches are on screen and pickable, so a Multires dab can land (a quick preview after a cage change is not).
    pub(crate) fn multires_ready(&self) -> bool {
        self.gpu.patch_exact_done && self.gpu.patch_gpu.as_ref().zip(self.gpu.pick.as_ref()).is_some_and(|((k, _), (pk, _))| k == pk)
    }

    /// The mouse was released after a sculpt stroke: what the stroke put into the height tiles becomes one undo step.
    /// Call it AFTER the stroke's `commit_edit`, so the marker counts the steps that stroke made itself.
    pub(crate) fn multires_stroke_end(&mut self) {
        if !std::mem::take(&mut self.gpu.disp_recording) {
            return;
        }
        if let Some(d) = self.gpu.disp.end_stroke() {
            self.gpu.disp_undo.push((self.tl.position(), d));
            if self.gpu.disp_undo.len() > 20 {
                self.gpu.disp_undo.remove(0);
            }
        }
    }

    /// Ctrl+Z / Ctrl+Shift+Z for height-tile strokes: when the newest thing done was a stroke (no `Timeline` step
    /// since), it is undone / redone here and `true` is returned; otherwise the caller undoes a `Timeline` step.
    pub(crate) fn multires_undo_redo(&mut self, redo: bool) -> bool {
        let g = &mut self.gpu;
        if redo && g.disp_redo_at != self.tl.pushed() {
            g.disp_redo.clear();
        }
        let (from, to) = if redo { (&mut g.disp_redo, &mut g.disp_undo) } else { (&mut g.disp_undo, &mut g.disp_redo) };
        if !from.last().is_some_and(|(n, _)| *n == self.tl.position()) {
            return false;
        }
        let Some((n, d)) = from.pop() else { return false };
        if !redo {
            g.disp_redo_at = self.tl.pushed();
        }
        to.push((n, g.disp.swap(d)));
        g.disp_gen += 1;
        self.gpu.drop_frame();
        self.say(if redo { "Redo sculpt stroke" } else { "Undo sculpt stroke" });
        true
    }

    /// Moves the points of the baked mesh `m` at `level` by the sculpt in the height tiles, so Apply / Del Lower keep it.
    /// The tiles are measured on the cage the surface is drawn from (world space, no creases), rebuilt here so a hidden
    /// or not yet refitted surface cannot give a stale one. Does nothing without tiles for this topology.
    pub(crate) fn bake_sculpt(&self, m: &EditMesh, level: u32, pos: &mut [V3]) -> Result<(), String> {
        if self.gpu.disp.is_empty() || self.gpu.disp_topo != self.edit_mesh_fp().1 {
            return Ok(());
        }
        let fail = || "the sculpt cannot be baked on this mesh".to_string();
        // World -> the mesh's space for directions: the object transform is affine.
        let o = Vec3::from(self.cube_t([0.0; 3]));
        let col = |a: V3| Vec3::from(self.cube_t(a)) - o;
        let lin = Mat3::from_cols(col([1.0, 0.0, 0.0]), col([0.0, 1.0, 0.0]), col([0.0, 0.0, 1.0]));
        if lin.determinant().abs() < 1e-9 {
            return Err("the object has zero scale".into());
        }
        let inv = lin.inverse();
        let world: Vec<Vec3> = self.cube_world(&m.pos).into_iter().map(Vec3::from).collect();
        let cage = make_cage(&m.faces, &world, &BTreeMap::new(), 100).ok_or_else(fail)?;
        let pick = exact_fit(&cage).and_then(|c| PatchPick::new(&cage, c)).ok_or_else(fail)?;
        let offsets = sage_patch::multires::sculpt_offsets(&m.faces, level, &pick, &self.gpu.disp).filter(|o| o.len() == pos.len()).ok_or_else(fail)?;
        for (p, d) in pos.iter_mut().zip(offsets) {
            *p = (Vec3::from(*p) + inv * d).to_array();
        }
        Ok(())
    }

    /// Drop every height tile and the stroke history (another scene is being shown).
    pub(crate) fn forget_sculpt_tiles(&mut self) {
        self.gpu.disp.clear();
        self.gpu.disp_undo.clear();
        self.gpu.disp_redo.clear();
        self.gpu.disp_recording = false;
        self.gpu.disp_gen += 1;
        self.gpu.drop_frame();
    }

    /// The modifier stack changed: when a Multiresolution is shown at level 1 or more, make sure the patch renderer and the GPU
    /// solid exist, and draw the next frame fresh.
    pub(crate) fn multires_changed(&mut self) {
        if self.multires_level().is_some() {
            if self.gpu.patch.is_none() && !self.gpu.patch_failed {
                match PatchRenderer::new() {
                    Ok(r) => self.gpu.patch = Some(r),
                    Err(e) => {
                        self.gpu.patch_failed = true;
                        self.say(format!("Multiresolution needs the patch surface, unavailable: {e}"));
                    }
                }
            }
            if !self.gpu.on {
                self.gpu.on = self.ensure_renderer();
            }
        } else if !self.gpu.patch_on {
            self.gpu.patch_polys = None;
        }
        self.gpu.drop_frame();
    }

    /// Side panel / View menu: quick preview while the cage is being edited, on or off.
    pub(crate) fn toggle_patch_fast(&mut self) {
        self.gpu.patch_fast = !self.gpu.patch_fast;
        // Rebuild in the new mode: a preview left on screen would otherwise stay, labelled as exact.
        self.gpu.patch_gpu = None;
        self.gpu.exact_job = None;
        self.gpu.patch_exact_done = true;
        self.gpu.drop_frame();
        self.say(if self.gpu.patch_fast { "Fast edit preview: on" } else { "Fast edit preview: off (exact surface every frame, slower)" });
    }

    /// Called every frame: creates the renderer on first use. If there is no usable GPU the
    /// solid is switched off (the viewport then shows edges only) and the reason is announced.
    pub(crate) fn gpu_prepare(&mut self) {
        if self.gpu.on && !self.ensure_renderer() {
            self.gpu.on = false;
        }
    }

    pub(crate) fn toggle_gpu_solid(&mut self) {
        if self.gpu.on {
            self.gpu.on = false;
            self.gpu.drop_frame();
            self.say(if self.gpu.has_import() {
                "GPU solid: off (imported model is hidden)"
            } else {
                "GPU solid: off"
            });
        } else if self.ensure_renderer() {
            self.gpu.on = true;
            self.say("GPU solid: on (Shift+G to switch back)");
        } else if self.gpu.failed {
            self.say("GPU solid unavailable: no usable GPU adapter");
        }
    }

    // ───────────────────────── OBJ import ─────────────────────────

    /// File ▸ Import OBJ…: opens the native picker. The answer arrives later and is
    /// collected by `poll_import` from `render()`.
    pub(crate) fn import_obj_dialog(&mut self, cx: &mut App) {
        if self.gpu.pending.is_some() {
            return;
        }
        let mut rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import OBJ or Blender crease JSON".into()),
        });
        self.gpu.pending = Some(Box::new(move || match rx.try_recv() {
            Ok(None) => Pick::Waiting,
            Ok(Some(Ok(Some(paths)))) => Pick::Done(paths.into_iter().next()),
            _ => Pick::Done(None),
        }));
    }

    /// Collect the file picker's answer. Returns true while it is still open so the
    /// caller keeps the frame loop running.
    pub(crate) fn poll_import(&mut self) -> bool {
        let Some(poll) = self.gpu.pending.as_mut() else { return false };
        match poll() {
            Pick::Waiting => true,
            Pick::Done(path) => {
                self.gpu.pending = None;
                if let Some(p) = path {
                    self.import_obj_file(&p);
                }
                false
            }
        }
    }

    pub(crate) fn import_obj_file(&mut self, path: &Path) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "model".into());
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => return self.say(format!("Import failed: {e}")),
        };
        // A `.json` file is a Blender cage export (Z-up, with edge creases); anything else is an OBJ (Y-up).
        let is_json = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
        let parsed = if is_json { parse_crease_json(&text).map_err(|e| e.to_string()) } else { parse_obj(&text).map_err(|e| e.to_string()) };
        let mut mesh = match parsed {
            Ok(m) => m,
            Err(e) => return self.say(format!("Import failed: {e}")),
        };
        if mesh.face_count() == 0 {
            return self.say("Import failed: the OBJ has no faces");
        }
        let tris: usize = mesh.iter_faces().map(|f| f.len().saturating_sub(2)).sum();
        if tris > MAX_IMPORT_TRIS {
            return self.say(format!("Import failed: {tris} triangles is over the {MAX_IMPORT_TRIS} limit"));
        }
        let placed = if is_json { place_on_ground_zup(&mut mesh, IMPORT_EXTENT, IMPORT_CENTER) } else { place_on_ground(&mut mesh, IMPORT_EXTENT, IMPORT_CENTER) };
        if !placed {
            return self.say("Import failed: the model has no size");
        }
        let (verts, faces) = (mesh.point_count(), mesh.face_count());
        self.gpu.imported = Some(Imported { name: name.clone(), mesh });
        self.gpu.imp_gen += 1;
        self.gpu.imp_gpu = None;
        self.gpu.drop_frame();
        if self.view.shading == 0 {
            self.view.shading = 1; // the imported model has no wireframe yet
        }
        if !self.gpu.on {
            self.ensure_renderer();
            self.gpu.on = self.gpu.renderer.is_some();
        }
        if self.gpu.on {
            self.say(format!("Imported {name}: {verts} vertices, {faces} faces"));
        } else {
            self.say(format!("Imported {name}, but showing it needs a GPU adapter"));
        }
    }

    /// File ▸ Edit Imported Model: turns the imported mesh into the editable "Cube" object,
    /// so selecting, moving and sculpting vertices work on it. Undoable.
    pub(crate) fn edit_imported(&mut self) {
        let Some(imp) = &self.gpu.imported else { return self.say("Import an OBJ first") };
        let faces = imp.mesh.face_count();
        if faces > MAX_EDIT_FACES {
            return self.say(format!("Too big to edit: {faces} faces (limit {MAX_EDIT_FACES})"));
        }
        let Some((lo, hi)) = imp.mesh.bounds() else { return self.say("The imported model is empty") };
        let ctr = (lo + hi) * 0.5;
        let cv: Vec<V3> = imp.mesh.positions().iter().map(|p| [p.x - ctr.x, p.y - ctr.y, p.z - ctr.z]).collect();
        let cf: Vec<Vec<usize>> = imp.mesh.iter_faces().map(|f| f.iter().map(|i| *i as usize).collect()).collect();
        let creases: BTreeMap<(usize, usize), f32> = imp.mesh.creases().iter().map(|((a, b), w)| ((*a as usize, *b as usize), *w)).collect();
        let name = imp.name.clone();
        let before = self.snapshot();
        self.ed.checkpoint();
        // Transform, app state and mesh are ONE undo step (`commit_joined` below).
        self.tl.begin(&mut self.proj, "Import model", before);
        // The cube may have been deleted: it gets a new object first (same step).
        self.live_add(self.mesh_slot);
        self.live_xf(self.mesh_slot, Some([ctr.x, ctr.y, ctr.z]), Some([0.0; 3]), Some([1.0; 3]));
        self.live_show(1);
        self.sel = Some(self.mesh_slot);
        self.edit = false;
        self.modal = None;
        self.ed.select = Selection::none(cv.len());
        self.ed.mesh.pos = cv;
        self.ed.mesh.faces = cf;
        self.ed.mesh.creases = creases;
        self.ed.mesh.loose.clear();
        if let Err(e) = self.tl.commit_joined(&mut self.ed, &mut self.proj, "Import model") {
            self.say(format!("Import model: {e}"));
        }
        self.gpu.imported = None;
        self.gpu.imp_gpu = None;
        self.gpu.drop_frame();
        self.say(format!("{name} is now the editable object (Ctrl Z restores the cube)"));
    }

    pub(crate) fn clear_import(&mut self) {
        if self.gpu.imported.take().is_some() {
            self.gpu.imp_gpu = None;
            self.gpu.drop_frame();
            self.say("Imported model cleared");
        } else {
            self.say("No imported model");
        }
    }

    /// Takes the finished background fit if there is one. Returns true when the exact surface replaced the preview.
    fn poll_exact_fit(&mut self, gk: &[u32]) -> bool {
        let Some(job) = &self.gpu.exact_job else { return false };
        let done = match job.rx.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                // The worker died: keep this cage's preview instead of retrying forever.
                self.gpu.patch_exact_done |= job.key == gk;
                self.gpu.exact_job = None;
                return false;
            }
        };
        let key = job.key.clone();
        self.gpu.exact_job = None;
        if key != gk {
            return false; // the cage moved on while the fit ran
        }
        let (cage, ctrl) = done;
        self.gpu.patch_exact_done = true;
        self.gpu.pick = ctrl.as_ref().and_then(|c| PatchPick::new(&cage, c.clone())).map(|p| (key.clone(), p));
        let Some(patch) = self.gpu.patch.as_ref() else { return false };
        match patch.upload_exact(&cage, ctrl) {
            Ok(g) => {
                self.gpu.patch_gpu = Some((key, g));
                // A new GPU cage holds no tiles yet (the key alone cannot tell: a cage moved back to an earlier shape has its key).
                self.gpu.disp_applied = None;
                true
            }
            Err(_) => false,
        }
    }

    /// Starts the exact limit-patch fit of the current cage on a worker thread.
    fn start_exact_fit(&mut self, gk: &[u32], world: &[Vec3]) {
        let Some(cage) = make_cage(&self.ed.mesh.faces, world, &self.ed.mesh.creases, 100) else {
            self.gpu.patch_exact_done = true;
            return;
        };
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let ctrl = exact_fit(&cage);
            let _ = tx.send((cage, ctrl));
        });
        self.gpu.exact_job = Some(ExactJob { key: gk.to_vec(), rx });
    }

    // ───────────────────────── GPU solid ─────────────────────────

    /// Whether the GPU image is being drawn (the solid shading of the viewport).
    pub(crate) fn gpu_solid_active(&self) -> bool {
        self.gpu.on && self.gpu.frame.is_some() && !self.wire_only()
    }

    /// Wire shading with X-ray on: only the wire, see-through. Wire shading without X-ray is like Blender's
    /// (#108): the shaded surface with the wire on top and the back edges hidden.
    pub(crate) fn wire_only(&self) -> bool {
        self.view.shading == 0 && self.view.xray
    }

    /// The last picture holds the GPU wire, points and picked edges: the CPU draws none of them (`draw_edit`).
    pub(crate) fn gpu_marks(&self) -> bool {
        self.gpu.wire_on && self.gpu_wire_wanted()
    }

    /// Draw the edit edges, vertex points and picked edges with the GPU (`forge_render::GpuWire`, depth-tested by the
    /// GPU) instead of cutting them against the CPU depth buffer: Scene > Patches > GPU Edit Wire, Edit Mode in a
    /// solid / material view.
    pub(crate) fn gpu_wire_wanted(&self) -> bool {
        self.gpu_overlay_setting() && self.gpu.on && !self.wire_only() && !self.gpu.patch_on && self.editing() && self.view.overlays && self.visible(self.mesh_slot)
    }

    /// Object Mode in solid / material view with GPU Edit Wire on: the selected objects' orange outline is drawn by the GPU
    /// (thick depth-tested segments of the silhouette edges, `Renderer::upload_outline`) instead of being cut against the CPU
    /// depth fill. Same conditions as the CPU outline in `draw_cube`.
    pub(crate) fn gpu_outline_wanted(&self) -> bool {
        self.gpu_overlay_setting()
            && self.gpu.on
            && !self.gpu.patch_on
            && !self.editing()
            && self.view.overlays
            && self.view.shading != 0
            && !self.view.xray
            && !self.wire_only()
            && (!self.sculpt || self.gv("sculpt_outline", 0.0) > 0.5)
    }

    /// The last picture holds the GPU outline: the CPU draws none of it.
    pub(crate) fn gpu_outline_drawn(&self) -> bool {
        self.gpu.outline_on && self.gpu_outline_wanted()
    }

    /// The silhouette segments (pairs of world points) of every selected visible mesh as seen from `pr`.
    fn outline_world_segments(&self, pr: &Proj) -> Vec<([f32; 3], [f32; 3])> {
        let mut out = vec![];
        let mut add = |verts: &[V3], faces: &[Vec<usize>], fk: Option<u64>| {
            for (a, b) in super::occlude::silhouette_edge_list(pr, verts, faces, fk) {
                if let (Some(p), Some(q)) = (verts.get(a), verts.get(b)) {
                    out.push((*p, *q));
                }
            }
        };
        for i in self.sel_slots() {
            if i == self.mesh_slot {
                if self.visible(i) && !self.ed.mesh.pos.is_empty() {
                    let verts = self.cube_world(&self.ed.mesh.pos);
                    add(&verts, &self.ed.mesh.faces, Some(self.edit_mesh_fp().1));
                }
            } else if self.is_mesh(i) {
                if let Some(wm) = self.world_mesh(i) {
                    add(&wm.verts, &wm.faces, None);
                }
            }
        }
        out
    }

    /// Where the edit object's transform sends the origin and the three unit points (an affine map is fixed by them).
    fn cube_unit_points(&self) -> [V3; 4] {
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|p| self.cube_t(p))
    }

    /// The edit mesh as the GPU holds it, only while it is the mesh as it is NOW (same points and faces, same object
    /// transform): picking runs between frames and must never read a picture of an older mesh.
    pub(crate) fn gpu_edit_mesh(&self) -> Option<&GpuMesh> {
        let (fp, xf) = self.gpu.cube_for?;
        let (_, _, mesh) = self.gpu.cube_gpu.as_ref()?;
        (fp == self.edit_mesh_fp() && xf == self.cube_unit_points()).then_some(mesh)
    }

    /// The edited mesh's points in world space for the GPU (empty when the mesh is hidden).
    fn gpu_world(&self, cube_vis: bool) -> Vec<Vec3> {
        if cube_vis {
            self.cube_world(&self.ed.mesh.pos).into_iter().map(|a| Vec3::new(a[0], a[1], a[2])).collect()
        } else {
            vec![]
        }
    }

    /// Re-render the solid for this frame if anything it depends on changed.
    pub(crate) fn update_gpu_solid(&mut self, area: R4) {
        self.adapt_resolution(area);
        self.update_gpu_solid_at_scale(area);
        // A lowered resolution needs frames until the view rests and the sharp one is drawn.
        if self.gpu.adapt < 1.0 {
            self.gpu.settling = true;
        }
    }

    /// Dynamic resolution (the part of a frame that grows with the image: the GPU read-back, the byte swap, the upload
    /// and the paint). While the view moves and frames come at a steady pace but too slowly for 60 Hz (a frame between
    /// 24 and 80 ms apart), the image is rendered smaller (down to 0.5x) in small steps; when frames are fast it grows
    /// back, and once nothing has moved for 150 ms it is full size again. Heavy meshes (frames 80 ms or more apart) are
    /// slow for other reasons and keep full resolution. `dynres` = 0 in the view settings turns it off.
    fn adapt_resolution(&mut self, area: R4) {
        let now = Instant::now();
        let dt = now.duration_since(self.gpu.adapt_at).as_secs_f32() * 1e3;
        self.gpu.adapt_at = now;
        if self.gv("dynres", 1.0) < 0.5 {
            self.gpu.adapt = 1.0;
            return;
        }
        let pr = self.proj(area);
        let mut h = forge_geometry::fast::Fp::new();
        h.v3(pr.e).v3(pr.b.r).v3(pr.b.u).v3(pr.b.f).f32(pr.fp).f32(pr.cx).f32(pr.cy).f32(pr.dist).bool(pr.ortho);
        let (pk, fk) = self.edit_mesh_fp();
        h.u64(pk).u64(fk);
        let sig = h.finish();
        if sig != self.gpu.adapt_sig {
            self.gpu.adapt_sig = sig;
            self.gpu.moved_at = now;
            if dt > 80.0 {
                // First frame of a movement: nothing to learn from the gap.
            } else if dt > 24.0 {
                self.gpu.adapt = (self.gpu.adapt * 0.9).max(0.5);
            } else if dt < 19.0 {
                self.gpu.adapt = (self.gpu.adapt * 1.04).min(1.0);
            }
        } else if self.gpu.adapt < 1.0 && now.duration_since(self.gpu.moved_at).as_millis() >= 150 {
            self.gpu.adapt = 1.0;
        }
    }

    fn update_gpu_solid_at_scale(&mut self, area: R4) {
        let _s = super::bench::span("gpu_solid");
        self.gpu.settling = false;
        let cube_vis = self.visible(self.mesh_slot);
        // The other mesh objects of the scene, read from the document .
        // A Join modifier that shows its result: the base and its targets are not drawn, the joined mesh is (`join_view`).
        let jv = self.join_view();
        let hidden: Vec<usize> = jv.map(|i| self.join_slots(i)).unwrap_or_default();
        let others: Vec<(usize, ObjectId, Vec<u32>)> = self.others().into_iter().filter(|i| !hidden.contains(i)).filter_map(|i| self.gpu_geometry(i).map(|(id, key)| (i, id, key))).collect();
        if !self.gpu.on || self.wire_only() || (!cube_vis && !self.gpu.has_import() && others.is_empty()) || area[2] < 2.0 || area[3] < 2.0 {
            if self.gpu.frame.is_some() {
                self.gpu.drop_frame();
            }
            return;
        }
        let pr = self.proj(area);

        let mut s = (self.gpu.scale.clamp(0.5, 2.0) * self.gpu.adapt).clamp(0.4, 2.0);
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
        // The world points of the edited mesh are built only where they are used (an exact fit, a patch rebuild, an
        // upload): a frame whose key did not change used to build all of them (a 1M point Vec<Vec3>) just to throw them away.
        let have_world = cube_vis && !self.ed.mesh.pos.is_empty();

        // Look: the same brightness ranges as the CPU shading modes, plus a mild hemisphere
        // term so faces turned away from the light stay readable.
        let mc = [self.gv("mr", 1.0), self.gv("mg", 0.62), self.gv("mb", 0.4)];
        let patch_px = self.gv("patch_px", 3.0).clamp(1.0, 8.0);
        let patch_heat = self.gv("patch_heat", 0.0) > 0.5;
        // Multiresolution (Properties > Modifiers): its Preview level is the surface depth, its creases switch can mute creases.
        let mr = self.multires_level();
        let mr_no_creases = mr.is_some() && !self.multires_creases();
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

        // Geometry key (cube corners) and image key (everything that changes the picture).
        // The key is a 64-bit hash (two u32) instead of a copy of every coordinate: no allocation, and the keys
        // compared every frame are a few numbers long. The object transform is affine, so where it sends the origin
        // and the three unit points fixes the world points given the cage's own.
        let t_key = Instant::now();
        let mut gh = forge_geometry::fast::Fp::new();
        let mut faces_key = 0;
        if cube_vis {
            let (pk, fk) = self.edit_mesh_fp();
            faces_key = fk;
            gh.u64(pk);
            for p in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
                gh.v3(self.cube_t(p));
            }
            if !mr_no_creases {
                for ((a, b), w) in &self.ed.mesh.creases {
                    gh.usize(*a).usize(*b).f32(*w);
                }
            }
            gh.bool(mr_no_creases);
            // Topology changes (extrude, inset, bevel, loop cut) rebuild the cage even when no corner moved.
            gh.u64(fk);
        }
        let gkh = gh.finish();
        let gk: Vec<u32> = vec![gkh as u32, (gkh >> 32) as u32, cube_vis as u32];
        self.ovc.prof.gpu_key_ms.ema(t_key.elapsed().as_secs_f32() * 1e3);
        let use_patch = (self.gpu.patch_on || mr.is_some())
            && self.gpu.patch.is_some()
            && cube_vis
            && !pr.ortho
            && !self.view.xray
            && !self.gpu.has_import()
            && jv.is_none()
            && others.is_empty(); // the patch surface draws one mesh; with more in the scene the plain solid shows them all
        let wire_on = self.gpu_wire_wanted() && !use_patch;
        let wire_key = {
            let mut wh = forge_geometry::fast::Fp::new();
            wh.u64(faces_key).usize(self.ed.mesh.loose.len());
            for (a, c) in &self.ed.mesh.loose {
                wh.usize(*a).usize(*c);
            }
            wh.finish()
        };
        let sel_key = if wire_on { self.selection_key() } else { 0 };
        let mut k: Vec<u32> = vec![w, h, s.to_bits(), self.view.shading as u32, self.view.xray as u32, pr.ortho as u32, self.gpu.imp_gen, use_patch as u32, patch_px.to_bits(), patch_heat as u32, mr.unwrap_or(0), wire_on as u32, sel_key as u32, (sel_key >> 32) as u32];
        for f in [
            pr.fp, pr.cx - area[0], pr.cy - area[1], pr.dist, mc[0], mc[1], mc[2],
            pr.e[0], pr.e[1], pr.e[2], pr.b.r[0], pr.b.r[1], pr.b.r[2],
            pr.b.u[0], pr.b.u[1], pr.b.u[2], pr.b.f[0], pr.b.f[1], pr.b.f[2],
        ] {
            k.push(f.to_bits());
        }
        // The GPU outline of the selected objects: on / off and which objects are selected (the view and the geometry are above).
        let outline_wanted = self.gpu_outline_wanted() && !use_patch;
        k.push(outline_wanted as u32);
        if outline_wanted {
            k.extend(self.sel_slots().iter().map(|i| *i as u32));
        }
        k.extend_from_slice(&gk);
        for (_, id, key) in &others {
            k.push(id.0 as u32);
            k.extend_from_slice(key);
        }
        self.gpu.area = area;
        // A quick preview is on screen and the cage has been still long enough: build the exact surface now.
        let same_cage = self.gpu.patch_gpu.as_ref().is_some_and(|(key, _)| key == &gk);
        let preview_pending = use_patch && self.gpu.patch_fast && !self.gpu.patch_exact_done && same_cage;
        let rested = preview_pending && self.gpu.patch_edit_at.elapsed() >= PATCH_REST;
        // The exact surface that replaces a preview is fitted on a worker thread (the UI never stalls): start the
        // fit once the cage rests, and swap the result in when it is done.
        let mut landed = false;
        if use_patch {
            landed = self.poll_exact_fit(&gk);
            if rested && !landed && self.gpu.exact_job.as_ref().is_none_or(|j| j.key != gk) {
                let world = self.gpu_world(cube_vis);
                self.start_exact_fit(&gk, &world);
            }
        }
        if self.gpu.frame.is_some() && self.gpu.key == k && !landed {
            // Keep the frame loop alive until the exact surface is in.
            self.gpu.settling = preview_pending;
            return;
        }

        if use_patch {
            let t0 = Instant::now();
            let geometry_changed = !same_cage;
            if geometry_changed {
                self.gpu.patch_edit_at = Instant::now();
            }
            // A cage that is changing while one is already shown (dragging in Edit Mode) gets the quick preview.
            let live = geometry_changed && self.gpu.patch_fast && (self.gpu.patch_gpu.is_some() || self.ed.mesh.faces.len() > PREVIEW_FIRST_FACES);
            let rebuild = geometry_changed;
            let world = if rebuild { self.gpu_world(cube_vis) } else { vec![] };
            let Some(patch) = self.gpu.patch.as_mut() else { return };
            if rebuild {
                // A tiny cage (a cube is 6 quads) is refined first: the limit surface is the same, but each
                // bicubic patch then covers less of the singular corner area, so the fit is closer and the
                // normal jumps across patch edges stay under about half a degree.
                // The quick preview skips that refinement and the exact limit-patch fit, which is what made dragging slow.
                let no_creases = BTreeMap::new();
                let cage = make_cage(&self.ed.mesh.faces, &world, if mr_no_creases { &no_creases } else { &self.ed.mesh.creases }, if live { 24 } else { 100 });
                let old = self.gpu.patch_gpu.take().map(|(_, g)| g);
                // The exact fit is done here (as `upload` would), so its patches can be kept for sculpting.
                let mut pick = None;
                let up = cage.and_then(|c| {
                    if live {
                        patch.upload_preview(&c, old)
                    } else {
                        let ctrl = exact_fit(&c);
                        pick = ctrl.as_ref().and_then(|k| PatchPick::new(&c, k.clone()));
                        patch.upload_exact(&c, ctrl)
                    }
                    .ok()
                });
                self.gpu.pick = pick.map(|p| (gk.clone(), p));
                match up {
                    Some(g) => {
                        self.gpu.patch_gpu = Some((gk, g));
                        // A new GPU cage holds no tiles yet (the key alone cannot tell: a cage moved back to an earlier shape has its key).
                        self.gpu.disp_applied = None;
                        self.gpu.patch_exact_done = !live;
                    }
                    None => {
                        self.gpu.patch_gpu = None;
                        self.gpu.patch_exact_done = true;
                        return;
                    }
                }
            }
            // Multires sculpt tiles. A different topology means the patch ids mean something else: drop them. Tiles go to
            // the GPU cage when it is the exact one and the Multiresolution modifier is shown, and again whenever the
            // GPU cage was rebuilt or the store changed.
            if faces_key != self.gpu.disp_topo {
                self.gpu.disp.clear();
                self.gpu.disp_undo.clear();
                self.gpu.disp_redo.clear();
                self.gpu.disp_topo = faces_key;
                self.gpu.disp_gen += 1;
            }
            let Some((cage_key, cage_gpu)) = self.gpu.patch_gpu.as_mut() else { return };
            let mut tile_note = String::new();
            if self.gpu.patch_exact_done && self.gpu.pick.as_ref().is_some_and(|(pk, _)| pk == cage_key) {
                let want = (cage_key.clone(), self.gpu.disp_gen, mr.is_some());
                if self.gpu.disp_applied.as_ref() != Some(&want) {
                    // Same GPU cage with the tiles shown, only the store changed (a dab, an undo): rewrite just the
                    // patches that changed. Anything else (a new cage, Multires shown / hidden, no room for new
                    // patches) uploads every tile again.
                    let same_cage = self.gpu.disp_applied.as_ref().is_some_and(|(k, _, shown)| k == cage_key && *shown && mr.is_some());
                    let _s = super::bench::span("disp_upload");
                    let in_place = same_cage && {
                        let changes = self.gpu.disp.take_changes();
                        match patch.update_displacement(cage_gpu, &changes) {
                            Ok(done) => done,
                            Err(e) => {
                                tile_note = format!("  (tiles refused: {e:?})");
                                false
                            }
                        }
                    };
                    if !in_place {
                        let tiles = if mr.is_some() { self.gpu.disp.uploads() } else { vec![] };
                        if let Err(e) = patch.set_displacement(cage_gpu, &tiles) {
                            tile_note = format!("  (tiles refused: {e:?})");
                        }
                        self.gpu.disp.take_dirty();
                    }
                    self.gpu.disp_applied = Some(want);
                }
            }
            let cage_gpu = &*cage_gpu;
            if mr.is_some() && !self.gpu.disp.is_empty() && tile_note.is_empty() {
                tile_note = format!("  {} sculpt tiles", self.gpu.disp.len());
            }
            let camera = PatchProjection::from_screen(
                view.eye, view.right, view.up, view.forward, view.focal_px, view.center_px, w as f32, h as f32, NR,
            )
            .with_focus_dist(view.dist);
            // Hi-Z compares against the previous frame's depth, which is stale once the cage changed.
            // SDiv n of the cage: the tiles make up what the (possibly pre-refined) GPU cage lacks, so SDiv means the same thing for every cage.
            let lmax = mr.map(|n| sage_patch::multires::lmax_for(&self.ed.mesh.faces, cage_gpu.patch_count() as usize, n));
            let params = PatchParams { occlusion: !rebuild && !landed, lmax: lmax.unwrap_or(5), auto_lmax: mr.is_none(), target_px: patch_px, shading: patch_heat as u32, base_color: params.base_color, background: [0.0; 4], ..Default::default() };
            let patch_count = cage_gpu.patch_count() as f64;
            let f = patch.render_with(cage_gpu, &camera, &params, w, h);
            // The budget controller moves the LOD scale between frames; a still camera would
            // otherwise freeze on its first, possibly far over-budget, frame.
            let converging = patch.lod_scale() != f.stats.lod_scale;
            self.gpu.patch_info = format!("{} quads  L{}  LOD x{:.1}{}{}", f.stats.drawn_quads as u64, f.stats.lmax, f.stats.lod_scale, if self.gpu.patch_exact_done { "" } else { "  (preview)" }, tile_note);
            // Polygons (quads): what was drawn this frame, and what the surface holds at its deepest level.
            self.gpu.patch_polys = Some((f.stats.drawn_quads, patch_count * 4f64.powi(f.stats.lmax as i32)));
            let mut pixels = f.rgba;
            forge_geometry::fast::swap_rb(&mut pixels);
            let Some(buf) = RgbaImage::from_raw(w, h, pixels) else { return };
            let img = Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(buf)]));
            let ms = t0.elapsed().as_secs_f32() * 1e3;
            self.gpu.ms = if self.gpu.ms == 0.0 { ms } else { self.gpu.ms * 0.8 + ms * 0.2 };
            self.gpu.size = (w, h);
            if let Some(old) = self.gpu.frame.replace(img) {
                self.gpu.retired.push(old);
            }
            if converging && self.gpu.settle_frames < 40 {
                self.gpu.settle_frames += 1;
                self.gpu.settling = true;
                self.gpu.key.clear();
            } else {
                self.gpu.settle_frames = 0;
                // A preview is on screen: keep frames coming so the exact surface follows once the cage rests.
                self.gpu.settling = !self.gpu.patch_exact_done;
                self.gpu.key = k;
            }
            self.gpu.wire_on = false;
            self.gpu.patch_drawn = true;
            return;
        }
        self.gpu.settling = false;
        self.gpu.patch_drawn = false;

        let Some(renderer) = self.gpu.renderer.as_ref() else { return };
        let t0 = Instant::now();

        // Upload only what changed: the tiny cube whenever it moves, the import once.
        let span_up = super::bench::span("gpu_upload");
        if have_world && self.gpu.cube_gpu.as_ref().map(|c| c.0 != gk).unwrap_or(true) {
            let world = self.cube_world(&self.ed.mesh.pos);
            let faces = &self.ed.mesh.faces;
            // Same faces, moved points (a sculpt stroke, a drag, a transform): rewrite the vertices in place.
            // `render` borrows `self.gpu.renderer`, so the slot is borrowed on its own.
            let mut moved = false;
            if let Some((key, fk, mesh)) = self.gpu.cube_gpu.as_mut() {
                if *fk == faces_key && renderer.update_points(mesh, &world, faces) {
                    key.clone_from(&gk);
                    moved = true;
                }
            }
            if !moved {
                self.gpu.cube_gpu = Some((gk.clone(), faces_key, renderer.upload_faces(&world, faces)));
            }
        }
        if have_world && self.gpu.cube_gpu.as_ref().is_some_and(|c| c.0 == gk) {
            let v = (self.edit_mesh_fp(), self.cube_unit_points());
            self.gpu.cube_for = Some(v);
        }
        if let Some(imp) = &self.gpu.imported {
            if self.gpu.imp_gpu.as_ref().map(|(g, _)| *g != self.gpu.imp_gen).unwrap_or(true) {
                self.gpu.imp_gpu = Some((self.gpu.imp_gen, renderer.upload(&imp.mesh)));
            }
        }
        // The other meshes: upload what changed, forget what left the scene.
        self.gpu.others_gpu.retain(|id, _| others.iter().any(|o| o.1 == *id));
        for (slot, id, key) in others {
            if self.gpu.others_gpu.get(&id).is_some_and(|(old, _)| *old == key) {
                continue;
            }
            let Some((verts, polys)) = self.gpu_geometry_data(slot) else { continue };
            let refs: Vec<&[u32]> = polys.iter().map(|p| p.as_slice()).collect();
            if let Ok(m) = Mesh::from_polygons(verts, &refs) {
                self.gpu.others_gpu.insert(id, (key, renderer.upload(&m)));
            }
        }
        // The Join result: worked out again only when the base, a target or a setting changed.
        match jv {
            Some(i) => {
                let mut jk = gk.clone();
                for s in &hidden {
                    if let Some((_, k)) = self.gpu_geometry(*s) {
                        jk.extend(k);
                    }
                }
                if let Some(m) = self.mods.get(i) {
                    jk.extend([i as u32, m.mode as u32, m.weld as u32, m.bevel as u32, m.segs as u32]);
                }
                if self.gpu.join_gpu.as_ref().is_none_or(|(old, _)| *old != jk) {
                    let mesh = self.join_eval(i).ok().and_then(|j| {
                        let verts: Vec<Vec3> = self.cube_world(&j.pos).into_iter().map(Vec3::from).collect();
                        let polys: Vec<Vec<u32>> = j.faces.iter().map(|f| f.iter().map(|k| *k as u32).collect()).collect();
                        let refs: Vec<&[u32]> = polys.iter().map(|p| p.as_slice()).collect();
                        Mesh::from_polygons(verts, &refs).ok()
                    });
                    self.gpu.join_gpu = mesh.map(|m| (jk, renderer.upload(&m)));
                }
            }
            None => self.gpu.join_gpu = None,
        }
        // The GPU wire: the unique edges of the edit mesh as line indices over its points, written again when only the
        // points moved (same faces and loose edges), dropped when the setting is off.
        if wire_on && have_world {
            let up_to_date = self.gpu.wire_gpu.as_ref().is_some_and(|w| w.0 == wire_key && w.1 == gk);
            if !up_to_date {
                let world = self.cube_world(&self.ed.mesh.pos);
                let mut ok = false;
                if let Some((k0, gk0, w)) = self.gpu.wire_gpu.as_mut() {
                    if *k0 == wire_key && renderer.update_wire_points(w, &world) {
                        gk0.clone_from(&gk);
                        ok = true;
                    }
                }
                if !ok {
                    let n = world.len();
                    let face_edges = forge_geometry::edit_visibility::unique_face_edges_cached(&self.ed.mesh.faces, faces_key);
                    let mut edges: Vec<(u32, u32)> = face_edges.iter().copied().filter(|(a, c)| (*a as usize) < n && (*c as usize) < n).collect();
                    edges.extend(self.ed.mesh.loose.iter().filter(|(a, c)| *a < n && *c < n).map(|(a, c)| (*a as u32, *c as u32)));
                    self.gpu.wire_gpu = renderer.upload_wire(&world, &edges).map(|w| (wire_key, gk.clone(), w));
                    self.gpu.wire_marks = None;
                    self.gpu.wire_dots = 0;
                }
            }
            // Points (vertex mode only, like the CPU overlay; above DENSE_POINTS only the picked ones) and the picked
            // edges, written again only when the selection changed.
            if self.gpu.wire_marks != Some(sel_key) {
                if let Some((_, _, wg)) = self.gpu.wire_gpu.as_mut() {
                    let sel = &self.ed.select;
                    let n = self.ed.mesh.pos.len();
                    let mut flags = vec![0u32; n];
                    if self.ed.mode == SelectMode::Vertex {
                        let dense = n > DENSE_POINTS;
                        for (i, f) in flags.iter_mut().enumerate() {
                            *f = if sel.verts.get(i).copied().unwrap_or(false) { 2 } else if dense { 0 } else { 1 };
                        }
                    }
                    let picked: Vec<(u32, u32)> = sel.edges.iter().map(|(a, c)| (*a as u32, *c as u32)).collect();
                    // The tint of the picked faces (face mode): each face as a fan, like the solid.
                    let mut tris: Vec<u32> = vec![];
                    if self.ed.mode == SelectMode::Face {
                        for i in &sel.faces {
                            let Some(f) = self.ed.mesh.faces.get(*i) else { continue };
                            for k in 1..f.len().saturating_sub(1) {
                                tris.extend_from_slice(&[f[0] as u32, f[k] as u32, f[k + 1] as u32]);
                            }
                        }
                    }
                    if renderer.set_point_flags(wg, &flags) {
                        renderer.set_picked_edges(wg, &picked);
                        renderer.set_tint_triangles(wg, &tris);
                        self.gpu.wire_marks = Some(sel_key);
                    }
                }
            }
            // X-ray face dots (face mode only, like the CPU overlay): a fixed point on every face, worked out in the face's
            // own plane (`interior_point_3d`), so they do not depend on the view. Written again when the selection or the
            // geometry changed, cleared when the mode or X-ray leaves them.
            let want_dots = self.ed.mode == SelectMode::Face && self.view.xray;
            let dots_key = if want_dots { (sel_key ^ gkh.rotate_left(17) ^ 0x9e37_79b9_7f4a_7c15) | 1 } else { 0 };
            if self.gpu.wire_dots != dots_key && self.gpu.wire_gpu.is_some() {
                // Worked out before the wire is borrowed (`cube_world` borrows the whole app).
                let (pos, flags) = if want_dots { self.face_dot_points() } else { (vec![], vec![]) };
                if let Some((_, _, wg)) = self.gpu.wire_gpu.as_mut() {
                    renderer.set_face_dots(wg, &pos, &flags);
                    self.gpu.wire_dots = dots_key;
                }
            }
        } else {
            self.gpu.wire_gpu = None;
            self.gpu.wire_marks = None;
            self.gpu.wire_dots = 0;
        }
        drop(span_up);
        let mut meshes: Vec<&GpuMesh> = vec![];
        // With a Join result on screen it replaces the base (a result that could not be worked out leaves the base drawn).
        let joined = self.gpu.join_gpu.as_ref().map(|j| &j.1);
        if let Some(m) = joined {
            meshes.push(m);
        } else if cube_vis {
            if let Some((_, _, m)) = &self.gpu.cube_gpu {
                meshes.push(m);
            }
        }
        if let Some((_, m)) = &self.gpu.imp_gpu {
            meshes.push(m);
        }
        meshes.extend(self.gpu.others_gpu.values().map(|(_, m)| m));

        let span_draw = super::bench::span("gpu_draw_readback");
        let wire = if wire_on { self.gpu.wire_gpu.as_ref().map(|w| &w.2) } else { None };
        let mut pixels = match wire {
            // The CPU wire colour: 0x0a0a0a on the shaded surface.
            Some(wg) => {
                let rgb = |c: u32| [(c >> 16) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, 1.0];
                let style = WireStyle { edge: rgb(0x0a0a0a), picked_edge: rgb(0xffa028), point: rgb(0x101010), picked_point: rgb(0xffa028), tint: { let mut t = rgb(0xffa028); t[3] = 0.28; t }, point_px: 6.5 * s, face_dot_px: 4.6 * s, ..Default::default() };
                renderer.render_view_overlay(&meshes, &[wg], &style, &view, &params, w, h)
            }
            None if outline_wanted => {
                let rgb = |c: u32| [(c >> 16) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, 1.0];
                // The CPU outline is 2 UI units wide, orange 0xffa028.
                let style = WireStyle { outline: rgb(0xffa028), outline_px: 2.0 * s, ..Default::default() };
                // CPU work (silhouette search over the whole mesh, then a buffer upload): timed apart so the report does not count it as GPU.
                let span_ol = super::bench::span("outline_gpu_prep");
                let segs = self.outline_world_segments(&pr);
                let outline = renderer.upload_outline(&segs);
                drop(span_ol);
                let outs: Vec<&GpuOutline> = outline.iter().collect();
                renderer.render_view_outline(&meshes, &[], &outs, &style, &view, &params, w, h)
            }
            None => renderer.render_view_uploaded(&meshes, &view, &params, w, h),
        };
        let wire_drawn = wire.is_some();
        drop(span_draw);
        let _span_img = super::bench::span("gpu_image");
        // gpui wants premultiplied BGRA; the renderer outputs premultiplied RGBA.
        forge_geometry::fast::swap_rb(&mut pixels);
        let Some(buf) = RgbaImage::from_raw(w, h, pixels) else { return };
        let img = Arc::new(RenderImage::new(smallvec::smallvec![Frame::new(buf)]));
        let ms = t0.elapsed().as_secs_f32() * 1e3;
        self.gpu.ms = if self.gpu.ms == 0.0 { ms } else { self.gpu.ms * 0.8 + ms * 0.2 };
        self.gpu.size = (w, h);
        if let Some(old) = self.gpu.frame.replace(img) {
            self.gpu.retired.push(old);
        }
        self.gpu.wire_on = wire_drawn;
        self.gpu.outline_on = outline_wanted && !wire_drawn;
        self.gpu.key = k;
    }
}

impl Blender {
    /// The X-ray face dots for the GPU wire: a world-space point on every face (above `DENSE_POINTS` faces only the picked
    /// ones) and a flag per dot, 1 = dot, 2 = picked. Same spot as the CPU dots (`EditOverlay::face_dots`).
    fn face_dot_points(&self) -> (Vec<V3>, Vec<u32>) {
        let world = self.cube_world(&self.ed.mesh.pos);
        let sel = &self.ed.select;
        let dense = self.ed.mesh.faces.len() > DENSE_POINTS;
        let mut pos: Vec<V3> = Vec::with_capacity(self.ed.mesh.faces.len());
        let mut flags: Vec<u32> = Vec::with_capacity(self.ed.mesh.faces.len());
        let mut p: Vec<V3> = Vec::with_capacity(8);
        for (i, f) in self.ed.mesh.faces.iter().enumerate() {
            let picked = sel.faces.contains(&i);
            if dense && !picked {
                continue;
            }
            p.clear();
            p.extend(f.iter().filter_map(|k| world.get(*k).copied()));
            if p.len() != f.len() || p.is_empty() {
                continue;
            }
            let on_face = forge_geometry::polygon2d::interior_point_3d(&p).unwrap_or_else(|| mul(p.iter().fold([0.0_f32; 3], |a, q| add(a, *q)), 1.0 / p.len() as f32));
            pos.push(on_face);
            flags.push(if picked { 2 } else { 1 });
        }
        (pos, flags)
    }
}

impl Blender {
    /// Polygon counts for the viewport stats, written short (`1.5 million`, `3 trillion`).
    pub(crate) fn polygon_stats(&self) -> String {
        let cage = if self.visible(self.mesh_slot) { self.ed.mesh.faces.len() } else { 0 };
        let imported = self.gpu.imported.as_ref().map(|i| i.mesh.face_count()).unwrap_or(0);
        let rest: usize = self.others().into_iter().map(|i| self.world_face_count(i)).sum();
        let mut t = format!("Polygons  {}", short_count((cage + imported + rest) as f64));
        if self.gpu.patch_on {
            if let Some((drawn, full)) = self.gpu.patch_polys {
                t.push_str(&format!("  |  Patch drawn {}  |  full detail {}", short_count(drawn), short_count(full)));
            }
        }
        t
    }

    /// Shift+E in Edit Mode: marks every selected edge as fully sharp, or clears
    /// them when they all already are. Undoable.
    pub(crate) fn toggle_crease(&mut self) {
        let edges: Vec<(usize, usize)> = self.ed.select.edges.iter().copied().collect();
        if edges.is_empty() {
            return self.say("Crease: select at least one edge first");
        }
        let all_sharp = edges.iter().all(|e| self.ed.mesh.creases.get(e).is_some_and(|w| *w >= 1.0));
        self.ed.checkpoint();
        self.ed.mesh.set_crease(&edges, if all_sharp { 0.0 } else { 1.0 });
        self.commit_edit("Crease", None);
        self.gpu.drop_frame();
        let n = edges.len();
        self.say(if all_sharp { format!("Crease cleared on {n} edge(s)") } else { format!("Crease set on {n} edge(s)") });
    }

    /// Ctrl E / Ctrl Shift E (also Edit menu): step the crease of the selected edges by `delta`
    /// (+0.1 / -0.1, clamped 0..=1) as one undo step, and say the value they now have (or that the
    /// selected edges differ, in which case each moved by the step from its own value).
    pub(crate) fn adjust_crease(&mut self, delta: f32) {
        if !self.edit {
            return self.say("Crease works in Edit Mode");
        }
        if self.modal.is_some() {
            return;
        }
        let edges: Vec<(usize, usize)> = self.ed.select.edges.iter().copied().collect();
        if edges.is_empty() {
            return self.say("Crease: select at least one edge first");
        }
        // The selection is the same before and after, so the checkpoint can follow the change; this
        // way a no-op leaves no dangling checkpoint behind.
        let before = self.ed.mesh.clone();
        if self.ed.mesh.adjust_crease(&edges, delta) == 0 {
            return self.say("Crease unchanged (already at the limit)");
        }
        let after = std::mem::replace(&mut self.ed.mesh, before);
        self.ed.checkpoint();
        self.ed.mesh = after;
        self.commit_edit("Crease", None);
        self.gpu.drop_frame();
        match self.ed.mesh.crease_of(&edges) {
            Some(v) => self.say(format!("Crease {:.1} on {} edge(s)", v, edges.len())),
            None => self.say(format!("Crease stepped on {} edge(s) (values differ)", edges.len())),
        }
    }
}

/// The patch cage of the editable object. `refine` makes tiny cages finer (see the call site).
fn make_cage(cf: &[Vec<usize>], world: &[Vec3], cc: &BTreeMap<(usize, usize), f32>, refine: usize) -> Option<Cage> {
    let polys: Vec<Vec<u32>> = cf.iter().map(|f| f.iter().map(|i| *i as u32).collect()).collect();
    let refs: Vec<&[u32]> = polys.iter().map(|p| p.as_slice()).collect();
    let mesh = with_creases(Mesh::from_polygons(world.to_vec(), &refs).ok()?, cc);
    let cage = Cage::from_mesh(&mesh).ok()?.refine_to(refine).ok()?;
    Some(cage)
}

/// Copies an object's creases onto a freshly built mesh (the mesh is rebuilt from the display-list
/// faces, which carry no crease data of their own).
fn with_creases(mut m: Mesh, cc: &BTreeMap<(usize, usize), f32>) -> Mesh {
    for ((a, b), w) in cc {
        m.set_crease(*a as u32, *b as u32, *w);
    }
    m
}

/// Like `place_on_ground` for a model that is already Z-up (Blender exports): scales the longest side to
/// `extent`, centres it on `center_xy` and rests it on the floor, with no axis change.
fn place_on_ground_zup(mesh: &mut Mesh, extent: f32, center_xy: [f32; 2]) -> bool {
    let Some((lo, hi)) = mesh.bounds() else { return false };
    let size = hi - lo;
    let longest = size.x.max(size.y).max(size.z);
    if !longest.is_finite() || longest <= 0.0 || extent <= 0.0 {
        return false;
    }
    let k = extent / longest;
    let mid = (lo + hi) * 0.5;
    for p in mesh.positions_mut() {
        *p = Vec3::new((p.x - mid.x) * k + center_xy[0], (p.y - mid.y) * k + center_xy[1], (p.z - lo.z) * k);
    }
    true
}
