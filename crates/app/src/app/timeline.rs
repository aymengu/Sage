//! Timeline panel.

use crate::prelude::*;

impl Blender {
    // ───────────────────────── timeline ─────────────────────────
    pub(crate) fn timeline(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, h] = r;
        let hy = y + 10.0;
        d.text(x + 10.0, hy, "Timeline", 10.0, c(0x9a9a9a), 0);
        let bx = (x + w * 0.45).max(x + 200.0).min((x + w - 200.0).max(x + 200.0));
        d.rect([bx, y + 3.0, 152.0, 14.0], 0.0, c(0x2b2b2b));
        if self.playing != 0 {
            d.rect([bx + if self.playing > 0 { 76.0 } else { 57.0 }, y + 3.0, 19.0, 14.0], 2.0, c(0x3d6fe0));
        }
        for i in 0..8u8 {
            let m = [bx + 9.5 + i as f32 * 19.0, hy];
            let col = c(0xe0e0e0);
            match i {
                0 => {
                    d.tri(m, 3.2, -1.0, col);
                    d.line([m[0] - 4.0, m[1] - 3.0], [m[0] - 4.0, m[1] + 3.0], 1.0, col);
                }
                1 | 2 | 3 => d.tri(m, 3.4, -1.0, col),
                4 | 5 | 6 => d.tri(m, 3.4, 1.0, col),
                _ => {
                    d.tri(m, 3.2, 1.0, col);
                    d.line([m[0] + 4.0, m[1] - 3.0], [m[0] + 4.0, m[1] + 3.0], 1.0, col);
                }
            }
            d.hit([bx + i as f32 * 19.0, y + 3.0, 19.0, 14.0], Act::Tr(i));
            d.tip([bx + i as f32 * 19.0, y + 3.0, 19.0, 14.0], ["Jump to Start", "Back 10 Frames", "Back 1 Frame", "Play Reverse", "Play", "Forward 1 Frame", "Forward 10 Frames", "Jump to End"][i as usize]);
        }
        let kr = [bx + 160.0, y + 3.0, 74.0, 14.0];
        d.rect(kr, 3.0, if self.hov(kr) { c(0x3a3a3a) } else { c(0x2b2b2b) });
        let kc = [kr[0] + 11.0, kr[1] + 7.0];
        d.poly(&[[kc[0], kc[1] - 4.5], [kc[0] + 4.5, kc[1]], [kc[0], kc[1] + 4.5], [kc[0] - 4.5, kc[1]]], c(0xe8b84c));
        d.text(kr[0] + 21.0, hy, "Keyframe", 10.0, c(0xdddddd), 0);
        d.hit(kr, Act::Key);
        d.tip(kr, "Insert / remove keyframe (I)");
        if w > 700.0 {
            d.text(x + w - 10.0, hy, &format!("Frame {}    Start 1    End 250", self.frame), 10.0, c(0xaaaaaa), 2);
        }
        let cw = 0.0_f32;
        let top = y + 22.0;
        let (tr, tw) = (x + cw, w - cw);
        let ppf = tw / 356.0;
        let xf = |f: f32| tr + (f + 18.5) * ppf;
        d.rect([tr, top, tw, 16.0], 0.0, c(0x202020));
        d.rect([tr, top + 16.0, tw, h - 38.0], 0.0, c(0x171717));
        d.rect([xf(1.0), top + 16.0, 249.0 * ppf, h - 38.0], 0.0, c(0x262626));
        let step = [12.0, 24.0, 48.0, 96.0, 192.0].into_iter().find(|q| q * ppf >= 28.0).unwrap_or(192.0);
        let mut f = -12.0_f32;
        while f <= 336.0 {
            let fx = xf(f);
            if f != 0.0 && fx > tr + 8.0 && fx < tr + tw - 8.0 {
                d.line([fx, top + 16.0], [fx, y + h], 0.6, c(0x2f2f2f));
                d.text(fx, top + 8.0, &format!("{}", f as i32), 9.5, c(0x9c9c9c), 1);
            }
            f += step;
        }
        let mut kfs: Vec<i32> = self.objs.iter().filter_map(|id| self.proj.doc().animation(*id)).flat_map(|a| a.position_keys().map(|(f, _)| f)).collect();
        kfs.sort();
        kfs.dedup();
        for kfr in kfs {
            let kc = [xf(kfr as f32), top + 28.0];
            let on = self.sel.is_some_and(|s| self.proj.doc().animation(self.objs[s]).is_some_and(|a| a.has_position_key(kfr)));
            d.poly(&[[kc[0], kc[1] - 4.0], [kc[0] + 4.0, kc[1]], [kc[0], kc[1] + 4.0], [kc[0] - 4.0, kc[1]]], if on { c(0xf5c542) } else { c(0xc9a13a) });
        }
        d.hit([tr, top, tw, h - 22.0], Act::Scrub(tr, ppf));
        let px_ = xf(self.frame as f32);
        d.line([px_, top + 16.0], [px_, y + h], 1.0, c(0x3d6fe0));
        d.rect([px_ - 9.0, top + 1.0, 18.0, 14.0], 2.0, c(0x3d6fe0));
        d.text(px_, top + 8.0, &self.frame.to_string(), 9.5, c(0xffffff), 1);
    }
}
