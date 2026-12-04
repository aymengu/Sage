use crate::app::SelOp;

/// `TestWorld` has no menu entry or button any more (the Test world is not part of the everyday UI);
/// the command and `load_test_world` stay for README item 1a.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub(crate) enum Cmd {
    New, Save, SaveAs, Open, OpenRecent(usize), Quit, UiUp, UiDown, UiReset, Undo, Redo, HideSel, HideUns, Deselect, UnhideAll, Restore, Render, Start, End, Play,
    Wire, Xray, Overlays, Gizmo, ResetView, Frame, Help, ModeObject, ModeEdit, ModeSculpt, Del, ClearLoc,
    ClearRot, ClearScl, Snap, SelObj(usize), AddObj(usize), SelNext, ImportObj, ClearImport, EditImported, Extrude, Duplicate, Fill, MakeRound, Inset, Bevel, LoopCut, PatchSurface, PatchFast, TestWorld, SelMode(u8), CopyDetail, PasteDetail, Clipboard, SelectCopies, ReplaceCopies, SelLoop, SelLinked, SelMore, SelLess, SelRing, SelFaceLoop, MergeMenu, MergeCenter, MergeCursor, MergeCollapse, MergeFirst, MergeLast, MergeDist, EdgeSlide, VertexSlide, CreaseUp, CreaseDown,
}

#[derive(Clone, Copy)]
pub(crate) enum Act {
    CloseMenu,
    Menu(usize, f32, f32),
    Cmd(Cmd),
    Tab(usize),
    Sel(usize),
    /// Outliner: fold / unfold the children of slot i.
    Fold(usize),
    Eye(usize),
    Tool(usize),
    /// The select button of the toolbar (press = use the shown select tool, hold = open the list).
    SelGrp,
    /// A row of that list.
    SelPick(usize),
    /// Select Box / Circle / Lasso mode: Set, Extend or Subtract.
    SelOp(SelOp),
    Brush(usize),
    Shade(usize),
    Vtog(u8),
    VB(u8),
    PTab(usize),
    Sec(&'static str),
    Toggle(&'static str),
    Set(&'static str, usize),
    Slide(&'static str, f32, f32, u8, f32, f32),
    Num(u8, u8),
    Scrub(f32, f32),
    Tr(u8),
    Key,
    /// Clipboard panel: use entry i (Ctrl V pastes it) / forget entry i / forget all / paste the active entry.
    ClipPick(usize),
    ClipDel(usize),
    ClipClear,
    ClipPaste,
    /// Select every copy of history entry i / replace the selected copies with the active entry.
    ClipFind(usize),
    ClipReplace,
}
