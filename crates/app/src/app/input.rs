//! Mouse / keyboard input handling.

use crate::prelude::*;

impl Blender {
    // ───────────────────────── input ─────────────────────────
    pub(crate) fn slide_set(&mut self, k: &'static str, lo: f32, hi: f32, dec: u8, x: f32, w: f32, px_: f32) {
        let f = ((px_ - x) / w.max(1.0)).clamp(0.0, 1.0);
        let mut v = lo + (hi - lo) * f;
        let p = 10f32.powi(dec as i32);
        v = (v * p).round() / p;
        self.sv(k, v);
    }

    pub(crate) fn do_act(&mut self, a: Act, p: [f32; 2], cx: &mut App) {
        let om = self.menu.take();
        let fly_open = std::mem::replace(&mut self.fly, false);
        if self.help {
            self.help = false;
            if matches!(a, Act::CloseMenu) {
                return;
            }
        }
        match a {
            Act::CloseMenu => {}
            Act::Menu(id, x, y) => {
                if om.map(|q| q.0) != Some(id) {
                    self.menu = Some((id, x, y));
                }
            }
            Act::Cmd(cmd) => self.exec(cmd, cx),
            Act::Tab(i) => self.switch_tab(i),
            Act::Sel(i) => {
                self.set_visible("Show", |k| (k == i).then_some(true));
                self.select_slot(Some(i));
                self.drag = Some(Drag::Row(i));
            }
            Act::Fold(i) => {
                let id = self.objs[i];
                match self.collapsed.iter().position(|c| *c == id) {
                    Some(k) => drop(self.collapsed.remove(k)),
                    None => self.collapsed.push(id),
                }
            }
            Act::Eye(i) => {
                let hide = !self.is_hidden(i);
                self.set_visible(if hide { "Hide" } else { "Show" }, |k| (k == i).then_some(!hide));
                if hide && self.sel == Some(i) {
                    self.sel = None;
                }
            }
            Act::Tool(i) => self.tool = i,
            Act::SelGrp => {
                // A press uses the select tool the button shows; holding it opens the list (`tick`), a press while it is open closes it.
                self.tool = self.sel_grp;
                if !fly_open {
                    self.hold = Some(Instant::now());
                }
            }
            Act::SelPick(id) => self.pick_sel_tool(id),
            Act::SelOp(op) => self.sel_op = op,
            Act::Brush(i) => {
                self.brush = i;
                self.say(BRUSHES[i]);
            }
            Act::Shade(i) => self.view.shading = i,
            Act::Vtog(k) => match k {
                0 => self.view.xray = !self.view.xray,
                1 => self.view.overlays = !self.view.overlays,
                _ => self.view.gizmo = !self.view.gizmo,
            },
            Act::VB(j) => match j {
                0 => self.drag = Some(Drag::Zoom),
                1 => self.drag = Some(Drag::Pan),
                2 => self.toggle_cam(),
                _ => {
                    self.view.ortho = !self.view.ortho;
                    self.view.cam = false;
                }
            },
            Act::PTab(i) => self.prop_tab = i,
            Act::ModAdd(k) => self.mod_add(k),
            Act::ModSel(i) => {
                self.mod_sel = i;
                self.mod_orig = Some((self.mods.clone(), i));
                self.drag = Some(Drag::ModRow(i));
            }
            Act::ModVis(i) => self.mod_vis(i),
            Act::ModDup(i) => self.mod_dup(i),
            Act::ModDel(i) => self.mod_del(i),
            Act::ModCrease(i) => self.mod_crease(i),
            Act::ModDivide(i) => self.mod_divide(i),
            Act::ModDelHigher(i) => self.mod_del_higher(i),
            Act::ModDelLower(i) => self.mod_del_lower(i),
            Act::ModApply(i) => self.mod_apply(i),
            Act::ModTargetAdd(i) => self.mod_target_add(i),
            Act::ModTargetDel(i, k) => self.mod_target_del(i, k),
            Act::ModJoinMode(i, k) => self.mod_join_mode(i, k),
            Act::ModBevelSegs(i, k) => self.mod_bevel_segs(i, k),
            Act::ModSlide(i, x, w) => {
                self.mod_sel = i;
                let old = self.mods.get(i).map_or(0, |m| m.slider());
                self.mod_slide_to(i, x, w, p[0]);
                self.drag = Some(Drag::ModSlide(i, x, w, old));
            }
            Act::Sec(k) => {
                let cur = self.sec.get(k).copied();
                let def = matches!(k, "Sampling" | "Format" | "Output" | "Passes" | "Surface" | "Transform" | "Patches");
                self.sec.insert(k, !cur.unwrap_or(def));
            }
            Act::Toggle(k) => {
                let v = self.gv(k, if matches!(k, "denoise" | "soft" | "p_comb") { 1.0 } else { 0.0 });
                self.sv(k, if v > 0.5 { 0.0 } else { 1.0 });
            }
            Act::Set(k, i) => self.sv(k, i as f32),
            Act::Slide(k, lo, hi, dec, x, w) => {
                self.slide_orig = self.pv.get(k).copied();
                self.slide_set(k, lo, hi, dec, x, w, p[0]);
                self.drag = Some(Drag::Slide(k, lo, hi, dec, x, w));
            }
            Act::Num(kind, ax) => {
                self.begin_xf(["Location", "Rotation", "Scale"][kind as usize]);
                let v = self.num_get(kind, ax as usize);
                self.drag = Some(Drag::Num(kind, ax, v, p[0]));
            }
            Act::Scrub(tr, ppf) => {
                self.scrub_orig = self.frame;
                self.set_frame(((p[0] - tr) / ppf - 18.5).round() as i32);
                self.drag = Some(Drag::Scrub(tr, ppf));
            }
            Act::Tr(i) => match i {
                0 => self.set_frame(1),
                1 => self.set_frame(self.frame - 10),
                2 => self.set_frame(self.frame - 1),
                3 => self.playing = if self.playing == -1 { 0 } else { -1 },
                4 => self.playing = if self.playing == 1 { 0 } else { 1 },
                5 => self.set_frame(self.frame + 1),
                6 => self.set_frame(self.frame + 10),
                _ => self.set_frame(250),
            },
            Act::Key => self.toggle_key(),
            Act::Nop => {}
            Act::LiveStart => self.live_start(),
            Act::LiveStop => self.live_stop("Benchmark stopped - your scene is back"),
            Act::LiveClose => self.live_toggle(),
            Act::LiveMode(i) => self.live.mode = i,
            Act::LiveHeavy => self.live.heavy = !self.live.heavy,
            Act::LiveCopy => {
                let text = self.live_report();
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                self.say("Benchmark report copied - paste it into the chat");
            }
            Act::ClipPick(i) => {
                if let Some(name) = self.clipboard.pick(i) {
                    self.say(format!("{name} is the active clipboard entry: Ctrl V pastes it"));
                }
            }
            Act::ClipDel(i) => self.clipboard.remove(i),
            Act::ClipClear => {
                self.clipboard.clear();
                self.say("Clipboard cleared");
            }
            Act::ClipPaste => self.paste_detail_selected(),
            Act::ClipFind(i) => self.select_copies_of_entry(i),
            Act::ClipReplace => self.replace_copies_selected(),
        }
    }

    /// Mouse 4 (the thumb "back" button) over the viewport: frame what is selected, like `.`.
    pub(crate) fn on_mouse4(&mut self, e: &MouseDownEvent) {
        if self.live_running() {
            return;
        }
        let p = [f32::from(e.position.x) / self.ui, f32::from(e.position.y) / self.ui];
        self.mouse = p;
        if self.modal.is_none() && self.menu.is_none() && !self.help && self.vp.is_some_and(|v| inr(v, p)) {
            self.frame_selected();
        }
    }

    pub(crate) fn on_down(&mut self, e: &MouseDownEvent, cx: &mut App) {
        let p = [f32::from(e.position.x) / self.ui, f32::from(e.position.y) / self.ui];
        // While the live benchmark runs the scene is the benchmark's: only the panel's own buttons answer.
        if self.live_running() {
            if e.button == MouseButton::Left {
                if let Some(a @ (Act::LiveStop | Act::LiveClose)) = self.hits.iter().rev().find(|(r, _)| inr(*r, p)).map(|h| h.1) {
                    self.do_act(a, p, cx);
                }
            }
            return;
        }
        // While a tool runs, `mouse` is the fine-control position (see `on_move`): a click must not jump it.
        if self.modal.is_none() {
            self.mouse = p;
        }
        self.last = p;
        self.vx = p[0];
        self.mv = 0.0;
        let m = e.modifiers;
        // Blender's rule for every drag: right-click while holding cancels it (the value goes back), letting go confirms it.
        if e.button == MouseButton::Right && self.cancel_drag() {
            return;
        }
        let fly_was = self.fly;
        if e.button != MouseButton::Left {
            self.fly = false;
        }
        if self.modal.is_some() {
            if e.button == MouseButton::Left {
                self.modal_confirm(false);
            } else if e.button == MouseButton::Right {
                self.modal_cancel();
            }
            return;
        }
        let vp = self.vp.filter(|v| inr(*v, p));
        // Alt+click in Edit Mode: select the loop through the edge under the mouse (Alt+LMB no longer orbits).
        if e.button == MouseButton::Left && m.alt && !m.control && !m.platform {
            if let Some(area) = vp {
                if self.editing() && !self.sculpt {
                    self.edit_loop_click(area, p, m.shift);
                }
            }
            return;
        }
        if e.button == MouseButton::Left && !m.alt {
            let found = self.hits.iter().rev().find(|(r, _)| inr(*r, p)).map(|h| h.1);
            if let Some(a) = found {
                self.do_act(a, p, cx);
                return;
            }
            // A click anywhere else only closes the select tool list.
            if fly_was {
                self.fly = false;
                return;
            }
            let Some(area) = vp else { return };
            if self.gizmo_on(area) {
                let g = self.gizmo_center(area);
                for a in self.gizmo_axes(area).iter().rev() {
                    if (a.x - p[0]).hypot(a.y - p[1]) <= a.r {
                        self.gz_axis = Some(a.d);
                        self.drag = Some(Drag::Giz);
                        return;
                    }
                }
                if (g[0] - p[0]).hypot(g[1] - p[1]) <= 32.0 {
                    self.gz_axis = None;
                    self.drag = Some(Drag::Giz);
                    return;
                }
            }
            if matches!(self.tool, 9..=11) && !self.sculpt {
                // Select Box / Circle / Lasso: in Object Mode and in Edit Mode (`regionsel.rs`).
                self.region_down(area, p, m.shift, m.control || m.platform);
            } else if self.tool == 1 && !self.sculpt {
                // 3D Cursor (also in Edit Mode): press places it on the surface under the mouse, dragging moves it.
                if let Some(q) = self.cursor_target(area, p) {
                    self.cursor = q;
                }
                self.drag = Some(Drag::Cursor);
            } else if self.editing() {
                self.drag = Some(Drag::Box(p, m.shift));
            } else if self.sculpt {
                if self.sculpt_ok() {
                    self.ed.checkpoint();
                    self.drag = Some(Drag::Sculpt);
                    self.stroke = Some(forge_geometry::brush_stroke::StrokeSpacer::new(p));
                    self.sculpt_at(area, p, [0.0, 0.0]);
                }
            } else if self.tool == 6 {
                self.ann.push(vec![p]);
                self.drag = Some(Drag::Annot);
            } else if self.tool == 7 {
                if let Some(q) = self.unproject(area, p) {
                    if self.meas.len() >= 2 {
                        self.meas.clear();
                    }
                    self.meas.push(q);
                }
            } else if self.tool == 8 {
                if let Some(q) = self.unproject(area, p) {
                    self.add_mesh([q[0], q[1], 0.0]);
                }
            } else {
                let hit = self.pick(area, p);
                self.select_slot(hit);
            }
            return;
        }
        if vp.is_some() && e.button == MouseButton::Middle {
            self.drag = Some(if m.shift { Drag::Pan } else if m.control || m.platform { Drag::Zoom } else { Drag::Orbit });
            if matches!(self.drag, Some(Drag::Orbit)) && self.view.cam {
                let (y, pi, _) = self.cam_orient();
                self.view.yaw = y;
                self.view.pit = pi;
            }
        }
    }

    pub(crate) fn on_move(&mut self, e: &MouseMoveEvent) {
        let p = [f32::from(e.position.x) / self.ui, f32::from(e.position.y) / self.ui];
        // The pointer only counts over the benchmark panel (hover on the Stop button); elsewhere it is parked so the
        // viewport does no hover work that would be measured.
        if self.live_running() {
            self.last = p;
            self.mouse = if inr(self.live.panel, p) { p } else { [-1000.0; 2] };
            return;
        }
        let (dx, dy) = (p[0] - self.last[0], p[1] - self.last[1]);
        // Shift = fine control, like Blender: movement counts a tenth while it is held, and what was moved
        // stays (letting go does not jump). A running tool reads this slower mouse (`self.mouse`) and a
        // slider / number drag reads `self.vx`; the real pointer is `p`.
        // Shift+D starts its move with Shift still down: that Shift is not a fine-control press, so it only counts
        // once it has been let go and pressed again (`fine_wait`).
        if !e.modifiers.shift {
            self.fine_wait = false;
        }
        let k = if e.modifiers.shift && !self.fine_wait { FINE_SCALE } else { 1.0 };
        self.mouse = if self.modal.is_some() { [self.mouse[0] + dx * k, self.mouse[1] + dy * k] } else { p };
        self.vx += dx * k;
        self.slide_alt = e.modifiers.alt;
        self.last = p;
        self.mv += dx.abs() + dy.abs();
        if e.pressed_button.is_none() && self.drag.is_some() {
            self.drag = None;
        }
        if self.modal.is_some() {
            self.modal_update();
            return;
        }
        match self.drag {
            Some(Drag::Orbit) => self.orbit(dx, dy),
            Some(Drag::Giz) => {
                if self.mv >= 4.0 {
                    self.orbit(dx, dy);
                }
            }
            Some(Drag::Pan) => {
                if let Some(a) = self.vp {
                    let pr = self.proj(a);
                    let b = basis(self.view.yaw, self.view.pit);
                    let k = self.view.dist / pr.fp;
                    self.view.cam = false;
                    for i in 0..3 {
                        self.view.t[i] += (-b.r[i] * dx + b.u[i] * dy) * k;
                    }
                }
            }
            Some(Drag::Zoom) => {
                self.view.cam = false;
                self.view.zoom = (self.view.zoom * (-dy * 0.008).exp()).clamp(0.05, ZOOM_MAX);
            }
            Some(Drag::Sculpt) => {
                if let Some(a) = self.vp {
                    self.sculpt_move(a, p, [dx, dy]);
                }
            }
            Some(Drag::Annot) => {
                if let Some(s) = self.ann.last_mut() {
                    if s.last().is_none_or(|l| (l[0] - p[0]).hypot(l[1] - p[1]) > 2.0) {
                        s.push(p);
                    }
                }
            }
            Some(Drag::Slide(k, lo, hi, dec, x, w)) => self.slide_set(k, lo, hi, dec, x, w, self.vx),
            Some(Drag::Num(kind, ax, v0, x0)) => {
                let speed = match kind { 0 => 0.02, 1 => 0.5, _ => 0.01 };
                self.num_set(kind, ax as usize, v0 + (self.vx - x0) * speed);
            }
            Some(Drag::Scrub(tr, ppf)) => self.set_frame(((p[0] - tr) / ppf - 18.5).round() as i32),
            Some(Drag::Circle(sub)) => {
                if let Some(a) = self.vp {
                    self.circle_drag(a, p, sub);
                }
            }
            Some(Drag::Lasso) => self.lasso_drag(p),
            Some(Drag::Cursor) => {
                if let Some(a) = self.vp {
                    if let Some(q) = self.cursor_target(a, p) {
                        self.cursor = q;
                    }
                }
            }
            Some(Drag::ModRow(i)) => self.mod_drag(i, p[1]),
            Some(Drag::ModSlide(i, x, w, _)) => self.mod_slide_to(i, x, w, self.vx),
            Some(Drag::Box(..)) | Some(Drag::Row(_)) | None => {}
        }
    }

    /// Right-click during a held drag: put back what it changed and drop it. Drags that apply only on release (box select, an
    /// outliner row) are just dropped. Orbit / pan / zoom and the tool strokes are not cancelled. Returns whether a drag was cancelled.
    pub(crate) fn cancel_drag(&mut self) -> bool {
        match self.drag {
            Some(Drag::Slide(k, ..)) => match self.slide_orig.take() {
                Some(v) => self.sv(k, v),
                None => drop(self.pv.remove(k)),
            },
            Some(Drag::Num(..)) => {
                if let Some(before) = self.tl.cancel_open(&mut self.proj) {
                    self.apply_snap(before);
                }
            }
            Some(Drag::Scrub(..)) => self.set_frame(self.scrub_orig),
            Some(Drag::ModSlide(i, _, _, old)) => self.mod_set_level(i, old),
            Some(Drag::ModRow(_)) => {
                if let Some((mods, sel)) = self.mod_orig.take() {
                    self.mods = mods;
                    self.mod_sel = sel;
                    self.multires_changed();
                }
            }
            Some(Drag::Box(..)) | Some(Drag::Row(_)) => {}
            _ => return false,
        }
        self.drag = None;
        self.say("Cancelled");
        true
    }

    pub(crate) fn orbit(&mut self, dx: f32, dy: f32) {
        self.view.cam = false;
        self.view.ortho = false;
        let sg = if self.view.pit.cos() < 0.0 { -1.0 } else { 1.0 };
        self.view.yaw -= dx * 0.0075 * sg;
        self.view.pit += dy * 0.0075;
    }

    pub(crate) fn on_up(&mut self, e: &MouseUpEvent) {
        self.hold = None;
        // The select tool list was opened by holding the button: letting go over one of its rows picks it.
        if self.fly {
            if let Some(Act::SelPick(id)) = self.hits.iter().rev().find(|(r, _)| inr(*r, self.mouse)).map(|h| h.1) {
                self.fly = false;
                self.pick_sel_tool(id);
                return;
            }
        }
        let ctrl = e.modifiers.control || e.modifiers.platform;
        if let Some(Drag::Box(start, shift)) = self.drag {
            self.drag = None;
            if let Some(area) = self.vp {
                self.region_release(area, Drag::Box(start, shift), start, shift, ctrl);
            }
            return;
        }
        if matches!(self.drag, Some(Drag::Lasso)) {
            self.drag = None;
            if let Some(area) = self.vp {
                let start = self.lasso.first().copied().unwrap_or(self.mouse);
                self.region_release(area, Drag::Lasso, start, e.modifiers.shift, ctrl);
            }
            self.lasso.clear();
            return;
        }
        if matches!(self.drag, Some(Drag::Circle(_))) {
            self.drag = None;
            return;
        }
        if let Some(Drag::Row(i)) = self.drag {
            self.drag = None;
            if self.mv >= 4.0 {
                self.outliner_drop(i, self.mouse);
            }
            return;
        }
        if let Some(Drag::Giz) = self.drag {
            if self.mv < 4.0 {
                if let Some(d) = self.gz_axis.take() {
                    self.snap_view(d);
                }
            }
        }
        if matches!(self.drag, Some(Drag::Sculpt)) {
            self.stroke = None;
            // A stroke only moves points: write just the positions (no whole-mesh conversion on release).
            if let Err(e) = self.tl.commit_positions(&mut self.ed, &mut self.proj, "Sculpt") {
                self.say(format!("Sculpt: {e}"));
            }
            self.multires_stroke_end();
        }
        self.drag = None;
    }

    pub(crate) fn on_scroll(&mut self, e: &ScrollWheelEvent) {
        if self.live_running() {
            return;
        }
        let p = [f32::from(e.position.x) / self.ui, f32::from(e.position.y) / self.ui];
        let dy = f32::from(e.delta.pixel_delta(px(16.0)).y);
        let m = e.modifiers;
        // Wheel while Select Circle is held down: change its radius.
        if matches!(self.drag, Some(Drag::Circle(_))) {
            if dy != 0.0 {
                self.circle_wheel(dy > 0.0);
            }
            return;
        }
        if self.modal.as_ref().is_some_and(|m| m.pre.is_some()) {
            if dy != 0.0 {
                self.modal_step(if dy > 0.0 { 1 } else { -1 });
            }
            return;
        }
        if self.out_rect.is_some_and(|r| inr(r, p)) {
            if dy != 0.0 {
                self.outliner_scroll(dy > 0.0);
            }
            return;
        }
        if self.clipboard.rect.is_some_and(|r| inr(r, p)) {
            if dy != 0.0 {
                self.clipboard.scroll_by(dy > 0.0);
            }
            return;
        }
        if m.alt {
            if dy != 0.0 {
                self.set_frame(self.frame + if dy < 0.0 { 1 } else { -1 });
            }
            return;
        }
        if self.vp.is_some_and(|v| inr(v, p)) && dy != 0.0 {
            let zmax = ZOOM_MAX;
            let v = &mut self.view;
            v.cam = false;
            if m.control || m.shift {
                let b = basis(v.yaw, v.pit);
                let ax = if m.control { b.r } else { b.u };
                let k = -dy * v.dist * 0.002 / v.zoom;
                for i in 0..3 {
                    v.t[i] += ax[i] * k;
                }
            } else {
                v.zoom = (v.zoom * (dy * 0.0052).exp()).clamp(0.05, zmax);
            }
        }
    }

    pub(crate) fn on_key(&mut self, e: &KeyDownEvent, cx: &mut App) {
        let k = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let ctrl = m.control || m.platform;
        let rep = e.is_held;
        // The live benchmark owns the keyboard while it runs: Esc / F9 end it, everything else is ignored.
        if self.live_running() {
            if matches!(k, "escape" | "f9") && !rep {
                self.live_stop("Benchmark stopped - your scene is back");
            }
            return;
        }
        if self.modal.is_some() && self.slide_alt != m.alt {
            self.slide_alt = m.alt;
            self.modal_update();
        }
        if let Some((slot, buf)) = self.rename.as_mut() {
            match k {
                "escape" => self.rename = None,
                "enter" => {
                    let (slot, name) = (*slot, buf.trim().to_string());
                    self.rename = None;
                    self.rename_slot(slot, name);
                }
                "backspace" => {
                    buf.pop();
                }
                _ if !ctrl && !m.alt => {
                    if let Some(t) = e.keystroke.key_char.as_deref().filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
                        if buf.chars().count() < 48 {
                            buf.push_str(t);
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if k == "f2" && !rep && self.modal.is_none() {
            if let Some(i) = self.sel.filter(|i| self.exists(*i)) {
                self.rename = Some((i, self.obj_name(i)));
            }
            return;
        }
        if self.modal.is_some() {
            match k {
                "escape" => self.modal_cancel(),
                "enter" | "space" => self.modal_confirm(true),
                "up" | "=" | "+" => self.modal_step(1),
                "down" | "-" => self.modal_step(-1),
                // G G in Edit Mode (Blender): a second G while a plain move runs turns it into Edge Slide (Vertex Slide in vertex mode).
                "g" if !rep && self.edit && !ctrl && !m.alt && self.modal.as_ref().is_some_and(|m| !m.obj && m.mode == 'g' && m.pre.is_none() && m.back.is_none() && m.ax < 0) => {
                    self.modal_end(false);
                    self.start_slide();
                }
                // Tab in a slide: switch edges <-> surface and keep it for the rest of this slide (Alt only flips it while held).
                "tab" if !rep && self.modal.as_ref().and_then(|m| m.pre.as_ref()).is_some_and(|p| matches!(p.kind, 'e' | 'v')) => {
                    self.slide_surface = !self.slide_surface;
                    self.modal_update();
                }
                // E / F in a loop cut: Even (same distance from one side on every quad) and Flipped (the other side).
                "e" | "f" if !rep && !ctrl && self.modal.as_ref().and_then(|m| m.pre.as_ref()).is_some_and(|p| p.kind == 'l') => {
                    if let Some(p) = self.modal.as_mut().and_then(|m| m.pre.as_mut()) {
                        if k == "e" { p.even = !p.even } else { p.flip = !p.flip }
                    }
                    self.edit_op_update();
                }
                "x" | "y" | "z" if !rep && self.modal.as_ref().is_some_and(|m| m.pre.is_none()) => {
                    let a = ["x", "y", "z"].iter().position(|q| *q == k).unwrap_or(0) as i32;
                    if let Some(mo) = self.modal.as_mut() {
                        mo.ax = if mo.ax == a { -1 } else { a };
                    }
                    self.modal_update();
                }
                _ => {}
            }
            return;
        }
        // The Merge popup (M): its letter runs an item, Enter the one under the mouse (At Center when none is).
        if matches!(self.menu, Some((MERGE_MENU, _, _))) && !ctrl && !m.alt && !rep {
            let hovered = self.hits.iter().rev().find(|(r, _)| inr(*r, self.mouse)).and_then(|(_, a)| if let Act::Cmd(c) = a { Some(*c) } else { None });
            let pick = if k == "enter" { Some(hovered.unwrap_or(MERGE_ITEMS[0].2)) } else { MERGE_ITEMS.iter().find(|i| i.1.to_string() == k).map(|i| i.2) };
            if let Some(cmd) = pick {
                self.menu = None;
                self.exec(cmd, cx);
                return;
            }
        }
        if k == "escape" {
            if matches!(self.drag, Some(Drag::Lasso | Drag::Circle(_))) {
                self.drag = None;
                self.lasso.clear();
            }
            if self.fly {
                self.fly = false;
            } else if self.menu.is_some() || self.help {
                self.menu = None;
                self.help = false;
            } else if self.playing != 0 {
                self.playing = 0;
            }
            return;
        }
        let over_vp = self.vp.is_some_and(|v| inr(v, self.mouse));
        if ctrl && m.alt && !rep {
            match k {
                "=" | "+" => return self.ui_step(1),
                "-" => return self.ui_step(-1),
                "0" => return self.ui_step(0),
                _ => {}
            }
        }
        if ctrl && !m.alt {
            match k {
                "z" if !rep => {
                    if m.shift { self.redo_step() } else { self.undo_step() }
                }
                "s" if !rep => self.save_cmd(m.shift, cx),
                "o" if !rep => self.open_cmd(cx),
                "n" if !rep => self.new_cmd(),
                "b" if !rep && over_vp && self.edit => self.edit_op_start('b'),
                "r" if !rep && m.shift && over_vp && self.edit => self.replace_copies_selected(),
                "r" if !rep && over_vp && self.edit => self.edit_op_start('l'),
                "l" if !rep && over_vp && self.edit && m.shift => self.select_rings(false),
                "l" if !rep && over_vp && self.edit => self.select_linked(),
                "x" if !rep && over_vp && self.edit => self.dissolve_selected(),
                "c" if !rep && m.shift && over_vp && self.edit => self.select_copies_selected(),
                "c" if !rep && over_vp && self.edit => self.copy_detail_selected(),
                "v" if !rep && m.shift && self.edit => self.toggle_clipboard(),
                "v" if !rep && over_vp && self.edit => self.paste_detail_selected(),
                "e" if !rep && over_vp && self.edit => self.adjust_crease(if m.shift { -0.1 } else { 0.1 }),
                "+" | "=" | "add" if !rep && over_vp && self.edit => self.select_grow(true),
                "-" | "subtract" | "minus" if !rep && over_vp && self.edit => self.select_grow(false),
                "pagedown" => self.switch_tab((self.tab + 1) % 5),
                "pageup" => self.switch_tab((self.tab + 4) % 5),
                _ => {}
            }
            if over_vp && matches!(k, "1" | "3" | "7") {
                self.snap_view(match k { "1" => [0., 1., 0.], "3" => [-1., 0., 0.], _ => [0., 0., -1.] });
            }
            let _ = cx;
            return;
        }
        match k {
            "f1" => self.help = !self.help,
            "/" if m.shift => self.help = !self.help,
            "f12" => self.exec(Cmd::Render, cx),
            "f9" if !rep => self.exec(Cmd::LiveBench, cx),
            "space" if !rep => self.playing = if self.playing != 0 { 0 } else if m.shift { -1 } else { 1 },
            "[" => self.set_frame(self.frame - 1),
            "]" => self.set_frame(self.frame + 1),
            "up" if !m.shift => self.set_frame(self.frame + 10),
            "down" if !m.shift => self.set_frame(self.frame - 10),
            "left" if m.shift => self.set_frame(1),
            "right" if m.shift => self.set_frame(250),
            "i" if !rep && self.edit && over_vp => self.edit_op_start('i'),
            "f" if !rep && self.edit && over_vp && !m.shift && !m.alt && self.modal.is_none() => self.fill_selected(),
            "t" if !rep && self.edit && over_vp && !m.shift && !ctrl => self.start_slide(),
            "m" if !rep && self.edit && over_vp && !m.shift && !ctrl => self.open_merge_menu(),
            "m" if !rep && self.edit && over_vp && m.shift && !ctrl => self.merge_by_distance_selected(),
            "i" if !rep && !self.edit => self.toggle_key(),
            "q" if !rep => {
                // The select button counts as one tool: from any select tool Q goes on to the next row, and coming round it shows the one used last.
                let cur = if is_sel_tool(self.tool) { 0 } else { self.tool };
                let k = TOOLS.iter().position(|t| t.0 == cur).unwrap_or(0);
                let next = TOOLS[(k + 1) % TOOLS.len()].0;
                self.tool = if next == 0 { self.sel_grp } else { next };
            }
            // W: Select -> Select Box -> Select Circle -> Select Lasso (Blender's W).
            "w" if !rep && over_vp && !m.shift && !m.alt && !self.sculpt => {
                let next = match SEL_TOOLS.iter().position(|t| t.0 == self.tool) {
                    Some(k) => SEL_TOOLS[(k + 1) % SEL_TOOLS.len()].0,
                    None => self.sel_grp,
                };
                self.pick_sel_tool(next);
            }
            "tab" if m.shift => self.exec(Cmd::Snap, cx),
            "tab" if !rep => {
                if self.edit || self.sculpt {
                    self.set_mode(0);
                } else if self.sel == Some(self.mesh_slot) {
                    self.set_mode(1);
                } else {
                    self.sel_next();
                }
            }
            "a" if m.alt && !self.edit && !rep => {
                self.sel = None;
                self.sel_more.clear();
            }
            "h" if !rep => {
                if m.alt {
                    self.set_visible("Unhide All", |_| Some(true));
                } else if m.shift {
                    self.exec(Cmd::HideUns, cx);
                } else {
                    self.exec(Cmd::HideSel, cx);
                }
            }
            _ => {}
        }
        if !over_vp || m.control {
            return;
        }
        let Some(area) = self.vp else { return };
        if m.alt && !m.shift {
            match k {
                "g" => self.clear_xf(0),
                "r" => self.clear_xf(1),
                "s" => self.clear_xf(2),
                "z" => self.view.xray = !self.view.xray,
                "a" if self.edit => self.ed.select = Selection::none(self.ed.mesh.pos.len()),
                _ => {}
            }
            return;
        }
        if m.alt && m.shift && k == "z" {
            self.view.overlays = !self.view.overlays;
            return;
        }
        if m.shift {
            match k {
                "z" => self.view.shading = if self.view.shading == 0 { 1 } else { 0 },
                "g" if !rep => self.toggle_gpu_solid(),
                "p" if !rep => self.toggle_patch_surface(),
                "e" if !rep && self.edit => self.toggle_crease(),
                "d" if !rep => {
                    self.duplicate_sel();
                    // The move it started must not be slowed by the Shift that was pressed for Shift+D.
                    self.fine_wait = self.modal.is_some();
                }
                "v" if !rep && self.edit => self.edit_op_start('v'),
                "l" if !rep && self.edit => self.select_loops(),
                "c" => {
                    self.cursor = [0.0; 3];
                    self.view.t = [0.0; 3];
                    self.view.zoom = 1.0;
                }
                _ => {}
            }
            return;
        }
        if self.sculpt {
            let b = match k { "x" => Some(0), "c" => Some(1), "g" => Some(2), "s" => Some(3), _ => None };
            if let Some(b) = b {
                self.brush = b;
                self.say(BRUSHES[b]);
                return;
            }
        } else {
            match k {
                "g" if !rep => return self.modal_start('g'),
                "r" if !rep => return self.modal_start('r'),
                "s" if !rep => return self.modal_start('s'),
                "e" if !rep && self.edit => return self.extrude_sel(),
                _ => {}
            }
        }
        match k {
            "o" if self.edit => {
                let v = self.gv("prop_on", 0.0);
                self.sv("prop_on", 1.0 - v);
                self.say(if v > 0.5 { "Proportional Editing Off" } else { "Proportional Editing On" });
            }
            "a" if !self.edit && !self.sculpt && !rep => self.select_all_objects(),
            "a" if self.edit => self.ed.select = Selection::from_verts(&self.edit_mesh(), vec![true; self.ed.mesh.pos.len()]),
            // Edit Mode: 1 / 2 / 3 pick the select mode (also as typed unshifted on AZERTY: & é ").
            "1" | "&" if self.edit && !rep => self.set_select_mode(SelectMode::Vertex),
            "2" | "é" if self.edit && !rep => self.set_select_mode(SelectMode::Edge),
            "3" | "\"" if self.edit && !rep => self.set_select_mode(SelectMode::Face),
            "1" => self.snap_view([0., -1., 0.]),
            "3" => self.snap_view([1., 0., 0.]),
            "7" => self.snap_view([0., 0., 1.]),
            "5" => {
                self.view.ortho = !self.view.ortho;
                self.view.cam = false;
            }
            "0" => self.toggle_cam(),
            "." => self.frame_selected(),
            "home" => self.exec(Cmd::ResetView, cx),
            "=" | "+" => {
                self.view.cam = false;
                self.view.zoom = (self.view.zoom * 1.25).min(80.0);
            }
            "-" => {
                self.view.cam = false;
                self.view.zoom = (self.view.zoom * 0.8).max(0.05);
            }
            "x" | "delete" if !self.edit && !self.sculpt => self.delete_sel(),
            _ => {}
        }
        let _ = area;
    }
}

impl Blender {
    pub(crate) fn on_key_up(&mut self, e: &KeyUpEvent) {
        // Letting go of Alt in a slide flips the constraint back (Alt is the hold-to-switch key).
        if self.modal.is_some() && self.slide_alt != e.keystroke.modifiers.alt {
            self.slide_alt = e.keystroke.modifiers.alt;
            self.modal_update();
        }
    }
}
