//! Timeline panel.

use crate::prelude::*;

impl Blender {
    // ───────────────────────── timeline ─────────────────────────
    pub(crate) fn timeline(&mut self, d: &mut Dl, r: R4) {
        let [x, y, w, h] = r;
        let hy = y + 10.0;
        d.rect([x + 7.0, y + 3.0, 26.0, 14.0], 3.0, c(0x2b2b2b));
        d.ring([x + 18.0, hy], 4.0, 1.1, c(0x8fd6a0));
        d.rect([x + 36.0, y + 3.0, 62.0, 14.0], 3.0, c(0x2b2b2b));
        d.text(x + 44.0, hy, "Playback", 9.5, c(0xdddddd), 0);
        d.text(x + 112.0, hy, "View", 10.0, c(0xdddddd), 0);
        d.text(x + 152.0, hy, "Marker", 10.0, c(0xdddddd), 0);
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
        }
        let kr = [bx + 160.0, y + 3.0, 30.0, 14.0];
        d.rect(kr, 3.0, if self.hov(kr) { c(0x3a3a3a) } else { c(0x2b2b2b) });
        let kc = [kr[0] + 15.0, kr[1] + 7.0];
        d.poly(&[[kc[0], kc[1] - 4.5], [kc[0] + 4.5, kc[1]], [kc[0], kc[1] + 4.5], [kc[0] - 4.5, kc[1]]], c(0xe8b84c));
        d.hit(kr, Act::Key);
        if w > 520.0 {
            for (fx, fw, t) in [(x + w - 190.0, 40.0, self.frame.to_string()), (x + w - 146.0, 64.0, "Start: 1".to_string()), (x + w - 78.0, 70.0, "End: 250".to_string())] {
                d.rect([fx, y + 3.0, fw, 14.0], 3.0, c(0x2b2b2b));
                d.text(fx + fw / 2.0, hy, &t, 9.5, c(0xdddddd), 1);
            }
        }
        let cw = if w >= 260.0 { (w * 0.22).min(120.0) } else { 0.0 };
        let top = y + 22.0;
        let (tr, tw) = (x + cw, w - cw);
        let ppf = tw / 356.0;
        let xf = |f: f32| tr + (f + 18.5) * ppf;
        if cw > 0.0 {
            d.rect([x + 1.0, top, cw, h - 22.0], 0.0, c(0x1a1a1a));
            d.rect([x + 8.0, top + 3.0, cw - 16.0, 14.0], 3.0, c(0x2b2b2b));
            d.text(x + 22.0, top + 10.0, "Search...", 9.0, c(0x6d6d6d), 0);
            d.text(x + 16.0, top + 28.0, "> Summary", 10.0, c(0xcfcfcf), 0);
        }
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
