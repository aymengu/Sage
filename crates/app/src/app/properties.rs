//! Properties editor.

use crate::prelude::*;

impl Blender {
    // ───────────────────────── properties ─────────────────────────
    pub(crate) fn p_sec(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, k: &'static str, def: bool) -> bool {
        let open = self.sec.get(k).copied().unwrap_or(def);
        let r = [x, *y, w, 18.0];
        d.rect(r, 3.0, if self.hov(r) { c(0x2d2d2d) } else { c(0x262626) });
        let ac = c(0x999999);
        if open {
            d.lines(&[[x + 5.0, *y + 8.0, x + 8.0, *y + 11.0], [x + 8.0, *y + 11.0, x + 11.0, *y + 8.0]], 1.0, ac);
        } else {
            d.lines(&[[x + 7.0, *y + 6.0, x + 10.0, *y + 9.0], [x + 10.0, *y + 9.0, x + 7.0, *y + 12.0]], 1.0, ac);
        }
        d.text(x + 18.0, *y + 9.0, k, 10.5, c(0xcfcfcf), 0);
        d.hit(r, Act::Sec(k));
        *y += 22.0;
        open
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn p_slider(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, key: &'static str, def: f32, lo: f32, hi: f32, dec: u8, suf: &str) {
        let lw = (w * 0.42).clamp(50.0, 110.0);
        let fr = [x + lw, *y, w - lw, 16.0];
        let v = self.gv(key, def);
        let f = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        d.text(x + lw - 6.0, *y + 8.0, name, 9.5, c(0xcfcfcf), 2);
        d.rect(fr, 3.0, c(0x2b2b2b));
        if f > 0.0 {
            d.rect([fr[0], fr[1], fr[2] * f, 16.0], 3.0, c(0x3d6fe0));
        }
        d.text(fr[0] + fr[2] / 2.0, *y + 8.0, &format!("{:.*}{}", dec as usize, v, suf), 9.5, c(0xffffff), 1);
        d.hit(fr, Act::Slide(key, lo, hi, dec, fr[0], fr[2]));
        *y += 20.0;
    }

    pub(crate) fn p_check(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, key: &'static str, def: bool) {
        let lw = (w * 0.42).clamp(50.0, 110.0);
        let on = self.gv(key, if def { 1.0 } else { 0.0 }) > 0.5;
        let bx = [x + lw, *y + 3.0, 10.0, 10.0];
        d.rect(bx, 2.0, if on { c(0x3d6fe0) } else { c(0x303030) });
        if on {
            d.lines(&[[bx[0] + 2.0, bx[1] + 5.0, bx[0] + 4.0, bx[1] + 7.5], [bx[0] + 4.0, bx[1] + 7.5, bx[0] + 8.0, bx[1] + 2.5]], 1.4, c(0xffffff));
        }
        d.text(bx[0] + 16.0, *y + 8.0, name, 9.5, c(0xcfcfcf), 0);
        d.hit([x, *y, w, 16.0], Act::Toggle(key));
        *y += 20.0;
    }

    /// A checkbox whose state lives outside `pv` (a real setting) and whose click runs `act`.
    pub(crate) fn p_check_on(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, on: bool, act: Act) {
        let lw = (w * 0.42).clamp(50.0, 110.0);
        let bx = [x + lw, *y + 3.0, 10.0, 10.0];
        d.rect(bx, 2.0, if on { c(0x3d6fe0) } else { c(0x303030) });
        if on {
            d.lines(&[[bx[0] + 2.0, bx[1] + 5.0, bx[0] + 4.0, bx[1] + 7.5], [bx[0] + 4.0, bx[1] + 7.5, bx[0] + 8.0, bx[1] + 2.5]], 1.4, c(0xffffff));
        }
        d.text(bx[0] + 16.0, *y + 8.0, name, 9.5, c(0xcfcfcf), 0);
        d.hit([x, *y, w, 16.0], act);
        *y += 20.0;
    }

    pub(crate) fn p_seg(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, key: &'static str, opts: &[&str]) {
        d.text(x, *y + 6.0, name, 9.5, c(0xd0d0d0), 0);
        *y += 14.0;
        let n = opts.len() as f32;
        let bw = (w - (n - 1.0) * 3.0) / n;
        let sel = self.gv(key, 0.0) as usize;
        for (i, o) in opts.iter().enumerate() {
            let br = [x + i as f32 * (bw + 3.0), *y, bw, 17.0];
            d.rect(br, 3.0, if sel == i { c(0x3d6fe0) } else if self.hov(br) { c(0x3a3a3a) } else { c(0x2b2b2b) });
            d.text(br[0] + bw / 2.0, *y + 8.5, o, 9.0, if sel == i { c(0xffffff) } else { c(0xdddddd) }, 1);
            d.hit(br, Act::Set(key, i));
        }
        *y += 23.0;
    }

    pub(crate) fn p_drop(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, name: &str, key: &'static str, opts: &'static [&'static str]) {
        let lw = (w * 0.42).clamp(50.0, 110.0);
        let fr = [x + lw, *y, w - lw, 16.0];
        let sel = (self.gv(key, 0.0) as usize).min(opts.len() - 1);
        d.text(x + lw - 6.0, *y + 8.0, name, 9.5, c(0xcfcfcf), 2);
        d.rect(fr, 3.0, if self.hov(fr) { c(0x3a3a3a) } else { c(0x2b2b2b) });
        d.text(fr[0] + 6.0, *y + 8.0, opts[sel], 9.5, c(0xdddddd), 0);
        d.chevron([fr[0] + fr[2] - 8.0, *y + 8.0]);
        d.hit(fr, Act::Dd(key, opts, fr));
        *y += 20.0;
    }

    pub(crate) fn p_xyz(&self, d: &mut Dl, x: f32, w: f32, y: &mut f32, title: &str, kind: u8) {
        d.text(x, *y + 6.0, title, 9.5, c(0xd0d0d0), 0);
        *y += 14.0;
        let bw = (w - 6.0) / 3.0;
        for ax in 0..3u8 {
            let br = [x + ax as f32 * (bw + 3.0), *y, bw, 16.0];
            d.rect(br, 3.0, if self.hov(br) { c(0x3a3a3a) } else { c(0x2b2b2b) });
            let suf = match kind { 0 => " m", 1 => "°", _ => "" };
            d.text(br[0] + 6.0, *y + 8.0, ["X", "Y", "Z"][ax as usize], 9.0, c(0x9a9a9a), 0);
            d.text(br[0] + bw - 5.0, *y + 8.0, &format!("{:.3}{}", self.num_get(kind, ax as usize), suf), 9.0, c(0xffffff), 2);
            d.hit(br, Act::Num(kind, ax));
        }
        *y += 22.0;
    }

    pub(crate) fn num_get(&self, kind: u8, ax: usize) -> f32 {
        let s = self.sel.unwrap_or(self.mesh_slot);
        match kind {
            0 => self.obj_pos(s)[ax],
            1 => self.cube_rot()[ax] / D2R,
            _ => self.cube_scl()[ax],
        }
    }

    pub(crate) fn num_set(&mut self, kind: u8, ax: usize, v: f32) {
        let s = self.sel.unwrap_or(self.mesh_slot);
        match kind {
            0 => {
                let mut p = self.base_pos(s);
                p[ax] = v;
                self.live_xf(s, Some(p), None, None);
            }
            1 => {
                let mut r = self.cube_rot();
                r[ax] = v * D2R;
                self.live_xf(self.mesh_slot, None, Some(r), None);
            }
            _ => {
                let mut sc = self.cube_scl();
                sc[ax] = v.clamp(0.01, 100.0);
                self.live_xf(self.mesh_slot, None, None, Some(sc));
            }
        }
    }

    pub(crate) fn props(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, h] = r;
        d.rect([x + 5.0, y + 4.0, 26.0, 16.0], 3.0, c(0x2b2b2b));
        d.rect([x + w - 120.0, y + 4.0, 100.0, 16.0], 3.0, c(0x2b2b2b));
        d.text(x + w - 98.0, y + 12.0, "Search...", 9.5, c(0x6d6d6d), 0);
        d.rect([x + 1.0, y + 22.0, 20.0, (8.0_f32 * 24.0 + 6.0).min(h - 24.0)], 3.0, c(0x212121));
        let tc = [0x9ab4ee, 0xc08af0, 0xc08af0, 0x6fa8f5, 0xe56a6a, 0xe56a6a, 0xe8a04c, 0xe56a6a];
        for i in 0..8usize {
            let br = [x + 3.0, y + 26.0 + i as f32 * 24.0, 16.0, 20.0];
            if br[1] + br[3] > y + h {
                break;
            }
            if self.prop_tab == i {
                d.rect(br, 3.0, c(0x3a3a3a));
            } else if self.hov(br) {
                d.rect(br, 3.0, c(0x2c2c2c));
            }
            let m = [br[0] + 8.0, br[1] + 10.0];
            let col = if self.prop_tab == i { c(0xffffff) } else { c(tc[i]) };
            match i {
                0 => d.line([m[0] - 3.0, m[1] + 3.0], [m[0] + 3.0, m[1] - 3.0], 1.5, col),
                1 | 2 => d.frame([m[0] - 4.0, m[1] - 3.0, 8.0, 6.0], 1.0, 1.2, col),
                3 => d.frame([m[0] - 4.0, m[1] - 4.0, 8.0, 8.0], 0.0, 1.2, col),
                4 | 5 => d.ring(m, 3.8, 1.2, col),
                6 => {
                    d.frame([m[0] - 3.5, m[1] - 3.5, 7.0, 7.0], 0.0, 1.2, col);
                    d.rect([m[0] - 1.5, m[1] - 1.5, 3.0, 3.0], 0.0, col);
                }
                _ => {
                    d.circle(m, 4.0, Hsla { a: 0.6, ..col });
                    d.ring(m, 4.0, 1.2, col);
                }
            }
            d.hit(br, Act::PTab(i));
        }
        let title = if self.prop_tab == 6 { self.sel.map(|i| self.obj_name(i)).unwrap_or_else(|| "Object".to_string()) } else { ["Brush", "Scene", "Output", "View Layer", "Scene", "World", "Object", "Material"][self.prop_tab].to_string() };
        d.text(x + 34.0, y + 34.0, &title, 12.0, c(0xd8d8d8), 0);
        let (cx, cw) = (x + 28.0, w - 38.0);
        let mut yy = y + 48.0;
        let (y, _) = (&mut yy, h);
        match self.prop_tab {
            0 => {
                self.p_slider(d, cx, cw, y, "Size", "brush_size", 100.0, 5.0, 250.0, 0, " px");
                self.p_slider(d, cx, cw, y, "Strength", "brush_str", 0.5, 0.0, 1.0, 3, "");
                self.p_seg(d, cx, cw, y, "Direction", "dir", &["Add", "Subtract"]);
                self.p_check(d, cx, cw, y, "Proportional Editing", "prop_on", false);
                self.p_slider(d, cx, cw, y, "Falloff Radius", "prop_r", 1.5, 0.2, 4.0, 2, "");
                d.text(cx, *y + 8.0, if self.sculpt { "Sculpt Mode active" } else { "Enter Sculpt Mode to use brushes" }, 9.5, c(0x777777), 0);
            }
            1 | 4 => {
                self.p_seg(d, cx, cw, y, "Render Engine", "engine", ENGINES);
                if self.p_sec(d, cx, cw, y, "Sampling", true) {
                    self.p_drop(d, cx, cw, y, "Denoiser", "denoiser", DENOISERS);
                    self.p_slider(d, cx, cw, y, "Viewport", "vp_samples", 16.0, 1.0, 64.0, 0, "");
                    self.p_slider(d, cx, cw, y, "Render", "r_samples", 64.0, 1.0, 256.0, 0, "");
                    self.p_check(d, cx, cw, y, "Denoise", "denoise", true);
                }
                if self.p_sec(d, cx, cw, y, "Patches", true) {
                    self.p_check_on(d, cx, cw, y, "Patch Surface", self.gpu.patch_on, Act::Cmd(Cmd::PatchSurface));
                    self.p_check_on(d, cx, cw, y, "Fast Edit Preview", self.gpu.patch_fast, Act::Cmd(Cmd::PatchFast));
                    self.p_slider(d, cx, cw, y, "Detail (px)", "patch_px", 3.0, 1.0, 8.0, 1, "");
                    self.p_check(d, cx, cw, y, "LOD Heat Tint", "patch_heat", false);
                    d.text(cx, *y + 8.0, "Smaller px = finer surface. Shift+P toggles.", 9.0, c(0x777777), 0);
                    *y += 18.0;
                }
                if self.p_sec(d, cx, cw, y, "Raytracing", false) {
                    self.p_drop(d, cx, cw, y, "Method", "rtm", METHODS);
                    self.p_check(d, cx, cw, y, "Fast GI", "fgi", false);
                    self.p_slider(d, cx, cw, y, "Resolution", "rtr", 0.5, 0.0, 1.0, 2, "");
                }
                if self.p_sec(d, cx, cw, y, "Shadows", false) {
                    self.p_check(d, cx, cw, y, "Soft Shadows", "soft", true);
                    self.p_slider(d, cx, cw, y, "Rays", "rays", 2.0, 1.0, 10.0, 0, "");
                }
                if self.p_sec(d, cx, cw, y, "Film", false) {
                    self.p_drop(d, cx, cw, y, "Filter", "flt", FILTERS);
                    self.p_check(d, cx, cw, y, "Transparent", "transp", false);
                    self.p_slider(d, cx, cw, y, "Filter Size", "fsz", 1.5, 0.0, 5.0, 2, " px");
                }
                if self.p_sec(d, cx, cw, y, "Color Management", false) {
                    self.p_drop(d, cx, cw, y, "Transform", "vt", VTRANS);
                    self.p_drop(d, cx, cw, y, "Look", "look", LOOKS);
                    self.p_slider(d, cx, cw, y, "Exposure", "exposure", 0.0, -10.0, 10.0, 3, "");
                }
                if self.p_sec(d, cx, cw, y, "Motion Blur", false) {
                    self.p_slider(d, cx, cw, y, "Shutter", "shut", 0.5, 0.0, 1.0, 2, "");
                }
                if self.p_sec(d, cx, cw, y, "Simplify", false) {
                    self.p_slider(d, cx, cw, y, "Max Subdiv", "msub", 6.0, 0.0, 10.0, 0, "");
                }
            }
            2 => {
                if self.p_sec(d, cx, cw, y, "Format", true) {
                    self.p_slider(d, cx, cw, y, "Resolution X", "res_x", 1920.0, 4.0, 4096.0, 0, " px");
                    self.p_slider(d, cx, cw, y, "Resolution Y", "res_y", 1080.0, 4.0, 4096.0, 0, " px");
                    self.p_slider(d, cx, cw, y, "Scale", "res_pct", 100.0, 1.0, 200.0, 0, "%");
                    self.p_slider(d, cx, cw, y, "Frame Rate", "fps", 24.0, 1.0, 120.0, 0, " fps");
                }
                if self.p_sec(d, cx, cw, y, "Output", true) {
                    self.p_drop(d, cx, cw, y, "File Format", "fmt", FORMATS);
                }
            }
            3 => {
                if self.p_sec(d, cx, cw, y, "Passes", true) {
                    self.p_check(d, cx, cw, y, "Combined", "p_comb", true);
                    self.p_check(d, cx, cw, y, "Z", "p_z", false);
                    self.p_check(d, cx, cw, y, "Mist", "p_mist", false);
                    self.p_check(d, cx, cw, y, "Normal", "p_norm", false);
                }
            }
            5 => {
                if self.p_sec(d, cx, cw, y, "Surface", true) {
                    self.p_slider(d, cx, cw, y, "Red", "wr", 0.05, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Green", "wg", 0.05, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Blue", "wb", 0.05, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Strength", "wstr", 1.0, 0.0, 10.0, 2, "");
                }
            }
            6 => {
                if self.sel.is_none() {
                    d.text(cx, *y + 8.0, "No active object", 10.0, c(0x777777), 0);
                } else if self.p_sec(d, cx, cw, y, "Transform", true) {
                    self.p_xyz(d, cx, cw, y, "Location", 0);
                    if self.sel == Some(self.mesh_slot) {
                        self.p_xyz(d, cx, cw, y, "Rotation", 1);
                        self.p_xyz(d, cx, cw, y, "Scale", 2);
                    }
                }
            }
            7 => {
                if self.p_sec(d, cx, cw, y, "Surface", true) {
                    d.text(cx, *y + 6.0, "Principled BSDF", 10.0, c(0xd0d0d0), 0);
                    *y += 16.0;
                    self.p_slider(d, cx, cw, y, "Base R", "mr", 1.0, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Base G", "mg", 0.62, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Base B", "mb", 0.4, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Metallic", "met", 0.0, 0.0, 1.0, 2, "");
                    self.p_slider(d, cx, cw, y, "Roughness", "rough", 0.5, 0.0, 1.0, 2, "");
                }
            }
            _ => {}
        }
    }
}
