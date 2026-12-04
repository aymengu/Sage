mod scene;
mod commands;
mod camera;
mod tools;
mod draw;
mod chrome;
mod viewport_panel;
mod properties;
mod timeline;
mod editors;
mod input;
mod render;
mod gpu_view;
mod modeling;
mod clipboard;
mod occlude;
mod multi;
mod outliner;
mod test_world;
use modeling::EditPre;
pub(crate) use clipboard::Clipboard;

pub(crate) use chrome::{menu_items, MERGE_ITEMS, MERGE_MENU};
pub(crate) use draw::{brush_icon, icon_eye, icon_gizmo, icon_material, icon_overlays, icon_render, icon_snap, icon_solid, icon_wire, icon_xray, tool_icon};

use crate::prelude::*;

// ───────────────────────── app state ─────────────────────────
/// App state that does not live in the `Project` yet (README, What next 0b-app): the object
/// selection and which document object each slot names. Transforms, keyframes, visibility (step 4a),
/// existence (step 4b: a deleted slot has no object in the document) and the Test world flag (step 5:
/// the cube object's `ObjectRole`) are in the `Project`. The mesh and its edit selection are NOT here: they are the `Project` mesh and
/// `Blender.ed`, and undo reaches them through `Blender.tl` (see `scene.rs`).
#[derive(Clone)]
pub(crate) struct Snap {
    /// The document object of each slot (camera, cube, light). A slot that was deleted and added
    /// again names a NEW object (ids are never reused), so the ids travel with undo / redo.
    pub(crate) objs: Vec<ObjectId>,
    pub(crate) sel: Option<usize>,
    /// Which slot the edit session / Test world work on (`Blender.mesh_slot`), so undo and redo put it back.
    pub(crate) mesh_slot: usize,
}
/// File > Save keeps the app state and the edit mesh with its selection (an in-memory stand-in for
/// a project file, README What next 0c).
#[derive(Clone)]
pub(crate) struct Saved {
    pub(crate) snap: Snap,
    pub(crate) mesh: EditMesh,
    pub(crate) select: Selection,
    pub(crate) mode: SelectMode,
    /// The cube slot was the Test world (its `ObjectRole`); opening restores the role.
    pub(crate) world: bool,
    /// Which of the three slots (camera, cube, light) had an object, and their base transforms and
    /// keyframes. Opening re-adds the missing ones and removes the extra ones.
    pub(crate) present: Vec<bool>,
    pub(crate) xf: Vec<Transform>,
    pub(crate) anim: Vec<Option<Animation>>,
}
#[derive(Clone)]
pub(crate) struct Modal {
    pub(crate) obj: bool,
    pub(crate) mode: char,
    pub(crate) ax: i32,
    pub(crate) start: [f32; 2],
    pub(crate) i: usize,
    pub(crate) pos: V3,
    pub(crate) rot: V3,
    pub(crate) scl: V3,
    pub(crate) cv: Vec<V3>,
    pub(crate) sel: Vec<usize>,
    /// Set while an inset / bevel / loop cut runs (it rebuilds its result from this).
    pub(crate) pre: Option<Box<EditPre>>,
    /// Esc puts this back instead of only undoing the move: the mesh, selection and select mode from
    /// before the extrusion that started it (extrude + move are one step).
    pub(crate) back: Option<Box<(EditMesh, Selection, SelectMode)>>,
    /// Undo-step name of a mesh edit that was done before the move began ("" = Extrude).
    pub(crate) label: &'static str,
}
#[derive(Clone, Copy)]
pub(crate) enum Drag {
    Orbit,
    Giz,
    Pan,
    Zoom,
    Sculpt,
    Annot,
    Slide(&'static str, f32, f32, u8, f32, f32),
    Num(u8, u8, f32, f32),
    Scrub(f32, f32),
    /// Edit Mode press in the viewport: where it started and whether Shift was held. A release after
    /// a click (little movement) is the old click select, after a drag it is a box select.
    Box([f32; 2], bool),
    /// Outliner row pressed: a release after a real drag reparents it onto the row under the mouse.
    Row(usize),
}
pub(crate) struct GAx {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) r: f32,
    pub(crate) d: V3,
    pub(crate) l: &'static str,
    pub(crate) col: u32,
    pub(crate) pos: bool,
    pub(crate) z: f32,
}

pub(crate) struct Blender {
    focus: FocusHandle,
    tab: usize,
    sel: Option<usize>,
    view: View,
    tool: usize,
    frame: i32,
    playing: i32,
    acc: f32,
    last_tick: Instant,
    cursor: V3,
    modal: Option<Modal>,
    /// Slide tool constraint: false = along edges, true = over the surface. Tab flips it for the rest of the
    /// running slide (reset to edges when a slide starts); `slide_alt` is Alt held right now, which flips it while held.
    slide_surface: bool,
    slide_alt: bool,
    /// Ctrl C in Edit Mode keeps every copied patch of faces here (newest first); Ctrl V pastes the active one.
    pub(crate) clipboard: Clipboard,
    /// Outliner rename in progress (F2): slot and the text typed so far. Enter = one `SetName` step, Esc = nothing.
    pub(crate) rename: Option<(usize, String)>,
    /// Outliner: objects whose children are folded away, first visible row, and where the panel is (for the wheel and drops).
    pub(crate) collapsed: Vec<ObjectId>,
    pub(crate) out_scroll: usize,
    pub(crate) out_rect: Option<R4>,
    saved: Option<Saved>,
    edit: bool,
    /// The document: today it holds the editable object as one mesh object (more in What next 0b).
    /// Only `EditSession::commit` writes to it, through `tl`.
    proj: Project,
    /// The document objects of the three fixed slots (camera, cube, light).
    objs: Vec<ObjectId>,
    /// Which slot holds the object the edit session, sculpt, import and the Test world work on (it was
    /// the constant `SLOT_CUBE`). Still always `SLOT_CUBE`; 6f lets the user pick another mesh object.
    pub(crate) mesh_slot: usize,
    /// The editable object: the working copy (`ed.mesh`), the edit-mode selection (`ed.select`) and
    /// which of vertex / edge / face a click picks (`ed.mode`). Tools change the working copy freely;
    /// `commit_edit` makes a tool one undo step in `proj`.
    ed: EditSession,
    sculpt: bool,
    brush: usize,
    /// The ONE undo timeline: app state steps and `proj` mesh steps in the order they happened.
    tl: Timeline<Snap>,
    pv: BTreeMap<String, f32>,
    sec: BTreeMap<&'static str, bool>,
    prop_tab: usize,
    rendered: bool,
    ann: Vec<Vec<[f32; 2]>>,
    meas: Vec<V3>,
    snap: bool,
    /// The endless world's window and player (see `test_world.rs`).
    wld: test_world::WorldState,
    /// UI scale: the whole interface is laid out in units and painted `ui` times larger.
    pub(crate) ui: f32,
    toast: Option<(String, Instant)>,
    help: bool,
    menu: Option<(usize, f32, f32)>,
    hits: Vec<(R4, Act)>,
    mouse: [f32; 2],
    last: [f32; 2],
    mv: f32,
    vp: Option<R4>,
    drag: Option<Drag>,
    gz_axis: Option<V3>,
    gpu: gpu_view::GpuView,
}

impl Blender {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let (proj, ed, objs) = scene::cube_project();
        Self {
            focus: cx.focus_handle(),
            tab: 0,
            sel: Some(SLOT_CUBE),
            view: View::new(),
            tool: 0,
            frame: 1,
            playing: 0,
            acc: 0.0,
            last_tick: Instant::now(),
            cursor: [0.0; 3],
            modal: None,
            slide_surface: false,
            slide_alt: false,
            clipboard: Clipboard::load(),
            rename: None,
            collapsed: vec![],
            out_scroll: 0,
            out_rect: None,
            saved: None,
            edit: false,
            ed,
            proj,
            objs,
            mesh_slot: SLOT_CUBE,
            sculpt: false,
            brush: 0,
            tl: Timeline::new(UNDO_LIMIT),
            pv: BTreeMap::new(),
            sec: BTreeMap::new(),
            prop_tab: 1,
            rendered: false,
            ann: vec![],
            meas: vec![],
            snap: false,
            wld: test_world::WorldState::new(),
            ui: UI_SCALE_DEFAULT,
            toast: Some(("Welcome — press F1 for shortcuts".to_string(), Instant::now())),
            help: false,
            menu: None,
            hits: vec![],
            mouse: [0.0; 2],
            last: [0.0; 2],
            mv: 0.0,
            vp: None,
            drag: None,
            gz_axis: None,
            gpu: gpu_view::GpuView::new(),
        }
    }

    pub(crate) fn say(&mut self, m: impl Into<String>) {
        self.toast = Some((m.into(), Instant::now()));
    }

    pub(crate) fn gv(&self, k: &str, d: f32) -> f32 {
        *self.pv.get(k).unwrap_or(&d)
    }

    pub(crate) fn sv(&mut self, k: &str, v: f32) {
        self.pv.insert(k.to_string(), v);
    }

    pub(crate) fn hov(&self, r: R4) -> bool {
        inr(r, self.mouse)
    }

    pub(crate) fn visible(&self, i: usize) -> bool {
        self.exists(i) && !self.is_hidden(i)
    }

    /// Is the editable object the endless Test world? The flag is the cube object's role in the
    /// document (`SetRole`), so it undoes with the mesh it describes. It hides the cage wireframe and
    /// enables fly keys and a deeper zoom. A deleted cube is not a world.
    pub(crate) fn world(&self) -> bool {
        self.proj.doc().object(self.objs[self.mesh_slot]).is_some_and(|o| o.role == ObjectRole::EndlessWorld)
    }

    pub(crate) fn editing(&self) -> bool {
        self.edit && self.sel == Some(self.mesh_slot) && self.visible(self.mesh_slot)
    }

    pub(crate) fn sculpt_ok(&self) -> bool {
        self.sculpt && self.sel == Some(self.mesh_slot) && self.visible(self.mesh_slot)
    }
}
