//! High-level commands (menu / shortcut actions) and the per-frame tick.

use crate::prelude::*;

impl Blender {
    pub(crate) fn switch_tab(&mut self, i: usize) {
        self.tab = i;
        self.sculpt = i == 2 && self.visible(1);
        if self.sculpt {
            self.edit = false;
        }
        if i == 1 && self.sel == Some(1) && self.visible(1) {
            self.edit = true;
            self.sculpt = false;
        } else if i != 1 {
            self.edit = false;
        }
        self.prop_tab = match i { 0 | 4 => 1, 1 => 6, 2 => 0, _ => 5 };
        self.view.shading = match i { 3 => 2, 4 => 3, _ => 1 };
    }

    pub(crate) fn set_mode(&mut self, m: u8) {
        if m != 0 && (self.sel != Some(1) || self.deleted[1]) {
            self.say("Select the Cube first");
            return;
        }
        // Leaving a running move / tool keeps what it did, so it is committed like a confirm.
        self.modal_end(true);
        self.edit = m == 1;
        self.sculpt = m == 2;
        self.say(["Object Mode", "Edit Mode - 1 / 2 / 3 vertex / edge / face, G grab, A select all", "Sculpt Mode - X Draw, C Clay, S Smooth, G Grab"][m as usize]);
    }

    pub(crate) fn delete_sel(&mut self) {
        if let Some(s) = self.sel {
            self.push_undo();
            self.deleted[s] = true;
            self.sel = None;
            self.say(format!("Deleted {}", NAMES[s]));
        }
    }

    pub(crate) fn add_obj(&mut self, i: usize) {
        if self.deleted[i] {
            self.push_undo();
            self.deleted[i] = false;
            self.hidden[i] = false;
            self.sel = Some(i);
            self.say(format!("{} added", NAMES[i]));
        } else {
            self.say(format!("{} is already in the scene", NAMES[i]));
        }
    }

    pub(crate) fn clear_xf(&mut self, which: usize) {
        let Some(s) = self.sel else {
            self.say("Nothing selected");
            return;
        };
        match which {
            0 => {
                self.pos[s] = [CAMP, [0.0; 3], LITP][s];
                self.say("Location cleared");
            }
            1 if s == 1 => {
                self.rot = [0.0; 3];
                self.say("Rotation cleared");
            }
            2 if s == 1 => {
                self.scl = [1.0; 3];
                self.say("Scale cleared");
            }
            _ => self.say("Only the Cube has rotation and scale"),
        }
    }

    pub(crate) fn sel_next(&mut self) {
        let vis: Vec<usize> = (0..3).filter(|i| self.visible(*i)).collect();
        if !vis.is_empty() {
            let n = vis.iter().position(|i| Some(*i) == self.sel).map(|k| (k + 1) % vis.len()).unwrap_or(0);
            self.sel = Some(vis[n]);
        }
    }

    pub(crate) fn exec(&mut self, cmd: Cmd, cx: &mut App) {
        match cmd {
            Cmd::New => {
                self.reset_scene();
                self.say("Scene reset");
            }
            Cmd::Save => self.save_scene(),
            Cmd::Open => self.open_scene(),
            Cmd::Quit => cx.quit(),
            Cmd::ImportObj => self.import_obj_dialog(cx),
            Cmd::ClearImport => self.clear_import(),
            Cmd::EditImported => self.edit_imported(),
            Cmd::Undo => self.undo_step(),
            Cmd::Redo => self.redo_step(),
            Cmd::HideSel => {
                if let Some(s) = self.sel {
                    self.hidden[s] = true;
                    self.sel = None;
                }
            }
            Cmd::HideUns => {
                if let Some(s) = self.sel {
                    for i in 0..3 {
                        if i != s {
                            self.hidden[i] = true;
                        }
                    }
                }
            }
            Cmd::Deselect => self.sel = None,
            Cmd::UnhideAll => self.hidden = [false; 3],
            Cmd::Restore => self.deleted = [false; 3],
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
                if !self.deleted[i] {
                    self.hidden[i] = false;
                    self.sel = Some(i);
                }
            }
            Cmd::AddObj(i) => self.add_obj(i),
            Cmd::SelNext => self.sel_next(),
            Cmd::Extrude => self.extrude_sel(),
            Cmd::Inset => self.edit_op_start('i'),
            Cmd::Bevel => self.edit_op_start('b'),
            Cmd::LoopCut => self.edit_op_start('l'),
            Cmd::PatchSurface => self.toggle_patch_surface(),
            Cmd::PatchFast => self.toggle_patch_fast(),
            Cmd::TestWorld => self.load_test_world(),
            Cmd::SelLoop => self.select_loops(),
            Cmd::SelLinked => self.select_linked(),
            Cmd::SelMode(i) => self.set_select_mode(match i { 0 => SelectMode::Vertex, 1 => SelectMode::Edge, _ => SelectMode::Face }),
        }
    }

    // ── keyframes ──
    pub(crate) fn toggle_key(&mut self) {
        match self.sel {
            Some(i) if !self.deleted[i] => {
                self.push_undo();
                let f = self.frame;
                if self.kf[i].remove(&f).is_some() {
                    self.say(format!("Removed keyframe on {} @ {}", NAMES[i], f));
                } else {
                    let p = self.obj_pos(i);
                    self.kf[i].insert(f, p);
                    self.say(format!("Keyframe on {} @ {}", NAMES[i], f));
                }
            }
            _ => self.say("Select an object first"),
        }
    }

    pub(crate) fn eval_keys(&mut self) {
        let f = self.frame;
        for i in 0..3 {
            let k = &self.kf[i];
            let (Some(first), Some(last)) = (k.iter().next(), k.iter().next_back()) else { continue };
            let v: V3 = if f <= *first.0 {
                *first.1
            } else if f >= *last.0 {
                *last.1
            } else {
                match (k.range(..=f).next_back(), k.range(f..).next()) {
                    (Some(a), Some(b)) if a.0 != b.0 => {
                        let t = (f - *a.0) as f32 / (*b.0 - *a.0) as f32;
                        [0, 1, 2].map(|n: usize| a.1[n] + (b.1[n] - a.1[n]) * t)
                    }
                    (Some(a), _) => *a.1,
                    _ => continue,
                }
            };
            self.pos[i] = v;
        }
    }

    pub(crate) fn tick(&mut self, window: &mut Window) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        self.walk_tick(dt, window);
        if self.playing != 0 {
            self.acc += dt;
            while self.acc >= 1.0 / 24.0 {
                self.acc -= 1.0 / 24.0;
                let n = self.frame + self.playing;
                self.frame = if n > 250 { 1 } else if n < 1 { 250 } else { n };
            }
            window.request_animation_frame();
        }
        if self.kf_frame != self.frame {
            self.kf_frame = self.frame;
            self.eval_keys();
        }
        let age = self.toast.as_ref().map(|(_, t)| t.elapsed().as_secs_f32());
        match age {
            Some(a) if a > 1.8 => self.toast = None,
            Some(_) => window.request_animation_frame(),
            None => {}
        }
    }
}
