mod scene;
mod commands;
mod camera;
mod tools;
mod draw;
mod chrome;
mod viewport_panel;
mod properties;
mod modifiers;
mod timeline;
mod editors;
mod input;
mod render;
mod gpu_view;
mod modeling;
mod clipboard;
mod occlude;
mod overlay_cache;
mod multi;
mod outliner;
mod regionsel;
mod files;
pub(crate) mod bench;
mod livebench;
use modeling::EditPre;
pub(crate) use clipboard::Clipboard;
pub(crate) use regionsel::SelOp;

pub(crate) use chrome::{menu_items, MERGE_ITEMS, MERGE_MENU};
pub(crate) use draw::{brush_icon, icon_eye, icon_gizmo, icon_material, icon_overlays, icon_render, icon_snap, icon_solid, icon_wire, icon_xray, tool_icon};

use crate::prelude::*;

// ───────────────────────── app state ─────────────────────────
/// App state that does not live in the `Project` yet (README, What next 0b-app): the object
/// selection and which document object each slot names. Transforms, keyframes, visibility (step 4a),
/// existence (step 4b: a deleted slot has no object in the document) are in the `Project`. The mesh and its edit selection are NOT here: they are the `Project` mesh and
/// `Blender.ed`, and undo reaches them through `Blender.tl` (see `scene.rs`).
#[derive(Clone)]
pub(crate) struct Snap {
    /// The document object of each slot (camera, cube, light). A slot that was deleted and added
    /// again names a NEW object (ids are never reused), so the ids travel with undo / redo.
    pub(crate) objs: Vec<ObjectId>,
    pub(crate) sel: Option<usize>,
    /// Which slot the edit session works on (`Blender.mesh_slot`), so undo and redo put it back.
    pub(crate) mesh_slot: usize,
}
/// What the outliner's rows depend on: the project state, the slot list and the folded rows.
#[derive(Clone, PartialEq)]
pub(crate) struct OutKey {
    uid: u64,
    revision: u64,
    slots: Vec<ObjectId>,
    collapsed: Vec<ObjectId>,
}

/// One of the other selected objects in an Object Mode G, with everything a mouse event needs worked out ONCE when
/// the move starts (their parents cannot move during it: a selected object's selected ancestors are left out), so an
/// event is one multiply-add per object, not a pose lookup, a world matrix and a matrix inverse each.
#[derive(Clone)]
pub(crate) struct MoveOther {
    pub(crate) id: ObjectId,
    /// Its transform at the start (a move only changes the translation).
    pub(crate) base: Transform,
    /// Where its origin is in the world at the start.
    pub(crate) org: V3,
    /// The inverse of its parent's world matrix (`None` = top level: world space is its space).
    pub(crate) par_inv: Option<Mat4>,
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
    /// Object G: the other selected objects that move with the active one (see `MoveOther`).
    pub(crate) others: Vec<MoveOther>,
    /// Edit Mode G with proportional editing: the weights of the unpicked points that follow, for the radius they
    /// were worked out with. They depend only on the start positions (`cv`), so ONE pass serves the whole move
    /// (`forge_geometry::proportional_weights`); a new radius makes a new list.
    pub(crate) prop: Option<(f32, std::rc::Rc<Vec<(usize, f32)>>)>,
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
    /// 3D Cursor tool held down: the cursor follows the mouse over the surface.
    Cursor,
    Slide(&'static str, f32, f32, u8, f32, f32),
    Num(u8, u8, f32, f32),
    Scrub(f32, f32),
    /// Edit Mode press in the viewport: where it started and whether Shift was held. A release after
    /// a click (little movement) is the old click select, after a drag it is a box select.
    Box([f32; 2], bool),
    /// Outliner row pressed: a release after a real drag reparents it onto the row under the mouse.
    Row(usize),
    /// Modifier row pressed: it moves up / down the stack with the mouse.
    ModRow(usize),
    /// Modifier Preview slider held: row, bar start x, bar width, and the level it had (right-click puts it back).
    ModSlide(usize, f32, f32, u8),
    /// Select Circle held down: the bool is "takes out" (Ctrl), so every stamp along the way subtracts instead of adds.
    Circle(bool),
    /// Select Lasso held down: the outline so far is `Blender.lasso`.
    Lasso,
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
    /// The select tool the toolbar button shows when another tool (Annotate...) is active: the last one used.
    pub(crate) sel_grp: usize,
    /// The select tool list is open; when the press on the select button started (waiting to open it);
    /// where the button is on screen (the list opens beside it).
    pub(crate) fly: bool,
    pub(crate) hold: Option<Instant>,
    pub(crate) sel_row: R4,
    /// Select Box / Circle / Lasso: how a result joins the old selection, the lasso outline being drawn, the
    /// last place Select Circle stamped while it is dragged.
    pub(crate) sel_op: SelOp,
    pub(crate) lasso: Vec<[f32; 2]>,
    pub(crate) circ_last: [f32; 2],
    /// Objects selected besides the active one (`sel`); see `regionsel.rs`.
    pub(crate) sel_more: BTreeSet<usize>,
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
    /// The outliner's rows (slot, depth) with the state they were made for (`Blender::outliner_rows`), so a frame
    /// that changes nothing does not rebuild the list of every object.
    pub(crate) out_rows: std::cell::RefCell<Option<(OutKey, std::rc::Rc<Vec<(usize, usize)>>)>>,
    pub(crate) out_scroll: usize,
    pub(crate) out_rect: Option<R4>,
    /// The scene file (Ctrl S writes here), the open file dialog, and whether the last Open / New already warned about unsaved changes.
    pub(crate) file: Option<std::path::PathBuf>,
    pub(crate) file_job: Option<(files::FileJob, Box<dyn FnMut() -> gpu_view::Pick>)>,
    pub(crate) discard: forge_core::DiscardGuard,
    /// File > Open Recent: the scene files last saved or opened (kept in `recent.json`, see `files::config_file`).
    pub(crate) recent: RecentFiles,
    /// The title last given to the window (set only when it changes).
    pub(crate) title: String,
    edit: bool,
    /// The document: today it holds the editable object as one mesh object (more in What next 0b).
    /// Only `EditSession::commit` writes to it, through `tl`.
    proj: Project,
    /// The document objects of the three fixed slots (camera, cube, light).
    objs: Vec<ObjectId>,
    /// Which slot holds the object the edit session, sculpt and import work on (it was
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
    /// Properties > Modifiers: the stack (kind names, UI only for now) and the selected row.
    mods: Vec<modifiers::Modifier>,
    mod_sel: usize,
    /// Where the first stack row was drawn last frame (for drag-to-reorder).
    mod_list_y: f32,
    /// What a drag in progress started from, so right-click can put it back (see `cancel_drag`): the slider's old value (`None` =
    /// it had none), the timeline frame, the modifier stack and its selected row.
    slide_orig: Option<f32>,
    scrub_orig: i32,
    mod_orig: Option<(Vec<modifiers::Modifier>, usize)>,
    rendered: bool,
    ann: Vec<Vec<[f32; 2]>>,
    meas: Vec<V3>,
    snap: bool,
    /// UI scale: the whole interface is laid out in units and painted `ui` times larger.
    pub(crate) ui: f32,
    toast: Option<(String, Instant)>,
    help: bool,
    menu: Option<(usize, f32, f32)>,
    hits: Vec<(R4, Act)>,
    mouse: [f32; 2],
    last: [f32; 2],
    /// A horizontal position that moves 10x slower while Shift is held (Blender's precision drag): what
    /// sliders and number fields read while one is being dragged.
    vx: f32,
    /// The element picked last in Edit Mode (the start of a Ctrl+click path); only used while it is still selected.
    pub(crate) pick_last: Option<Pick>,
    /// Shift+D started a move with Shift still held: Shift gives no fine control until it has been let go once.
    fine_wait: bool,
    /// Where the running sculpt stroke placed its last dab: dabs are spaced along the mouse path (`brush_stroke`).
    pub(crate) stroke: Option<forge_geometry::brush_stroke::StrokeSpacer>,
    mv: f32,
    vp: Option<R4>,
    drag: Option<Drag>,
    gz_axis: Option<V3>,
    gpu: gpu_view::GpuView,
    /// Cached CPU work of the edit overlay and the outline (`overlay_cache.rs`).
    /// The automated benchmark run (`SAGE_BENCH`), if any.
    pub(crate) bench: Option<bench::Bench>,
    /// The live benchmark panel (Window > Live Benchmark, F9; `livebench.rs`).
    pub(crate) live: livebench::LiveBench,
    ovc: overlay_cache::OverlayCache,
}

impl Blender {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let (proj, ed, objs) = scene::cube_project();
        Self {
            focus: cx.focus_handle(),
            tab: 0,
            sel: Some(SLOT_CUBE),
            view: View::new(),
            tool: DEFAULT_SEL_TOOL,
            sel_grp: DEFAULT_SEL_TOOL,
            fly: false,
            hold: None,
            sel_row: [0.0; 4],
            sel_op: SelOp::Set,
            lasso: vec![],
            circ_last: [0.0; 2],
            sel_more: BTreeSet::new(),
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
            out_rows: std::cell::RefCell::new(None),
            out_scroll: 0,
            out_rect: None,
            file: None,
            file_job: None,
            discard: Default::default(),
            recent: files::load_recent(),
            title: String::new(),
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
            mods: vec![],
            mod_sel: 0,
            mod_list_y: 0.0,
            slide_orig: None,
            scrub_orig: 0,
            mod_orig: None,
            rendered: false,
            ann: vec![],
            meas: vec![],
            snap: false,
            ui: UI_SCALE_DEFAULT,
            toast: Some(("Welcome — press F1 for shortcuts".to_string(), Instant::now())),
            help: false,
            menu: None,
            hits: vec![],
            mouse: [0.0; 2],
            last: [0.0; 2],
            vx: 0.0,
            fine_wait: false,
            stroke: None,
            pick_last: None,
            mv: 0.0,
            vp: None,
            drag: None,
            gz_axis: None,
            gpu: gpu_view::GpuView::new(),
            ovc: Default::default(),
            bench: bench::Bench::from_env(),
            live: Default::default(),
        }
    }

    pub(crate) fn say(&mut self, m: impl Into<String>) {
        self.toast = Some((m.into(), Instant::now()));
    }

    pub(crate) fn gv(&self, k: &str, d: f32) -> f32 {
        *self.pv.get(k).unwrap_or(&d)
    }

    /// Scene > Patches > GPU Edit Wire: the GPU draws the edit and Object Mode overlay (default ON; off = the CPU overlay).
    pub(crate) fn gpu_overlay_setting(&self) -> bool {
        self.gv("gpu_wire", 1.0) > 0.5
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

    pub(crate) fn editing(&self) -> bool {
        self.edit && self.sel == Some(self.mesh_slot) && self.visible(self.mesh_slot)
    }

    pub(crate) fn sculpt_ok(&self) -> bool {
        self.sculpt && self.sel == Some(self.mesh_slot) && self.visible(self.mesh_slot)
    }
}
