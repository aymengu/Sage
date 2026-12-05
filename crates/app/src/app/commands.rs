//! High-level commands (menu / shortcut actions) and the per-frame tick.

use crate::prelude::*;

impl Blender {
    pub(crate) fn switch_tab(&mut self, i: usize) {
        self.tab = i;
        self.sculpt = i == 2 && self.visible(self.mesh_slot);
        if self.sculpt {
            self.edit = false;
        }
        if i == 1 && self.sel == Some(self.mesh_slot) && self.visible(self.mesh_slot) {
            self.edit = true;
            self.sculpt = false;
        } else if i != 1 {
            self.edit = false;
        }
        self.prop_tab = match i { 0 | 4 => 1, 1 => 6, 2 => 0, _ => 5 };
        self.view.shading = match i { 3 => 2, 4 => 3, _ => 1 };
    }

    /// Make the whole interface larger (+1), smaller (-1) or default size (0).
    pub(crate) fn ui_step(&mut self, dir: i32) {
        self.ui = if dir == 0 { UI_SCALE_DEFAULT } else { (self.ui + 0.1 * dir as f32).clamp(UI_SCALE_MIN, UI_SCALE_MAX) };
        self.ui = (self.ui * 10.0).round() / 10.0;
        self.say(format!("UI scale {:.0}%", self.ui * 100.0));
    }

    pub(crate) fn set_mode(&mut self, m: u8) {
        if m != 0 && (self.sel != Some(self.mesh_slot) || !self.exists(self.mesh_slot)) {
            self.say("Select a mesh first");
            return;
        }
        // Leaving a running move / tool keeps what it did, so it is committed like a confirm.
        self.modal_end(true);
        self.edit = m == 1;
        self.sculpt = m == 2;
        self.say(["Object Mode", "Edit Mode - 1 / 2 / 3 vertex / edge / face, G grab, A select all", "Sculpt Mode - X Draw, C Clay, S Smooth, G Grab"][m as usize]);
    }

    pub(crate) fn delete_sel(&mut self) {
        // Every selected object goes (one undo step each, last slot first so the others keep their numbers).
        let mut all = self.sel_slots();
        all.sort_unstable_by(|a, b| b.cmp(a));
        for s in all {
            self.delete_slot(s);
        }
        self.sel_more.clear();
    }

    /// Add a new object for slot `i` (a camera or light at its default, the cube at the 3D cursor).
    pub(crate) fn add_obj(&mut self, i: usize) {
        if i == SLOT_CUBE {
            // Meshes are a list: every Add makes a new one.
            self.add_mesh(self.cursor);
        } else if self.exists(i) {
            self.say(format!("{} is already in the scene", NAMES[i]));
        } else if !self.add_slots(&format!("Add {}", NAMES[i]), |k| k == i, Some(self.cursor)).is_empty() {
            self.select_slot(Some(i));
            self.say(format!("{} added", NAMES[i]));
        }
    }

    pub(crate) fn clear_xf(&mut self, which: usize) {
        let Some(s) = self.sel else {
            self.say("Nothing selected");
            return;
        };
        match which {
            0 => {
                self.exec_step("Clear Location", self.xf_op(s, Some(match s { SLOT_CAMERA => CAMP, SLOT_LIGHT => LITP, _ => [0.0; 3] }), None, None));
                self.say("Location cleared");
            }
            1 if self.is_mesh(s) => {
                self.exec_step("Clear Rotation", self.xf_op(s, None, Some([0.0; 3]), None));
                self.say("Rotation cleared");
            }
            2 if self.is_mesh(s) => {
                self.exec_step("Clear Scale", self.xf_op(s, None, None, Some([1.0; 3])));
                self.say("Scale cleared");
            }
            _ => self.say("Only meshes have rotation and scale"),
        }
    }

    pub(crate) fn sel_next(&mut self) {
        let vis: Vec<usize> = (0..self.nslots()).filter(|i| self.visible(*i)).collect();
        if !vis.is_empty() {
            let n = vis.iter().position(|i| Some(*i) == self.sel).map(|k| (k + 1) % vis.len()).unwrap_or(0);
            self.select_slot(Some(vis[n]));
        }
    }

    pub(crate) fn exec(&mut self, cmd: Cmd, cx: &mut App) {
        match cmd {
            Cmd::New => self.new_cmd(),
            Cmd::Save => self.save_cmd(false, cx),
            Cmd::SaveAs => self.save_cmd(true, cx),
            Cmd::Open => self.open_cmd(cx),
            Cmd::OpenRecent(i) => self.open_recent(i),
            Cmd::Quit => {
                if self.discard_confirmed("Quit") {
                    cx.quit();
                }
            }
            Cmd::UiUp => self.ui_step(1),
            Cmd::UiDown => self.ui_step(-1),
            Cmd::UiReset => self.ui_step(0),
            Cmd::ImportObj => self.import_obj_dialog(cx),
            Cmd::ClearImport => self.clear_import(),
            Cmd::EditImported => self.edit_imported(),
            Cmd::Undo => self.undo_step(),
            Cmd::Redo => self.redo_step(),
            Cmd::HideSel => {
                let picked: BTreeSet<usize> = self.sel_slots().into_iter().collect();
                if !picked.is_empty() {
                    self.set_visible("Hide", |i| picked.contains(&i).then_some(false));
                    self.sel = None;
                    self.sel_more.clear();
                }
            }
            Cmd::HideUns => {
                let picked: BTreeSet<usize> = self.sel_slots().into_iter().collect();
                if !picked.is_empty() {
                    self.set_visible("Hide Unselected", |i| (!picked.contains(&i)).then_some(false));
                }
            }
            Cmd::Deselect => {
                self.sel = None;
                self.sel_more.clear();
            }
            Cmd::UnhideAll => self.set_visible("Unhide All", |_| Some(true)),
            Cmd::Restore => {
                if self.add_slots("Restore Deleted", |k| k < NAMES.len(), Some(self.cursor)).is_empty() {
                    self.say("Nothing to restore");
                } else {
                    self.say("Restored the deleted objects (new ones: camera and light at their defaults, the cube at the 3D cursor)");
                }
            }
            Cmd::Render => {
                self.switch_tab(4);
                self.rendered = true;
                self.say("Render finished");
            }
            Cmd::Start => self.set_frame(1),
            Cmd::End => self.set_frame(250),
            Cmd::Play => self.playing = if self.playing == 0 { 1 } else { 0 },
            Cmd::Wire => self.view.shading = if self.view.shading == 0 { 1 } else { 0 },
            Cmd::Xray => self.view.xray = !self.view.xray,
            Cmd::Overlays => self.view.overlays = !self.view.overlays,
            Cmd::Gizmo => self.view.gizmo = !self.view.gizmo,
            Cmd::ResetView => {
                let sh = self.view.shading;
                self.view = View { shading: sh, ..View::new() };
            }
            Cmd::Frame => self.frame_selected(),
            Cmd::Help => self.help = !self.help,
            Cmd::LiveBench => self.live_toggle(),
            Cmd::ModeObject => self.set_mode(0),
            Cmd::ModeEdit => self.set_mode(1),
            Cmd::ModeSculpt => self.set_mode(2),
            Cmd::Del => self.delete_sel(),
            Cmd::ClearLoc => self.clear_xf(0),
            Cmd::ClearRot => self.clear_xf(1),
            Cmd::ClearScl => self.clear_xf(2),
            Cmd::Snap => {
                self.snap = !self.snap;
                self.say(if self.snap { "Snap On" } else { "Snap Off" });
            }
            Cmd::SelObj(i) => {
                if self.exists(i) {
                    self.set_visible("Show", |k| (k == i).then_some(true));
                    self.select_slot(Some(i));
                }
            }
            Cmd::AddObj(i) => self.add_obj(i),
            Cmd::SelNext => self.sel_next(),
            Cmd::Extrude => self.extrude_sel(),
            Cmd::Duplicate => self.duplicate_sel(),
            Cmd::Fill => self.fill_selected(),
            Cmd::MakeRound => self.make_round_selected(),
            Cmd::Inset => self.edit_op_start('i'),
            Cmd::Bevel => self.edit_op_start('b'),
            Cmd::LoopCut => self.edit_op_start('l'),
            Cmd::EdgeSlide => self.start_slide(),
            Cmd::VertexSlide => self.edit_op_start('v'),
            Cmd::PatchSurface => self.toggle_patch_surface(),
            Cmd::PatchFast => self.toggle_patch_fast(),
            Cmd::SelLoop => self.select_loops(),
            Cmd::SelLinked => self.select_linked(),
            Cmd::CreaseUp => self.adjust_crease(0.1),
            Cmd::CreaseDown => self.adjust_crease(-0.1),
            Cmd::SelRing => self.select_rings(false),
            Cmd::MergeMenu => self.open_merge_menu(),
            Cmd::MergeCenter => self.merge_selected(MergeAt::Center),
            Cmd::MergeCursor => self.merge_selected(MergeAt::Point(self.cursor_in_mesh_space())),
            Cmd::MergeCollapse => self.merge_selected(MergeAt::Collapse),
            Cmd::MergeFirst => self.merge_selected(MergeAt::First),
            Cmd::MergeLast => self.merge_selected(MergeAt::Last),
            Cmd::MergeDist => self.merge_by_distance_selected(),
            Cmd::CopyDetail => self.copy_detail_selected(),
            Cmd::PasteDetail => self.paste_detail_selected(),
            Cmd::Clipboard => self.toggle_clipboard(),
            Cmd::SelectCopies => self.select_copies_selected(),
            Cmd::ReplaceCopies => self.replace_copies_selected(),
            Cmd::SelFaceLoop => self.select_rings(true),
            Cmd::SelMore => self.select_grow(true),
            Cmd::SelLess => self.select_grow(false),
            Cmd::SelMode(i) => self.set_select_mode(match i { 0 => SelectMode::Vertex, 1 => SelectMode::Edge, _ => SelectMode::Face }),
        }
    }

    // ── keyframes ──
    pub(crate) fn toggle_key(&mut self) {
        match self.sel {
            Some(i) if self.exists(i) => {
                let id = self.objs[i];
                let f = self.frame;
                let has = self.proj.doc().animation(id).is_some_and(|a| a.has_position_key(f));
                // A key stores the position the object has now (its pose), as the prototype did.
                let value = if has { None } else { Some(Vec3::from(self.obj_pos(i))) };
                self.exec_step("Keyframe", Box::new(SetKey { id, frame: f, value }));
                if has {
                    self.say(format!("Removed keyframe on {} @ {}", self.obj_name(i), f));
                } else {
                    self.say(format!("Keyframe on {} @ {}", self.obj_name(i), f));
                }
            }
            _ => self.say("Select an object first"),
        }
    }

    pub(crate) fn tick(&mut self, window: &mut Window) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        if self.playing != 0 {
            self.acc += dt;
            while self.acc >= 1.0 / 24.0 {
                self.acc -= 1.0 / 24.0;
                let n = self.frame + self.playing;
                self.frame = if n > 250 { 1 } else if n < 1 { 250 } else { n };
            }
            window.request_animation_frame();
        }
        // The select button held down long enough: open its tool list.
        if let Some(t) = self.hold {
            if t.elapsed().as_secs_f32() >= HOLD_SECS {
                self.hold = None;
                self.fly = true;
            }
            window.request_animation_frame();
        }
        let age = self.toast.as_ref().map(|(_, t)| t.elapsed().as_secs_f32());
        match age {
            Some(a) if a > 1.8 => self.toast = None,
            Some(_) => window.request_animation_frame(),
            None => {}
        }
    }
}
