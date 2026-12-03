//! The clipboard history of Ctrl C / Ctrl V in Edit Mode.
//!
//! Every Ctrl C keeps the copied patch (a `forge_geometry::Detail`) in a list, newest first, so edits
//! made earlier can be pasted again later. The panel sits at the right of the viewport in Edit Mode
//! (**Ctrl Shift V**, Edit > Clipboard): a large picture of the active entry, what it is (faces, corners,
//! recessed / raised) and whether it fits the faces selected now, a Paste button, and the history as rows
//! with a thumbnail each. Click a row to make it the active entry (Ctrl V pastes it), the x forgets it,
//! the wheel scrolls a long list. The history is kept in `clipboard.json` (see `store_path`) so it is
//! still there after a restart. The list logic itself (`ClipHistory`) is headless and tested in
//! `forge-geometry`; this file is the picture and the buttons.

use std::path::PathBuf;

use forge_geometry::{ClipHistory, DetailInfo, DetailPreview};

use crate::prelude::*;

const PANEL_W: f32 = 196.0;
const ROW_H: f32 = 40.0;

pub(crate) struct Clipboard {
    pub(crate) hist: ClipHistory,
    /// The picture and numbers of every entry of `hist`, in the same order (rebuilt after each change).
    pics: Vec<(DetailPreview, DetailInfo)>,
    pub(crate) open: bool,
    /// First history row shown.
    scroll: usize,
    /// Where the panel was drawn last frame (the wheel scrolls it while the mouse is over it).
    pub(crate) rect: Option<R4>,
    path: Option<PathBuf>,
    /// The shape whose copies Select Copies last looked for (what Replace Copies will swap out), its picture,
    /// and how many copies it found. Not kept between runs: it describes the mesh as it was then.
    pattern: Option<forge_geometry::Detail>,
    pattern_pic: Option<(DetailPreview, DetailInfo)>,
    found: usize,
}

/// `%APPDATA%\Sage\clipboard.json` on Windows, `~/.config/Sage/clipboard.json` elsewhere.
fn store_path() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("Sage").join("clipboard.json"))
}

impl Clipboard {
    /// Starts with whatever the last run kept (nothing when there is no file or it is unreadable).
    pub(crate) fn load() -> Self {
        let path = store_path();
        let hist = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| ClipHistory::from_json(&t)).unwrap_or_default();
        let mut c = Clipboard { hist, pics: vec![], open: false, scroll: 0, rect: None, path, pattern: None, pattern_pic: None, found: 0 };
        c.rebuild();
        c
    }

    fn rebuild(&mut self) {
        self.pics = self.hist.items.iter().map(|i| (i.detail.preview(), i.detail.info())).collect();
    }

    /// Best effort: a history that cannot be written is only lost at the next start.
    fn save(&self) {
        let Some(p) = &self.path else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, self.hist.to_json()).is_ok() {
            let _ = std::fs::rename(&tmp, p);
        }
    }

    /// Ctrl C: keeps the detail and makes it the active entry. Returns its name and whether it is new.
    pub(crate) fn copy(&mut self, d: forge_geometry::Detail) -> (String, bool) {
        let fresh = self.hist.push(d);
        self.scroll = 0;
        self.rebuild();
        self.save();
        (self.hist.items[0].name.clone(), fresh)
    }

    fn set_pattern(&mut self, d: forge_geometry::Detail, found: usize) {
        self.pattern_pic = Some((d.preview(), d.info()));
        self.pattern = Some(d);
        self.found = found;
    }

    pub(crate) fn pick(&mut self, i: usize) -> Option<String> {
        self.hist.pick(i).then(|| self.hist.items[i].name.clone())
    }

    pub(crate) fn remove(&mut self, i: usize) {
        self.hist.remove(i);
        self.rebuild();
        self.save();
    }

    pub(crate) fn clear(&mut self) {
        self.hist.clear();
        self.scroll = 0;
        self.rebuild();
        self.save();
    }

    pub(crate) fn scroll_by(&mut self, down: bool) {
        self.scroll = if down { self.scroll + 1 } else { self.scroll.saturating_sub(1) };
    }
}

fn depth_label(depth: f32) -> String {
    if depth.abs() < 0.02 {
        "flat".to_string()
    } else if depth < 0.0 {
        format!("recessed {:.0}%", -depth * 100.0)
    } else {
        format!("raised {:.0}%", depth * 100.0)
    }
}

fn shade_col(s: f32) -> Hsla {
    let f = |b: f32| (b * s).clamp(0.0, 255.0) as u32;
    c((f(143.0) << 16) | (f(176.0) << 8) | f(216.0))
}

/// Draws a copied patch inside `r` (square-fitted, centred): faces far to near, their edges, the outline.
fn draw_preview(d: &mut Dl, r: R4, pv: &DetailPreview, big: bool) {
    let (cx, cy) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    let half = r[2].min(r[3]) / 2.0 - if big { 6.0 } else { 2.0 };
    let at = |q: &[f32; 2]| [cx + q[0] * half, cy + q[1] * half];
    let edge = c(0x0e1218);
    for f in &pv.faces {
        let pts: Vec<[f32; 2]> = f.pts.iter().map(at).collect();
        d.poly(&pts, shade_col(f.shade));
        let segs: Vec<[f32; 4]> = (0..pts.len()).map(|k| {
            let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
            [a[0], a[1], b[0], b[1]]
        }).collect();
        d.lines(&segs, if big { 0.9 } else { 0.6 }, edge);
    }
    let o: Vec<[f32; 2]> = pv.outline.iter().map(at).collect();
    let segs: Vec<[f32; 4]> = (0..o.len()).map(|k| {
        let (a, b) = (o[k], o[(k + 1) % o.len()]);
        [a[0], a[1], b[0], b[1]]
    }).collect();
    d.lines(&segs, if big { 1.6 } else { 1.0 }, c(0xe8a04c));
}

fn cross_icon(d: &mut Dl, m: [f32; 2], col: Hsla) {
    d.lines(&[[m[0] - 3.0, m[1] - 3.0, m[0] + 3.0, m[1] + 3.0], [m[0] - 3.0, m[1] + 3.0, m[0] + 3.0, m[1] - 3.0]], 1.2, col);
}

impl Blender {
    pub(crate) fn toggle_clipboard(&mut self) {
        self.clipboard.open = !self.clipboard.open;
        if self.clipboard.open && !self.edit {
            self.say("The clipboard shows in Edit Mode");
        }
    }

    /// Selects every piece of the mesh that is a copy of `shape` (see `EditMesh::find_detail_copies`) and
    /// remembers `shape` as what Replace Copies will swap out. Which of them follow is then up to the user:
    /// a piece with a face left unselected is left alone.
    fn select_copies_of(&mut self, shape: forge_geometry::Detail) {
        let mesh = self.edit_mesh();
        let copies = mesh.find_detail_copies(&shape);
        let n = copies.len();
        self.clipboard.set_pattern(shape, n);
        self.clipboard.open = true;
        if n == 0 {
            return self.say("No copies of that shape found (a piece reshaped by hand no longer counts as a copy)");
        }
        let faces: BTreeSet<usize> = copies.iter().flat_map(|c| c.faces.iter().copied()).collect();
        self.ed.mode = SelectMode::Face;
        self.ed.select = Selection::from_faces(&mesh, &faces);
        self.say(format!("Found {n} cop{}: Shift-click a face of a piece to leave it out, then Replace Copies", if n == 1 { "y" } else { "ies" }));
    }

    /// Ctrl Shift C: the selected patch is the shape; selects it and all its copies.
    pub(crate) fn select_copies_selected(&mut self) {
        if !self.edit {
            return self.say("Select Copies works in Edit Mode");
        }
        if self.modal.is_some() {
            return;
        }
        match self.edit_mesh().copy_detail(&self.ed.select.faces) {
            Err(_) => self.say("Select Copies: select one piece (a patch of faces) first"),
            Ok(d) => self.select_copies_of(d),
        }
    }

    /// The find button of a history row: the copies of that entry's shape.
    pub(crate) fn select_copies_of_entry(&mut self, i: usize) {
        if !self.edit {
            return self.say("Select Copies works in Edit Mode");
        }
        if let Some(d) = self.clipboard.hist.items.get(i).map(|c| c.detail.clone()) {
            self.select_copies_of(d);
        }
    }

    /// Ctrl Shift R: every copy of the found shape whose faces are ALL selected is replaced by the active
    /// clipboard entry, welded to the piece's own outline. One undo step; the new pieces end up selected.
    pub(crate) fn replace_copies_selected(&mut self) {
        if !self.edit {
            return self.say("Replace Copies works in Edit Mode");
        }
        if self.modal.is_some() {
            return;
        }
        let Some(old) = self.clipboard.pattern.clone() else { return self.say("Replace Copies: select one old piece and press Ctrl Shift C first") };
        let Some(item) = self.clipboard.hist.current().cloned() else { return self.say("Replace Copies: copy the new shape first (Ctrl C)") };
        if item.detail == old {
            return self.say("Replace Copies: the active clipboard entry is the shape being replaced; pick the new one");
        }
        let mut mesh = self.edit_mesh();
        let copies = mesh.find_detail_copies(&old);
        let chosen: Vec<forge_geometry::DetailCopy> = copies.iter().filter(|c| c.faces.is_subset(&self.ed.select.faces)).cloned().collect();
        let left = copies.len() - chosen.len();
        if chosen.is_empty() {
            return self.say(if copies.is_empty() { "Replace Copies: no copies of the old shape left in the mesh" } else { "Replace Copies: no copy is fully selected (Ctrl Shift C selects them all)" });
        }
        match mesh.replace_detail_copies(&chosen, &item.detail) {
            Err(e) => self.say(e),
            Ok((ids, skipped)) => {
                self.ed.checkpoint();
                self.ed.mode = SelectMode::Face;
                let faces: BTreeSet<usize> = ids.iter().copied().collect();
                self.put_edit_mesh(mesh, &[], &faces);
                self.commit_edit("Replace Copies", None);
                self.clipboard.found = left + skipped;
                let n = chosen.len() - skipped;
                self.say(format!("Replaced {n} with {}; {} left as they were", item.name, left + skipped));
            }
        }
    }

    /// How many of the selected faces the active entry fits (same corner count), and how many are selected.
    fn clip_fit(&self, corners: usize) -> (usize, usize) {
        let sel = &self.ed.select.faces;
        let fit = sel.iter().filter(|f| self.ed.mesh.faces.get(**f).is_some_and(|x| x.len() == corners)).count();
        (fit, sel.len())
    }

    pub(crate) fn draw_clipboard(&mut self, d: &mut Dl, area: R4) {
        self.clipboard.rect = None;
        if !self.clipboard.open || !self.edit || area[2] < 420.0 || area[3] < 420.0 {
            return;
        }
        let top = if area[3] >= 580.0 { 164.0 } else { 8.0 };
        let ph = (area[3] - top - 8.0).min(500.0);
        let r = [area[0] + area[2] - PANEL_W - 8.0, area[1] + top, PANEL_W, ph];
        self.clipboard.rect = Some(r);
        let (rx, ry, pw) = (r[0], r[1], r[2]);
        let n = self.clipboard.hist.items.len();
        d.rect(r, 6.0, ca(0x181818, 0.95));
        d.frame(r, 6.0, 1.0, c(0x444444));
        d.hit(r, Act::CloseMenu); // the panel swallows clicks so they never reach the mesh behind it
        d.text(rx + 10.0, ry + 13.0, "Clipboard", 10.5, c(0xffffff), 0);
        d.text(rx + 72.0, ry + 13.0, &format!("{n}"), 9.5, c(0x9a9a9a), 0);
        let close = [rx + pw - 22.0, ry + 5.0, 16.0, 16.0];
        if self.hov(close) {
            d.rect(close, 3.0, c(0x3a3a3a));
        }
        cross_icon(d, [close[0] + 8.0, close[1] + 8.0], c(0xcccccc));
        d.hit(close, Act::Cmd(Cmd::Clipboard));
        d.tip(close, "Close (Ctrl Shift V)");
        if n == 0 {
            for (k, t) in ["Nothing copied yet", "Select a patch of faces", "(an inset, a panel...)", "and press Ctrl C.", "Every copy is kept here."].iter().enumerate() {
                d.text(rx + pw / 2.0, ry + 60.0 + k as f32 * 15.0, t, if k == 0 { 10.5 } else { 9.5 }, if k == 0 { c(0xdddddd) } else { c(0x9a9a9a) }, 1);
            }
            return;
        }
        let clear = [rx + pw - 70.0, ry + 5.0, 44.0, 16.0];
        d.rect(clear, 3.0, if self.hov(clear) { c(0x5a3030) } else { c(0x2b2b2b) });
        d.text(clear[0] + clear[2] / 2.0, clear[1] + 8.0, "Clear", 9.0, c(0xdddddd), 1);
        d.hit(clear, Act::ClipClear);
        d.tip(clear, "Forget every copied detail");

        let active = self.clipboard.hist.active.min(n - 1);
        let (pv, info) = &self.clipboard.pics[active];
        // the large preview of the active entry
        let big = [rx + 8.0, ry + 28.0, pw - 16.0, 118.0];
        d.rect(big, 4.0, c(0x232323));
        d.frame(big, 4.0, 1.0, c(0x3a3a3a));
        draw_preview(d, big, pv, true);
        d.text(rx + 10.0, ry + 158.0, &self.clipboard.hist.items[active].name, 10.5, c(0xffffff), 0);
        d.text(rx + 10.0, ry + 171.0, &format!("{} faces  ·  {} corners  ·  {}", info.faces, info.corners, depth_label(info.depth)), 9.0, c(0xaaaaaa), 0);
        let (fit, sel) = self.clip_fit(info.corners);
        let (msg, col) = if sel == 0 {
            ("Select faces to paste onto".to_string(), c(0x9a9a9a))
        } else if fit == sel {
            (format!("Fits all {sel} selected faces"), c(0x8cc63e))
        } else if fit > 0 {
            (format!("Fits {fit} of {sel} selected faces"), c(0xf5d442))
        } else {
            (format!("Needs faces with {} corners", info.corners), c(0xe8a04c))
        };
        d.text(rx + 10.0, ry + 184.0, &msg, 9.0, col, 0);
        let paste = [rx + 8.0, ry + 196.0, pw - 16.0, 22.0];
        d.rect(paste, 4.0, if self.hov(paste) { c(0x5584f0) } else { c(0x3d6fe0) });
        d.text(paste[0] + paste[2] / 2.0, paste[1] + 11.0, "Paste on selected faces   Ctrl V", 9.5, c(0xffffff), 1);
        d.hit(paste, Act::ClipPaste);
        d.tip(paste, "Paste the active entry on every selected face");
        // Copies: find every piece that is a copy of one shape, leave out the ones that should not follow, replace the rest
        let cb = [rx + 8.0, ry + 226.0, pw - 16.0, 82.0];
        d.rect(cb, 4.0, c(0x202020));
        d.frame(cb, 4.0, 1.0, c(0x3a3a3a));
        d.text(cb[0] + 6.0, cb[1] + 10.0, "Copies of one shape", 9.0, c(0xaaaaaa), 0);
        let btn = [cb[0] + 6.0, cb[1] + cb[3] - 26.0, cb[2] - 12.0, 20.0];
        if let Some((ppv, _)) = &self.clipboard.pattern_pic {
            let th = [cb[0] + 6.0, cb[1] + 18.0, 34.0, 34.0];
            d.rect(th, 3.0, c(0x1c1c1c));
            draw_preview(d, th, ppv, false);
            let found = self.clipboard.found;
            d.text(th[0] + 42.0, th[1] + 9.0, &if found == 0 { "none found".to_string() } else { format!("{found} found, selected") }, 9.5, if found == 0 { c(0xe8a04c) } else { c(0xffffff) }, 0);
            d.text(th[0] + 42.0, th[1] + 22.0, "Shift-click a face to leave one out", 8.0, c(0x9a9a9a), 0);
            d.text(th[0] + 42.0, th[1] + 32.0, "(a piece with an unselected face stays)", 8.0, c(0x7a7a7a), 0);
            d.rect(btn, 4.0, if self.hov(btn) { c(0xd0752a) } else { c(0xb8651f) });
            d.text(btn[0] + btn[2] / 2.0, btn[1] + 10.0, &format!("Replace copies with {}", self.clipboard.hist.items[active].name), 9.5, c(0xffffff), 1);
            d.hit(btn, Act::ClipReplace);
            d.tip(btn, "Replace every selected copy with the active entry (Ctrl Shift R)");
        } else {
            d.text(cb[0] + 6.0, cb[1] + 24.0, "Select one piece, then find all", 8.5, c(0x9a9a9a), 0);
            d.text(cb[0] + 6.0, cb[1] + 35.0, "pieces made from the same shape.", 8.5, c(0x9a9a9a), 0);
            d.rect(btn, 4.0, if self.hov(btn) { c(0x4a4a4a) } else { c(0x363636) });
            d.text(btn[0] + btn[2] / 2.0, btn[1] + 10.0, "Select copies of selected piece", 9.5, c(0xffffff), 1);
            d.hit(btn, Act::Cmd(Cmd::SelectCopies));
            d.tip(btn, "Select the selected piece and every copy of it (Ctrl Shift C)");
        }
        d.text(rx + 10.0, ry + 318.0, "History  (click to use)", 9.0, c(0x9a9a9a), 0);

        // the history rows
        let rows_y = ry + 328.0;
        let vis = (((ry + ph - 16.0) - rows_y) / ROW_H).floor().max(1.0) as usize;
        let scroll = self.clipboard.scroll.min(n.saturating_sub(vis));
        self.clipboard.scroll = scroll;
        let shown = vis.min(n - scroll);
        for slot in 0..shown {
            let i = scroll + slot;
            let rr = [rx + 6.0, rows_y + slot as f32 * ROW_H, pw - 12.0, ROW_H - 3.0];
            let on = i == active;
            let hv = self.hov(rr);
            d.rect(rr, 4.0, if on { ca(0x3d6fe0, 0.5) } else if hv { c(0x2f2f2f) } else { c(0x222222) });
            if on {
                d.frame(rr, 4.0, 1.0, c(0x6f95f0));
            }
            let th = [rr[0] + 3.0, rr[1] + 3.0, ROW_H - 9.0, ROW_H - 9.0];
            d.rect(th, 3.0, c(0x1c1c1c));
            let (pvi, inf) = &self.clipboard.pics[i];
            draw_preview(d, th, pvi, false);
            d.text(rr[0] + ROW_H - 2.0, rr[1] + 12.0, &self.clipboard.hist.items[i].name, 10.0, c(0xffffff), 0);
            d.text(rr[0] + ROW_H - 2.0, rr[1] + 25.0, &format!("{} corners · {}", inf.corners, depth_label(inf.depth)), 8.0, if on { c(0xd6e0ff) } else { c(0x9a9a9a) }, 0);
            d.hit(rr, Act::ClipPick(i));
            let fb = [rr[0] + rr[2] - 37.0, rr[1] + 10.0, 14.0, 14.0];
            let fh = self.hov(fb);
            if fh {
                d.rect(fb, 3.0, c(0x3a4a6a));
            }
            let fc = if fh { c(0xffffff) } else { c(0x8a8a8a) };
            d.ring([fb[0] + 6.0, fb[1] + 6.0], 3.2, 1.1, fc);
            d.line([fb[0] + 8.5, fb[1] + 8.5], [fb[0] + 11.0, fb[1] + 11.0], 1.3, fc);
            d.hit(fb, Act::ClipFind(i));
            d.tip(fb, "Select every copy of this shape in the mesh");
            let x = [rr[0] + rr[2] - 19.0, rr[1] + 10.0, 14.0, 14.0];
            let xh = self.hov(x);
            if xh {
                d.rect(x, 3.0, c(0x7a3030));
            }
            cross_icon(d, [x[0] + 7.0, x[1] + 7.0], if xh { c(0xffffff) } else { c(0x8a8a8a) });
            d.hit(x, Act::ClipDel(i));
            d.tip(x, "Forget this entry");
        }
        if n > vis {
            d.text(rx + pw / 2.0, ry + ph - 8.0, &format!("{}-{} of {n}  ·  wheel scrolls", scroll + 1, scroll + shown), 8.5, c(0x9a9a9a), 1);
        }
    }
}
