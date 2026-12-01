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
mod test_world;
use modeling::EditPre;

pub(crate) use chrome::menu_items;
pub(crate) use draw::tool_icon;

use crate::prelude::*;

// ───────────────────────── app state ─────────────────────────
/// App state that does not live in the `Project` yet (README, What next 0b): object transforms,
/// visibility, keyframes. The mesh and its edit selection are NOT here: they are the `Project` mesh
/// and `Blender.ed`, and undo reaches them through `Blender.tl` (see `scene.rs`).
#[derive(Clone)]
pub(crate) struct Snap {
    pub(crate) pos: [V3; 3],
    pub(crate) rot: V3,
    pub(crate) scl: V3,
    pub(crate) hidden: [bool; 3],
    pub(crate) deleted: [bool; 3],
    pub(crate) sel: Option<usize>,
    pub(crate) kf: [BTreeMap<i32, V3>; 3],
    /// The test world is loaded (see `test_world.rs`).
    pub(crate) world: bool,
    /// Edit-mode selection and select mode, so undo / redo bring back what was picked.
    pub(crate) pick: Selection,
    pub(crate) sel_mode: SelectMode,
}
/// File > Save keeps the app state and the edit mesh with its selection (an in-memory stand-in for
/// a project file, README What next 0c).
#[derive(Clone)]
pub(crate) struct Saved {
    pub(crate) snap: Snap,
    pub(crate) mesh: EditMesh,
    pub(crate) select: Selection,
    pub(crate) mode: SelectMode,
}
/// File > Save keeps the app state and the edit mesh with its selection (an in-memory stand-in for
/// a project file, README What next 0c).
#[derive(Clone)]
pub(crate) struct Saved {
    pub(crate) snap: Snap,
    pub(crate) mesh: EditMesh,
    pub(crate) select: Selection,
    pub(crate) mode: SelectMode,
}
/// File > Save keeps the app state and the edit mesh with its selection (an in-memory stand-in for
/// a project file, README What next 0c).
#[derive(Clone)]
pub(crate) struct Saved {
    pub(crate) snap: Snap,
    pub(crate) mesh: EditMesh,
    pub(crate) select: Selection,
    pub(crate) mode: SelectMode,
}
/// File > Save keeps the app state and the edit mesh with its selection (an in-memory stand-in for
/// a project file, README What next 0c).
#[derive(Clone)]
pub(crate) struct Saved {
    pub(crate) snap: Snap,
    pub(crate) mesh: EditMesh,
    pub(crate) select: Selection,
    pub(crate) mode: SelectMode,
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
    hidden: [bool; 3],
    deleted: [bool; 3],
    pos: [V3; 3],
    rot: V3,
    scl: V3,
    view: View,
    tool: usize,
    frame: i32,
    playing: i32,
    acc: f32,
    last_tick: Instant,
    cursor: V3,
    kf: [BTreeMap<i32, V3>; 3],
    kf_frame: i32,
    modal: Option<Modal>,
    saved: Option<Saved>,
    edit: bool,
    /// The document: today it holds the editable object as one mesh object (more in What next 0b).
    /// Only `EditSession::commit` writes to it, through `tl`.
    proj: Project,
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
    /// The "Test" world is the editable object: hides the cage wireframe, enables fly keys and a deeper zoom.
    pub(crate) world: bool,
    /// The endless world's window and player (see `test_world.rs`).
    wld: test_world::WorldState,
    shelf: usize,
    toast: Option<(String, Instant)>,
    help: bool,
    menu: Option<(usize, f32, f32)>,
    dd: Option<(&'static str, &'static [&'static str], R4)>,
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
        let (proj, ed) = scene::cube_project();
        Self {
            focus: cx.focus_handle(),
            tab: 0,
            sel: Some(1),
            hidden: [false; 3],
            deleted: [false; 3],
            pos: [CAMP, [0.0; 3], LITP],
            rot: [0.0; 3],
            scl: [1.0; 3],
            view: View::new(),
            tool: 0,
            frame: 1,
            playing: 0,
            acc: 0.0,
            last_tick: Instant::now(),
            cursor: [0.0; 3],
            kf: [BTreeMap::new(), BTreeMap::new(), BTreeMap::new()],
            kf_frame: 0,
            modal: None,
            saved: None,
            edit: false,
            ed,
            proj,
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
            world: false,
            wld: test_world::WorldState::new(),
            shelf: 0,
            toast: Some(("Welcome — press F1 for shortcuts".to_string(), Instant::now())),
            help: false,
            menu: None,
            dd: None,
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
        !self.hidden[i] && !self.deleted[i]
    }

    pub(crate) fn editing(&self) -> bool {
        self.edit && self.sel == Some(1) && self.visible(1)
    }

    pub(crate) fn sculpt_ok(&self) -> bool {
        self.sculpt && self.sel == Some(1) && self.visible(1)
    }
}
