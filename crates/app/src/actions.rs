use crate::prelude::*;

#[derive(Clone, Copy)]
pub(crate) enum Cmd {
    New, Save, Open, Quit, Undo, Redo, HideSel, HideUns, Deselect, UnhideAll, Restore, Render, Start, End, Play,
    Wire, Xray, Overlays, Gizmo, ResetView, Frame, Help, ModeObject, ModeEdit, ModeSculpt, Del, ClearLoc,
    ClearRot, ClearScl, Snap, SelObj(usize), AddObj(usize), SelNext, ImportObj, ClearImport, EditImported, Extrude, Inset, Bevel, LoopCut, PatchSurface, PatchFast, TestWorld, SelMode(u8), SelLoop, SelLinked, SelMore, SelLess, SelRing, SelFaceLoop, MergeDist, EdgeSlide, CreaseUp, CreaseDown,
}

#[derive(Clone, Copy)]
pub(crate) enum Act {
    Noop,
    CloseMenu,
    Menu(usize, f32, f32),
    Cmd(Cmd),
    Tab(usize),
    Sel(usize),
    Eye(usize),
    Tool(usize),
    Brush(usize),
    Shade(usize),
    Vtog(u8),
    VB(u8),
    PTab(usize),
    Sec(&'static str),
    Toggle(&'static str),
    Set(&'static str, usize),
    Slide(&'static str, f32, f32, u8, f32, f32),
    Dd(&'static str, &'static [&'static str], R4),
    Num(u8, u8),
    Scrub(f32, f32),
    Tr(u8),
    Key,
    ShelfTab(usize),
}
