use crate::app::SelOp;

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub(crate) enum Cmd {
    New, Save, SaveAs, Open, OpenRecent(usize), Quit, UiUp, UiDown, UiReset, Undo, Redo, HideSel, HideUns, Deselect, UnhideAll, Restore, Render, Start, End, Play,
    Wire, Xray, Overlays, Gizmo, ResetView, Frame, Help, ModeObject, ModeEdit, ModeSculpt, Del, ClearLoc,
    ClearRot, ClearScl, Snap, SelObj(usize), AddObj(usize), SelNext, ImportObj, ClearImport, EditImported, Extrude, Duplicate, Fill, MakeRound, Inset, Bevel, LoopCut, PatchSurface, PatchFast, SelMode(u8), CopyDetail, PasteDetail, Clipboard, SelectCopies, ReplaceCopies, SelLoop, SelLinked, SelMore, SelLess, SelRing, SelFaceLoop, MergeMenu, MergeCenter, MergeCursor, MergeCollapse, MergeFirst, MergeLast, MergeDist, EdgeSlide, VertexSlide, CreaseUp, CreaseDown, LiveBench,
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
    /// Modifiers tab: add a modifier of kind 0 Multiresolution / 1 Subdivision Surface; press row i (select, drag to reorder); screen icon / duplicate / remove / Use Creases of
    /// row i; press the Preview slider of row i (bar start x, width).
    ModAdd(usize),
    ModSel(usize),
    ModVis(usize),
    ModDup(usize),
    ModDel(usize),
    ModCrease(usize),
    ModSlide(usize, f32, f32),
    /// Multiresolution buttons of row i.
    ModDivide(usize),
    ModDelHigher(usize),
    ModDelLower(usize),
    ModApply(usize),
    /// Join modifier: add every other selected mesh to its targets / remove target `.1` of row `.0`.
    ModTargetAdd(usize),
    ModTargetDel(usize, usize),
    /// Join modifier row, mode: 0 Join (weld), 1 Union, 2 Difference.
    ModJoinMode(usize, u8),
    /// Join Union / Difference: number of bevel rows along the seam.
    ModBevelSegs(usize, u8),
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
    /// Live benchmark panel: start / stop the run, close the panel, pick the mode (0 Object, 1 Edit, 2 Sculpt), toggle the 5M step. `Nop` = a click on a panel that does nothing.
    LiveStart,
    LiveStop,
    LiveClose,
    LiveMode(usize),
    LiveHeavy,
    /// Copy the benchmark report to the clipboard.
    LiveCopy,
    Nop,
}
