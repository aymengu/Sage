use crate::prelude::*;

// ───────────────────────── view / projection ─────────────────────────
#[derive(Clone)]
pub(crate) struct View {
    pub(crate) yaw: f32,
    pub(crate) pit: f32,
    pub(crate) dist: f32,
    pub(crate) zoom: f32,
    pub(crate) t: V3,
    pub(crate) ortho: bool,
    pub(crate) cam: bool,
    pub(crate) shading: usize,
    pub(crate) xray: bool,
    pub(crate) overlays: bool,
    pub(crate) gizmo: bool,
}
impl View {
    pub(crate) fn new() -> Self {
        Self { yaw: 66.0 * D2R, pit: 27.0 * D2R, dist: 26.0, zoom: 1.0, t: [0.0; 3], ortho: false, cam: false, shading: 1, xray: false, overlays: true, gizmo: true }
    }
    pub(crate) fn name(&self) -> String {
        if self.cam {
            return "Camera Perspective".into();
        }
        let q = |a: f32| a.rem_euclid(TAU);
        let n = |a: f32, b: f32| (a - b).abs() < 1e-3 || (a - b).abs() > TAU - 1e-3;
        let (y, p) = (q(self.yaw), q(self.pit));
        let ax = if n(p, 0.0) {
            if n(y, 0.0) { "Front" } else if n(y, PI) { "Back" } else if n(y, PI / 2.0) { "Right" } else if n(y, 3.0 * PI / 2.0) { "Left" } else { "" }
        } else if n(y, 0.0) && n(p, PI / 2.0) {
            "Top"
        } else if n(y, 0.0) && n(p, 3.0 * PI / 2.0) {
            "Bottom"
        } else {
            ""
        };
        format!("{}{}", if ax.is_empty() { "User" } else { ax }, if self.ortho { " Orthographic" } else { " Perspective" })
    }
}

pub(crate) struct Proj {
    pub(crate) e: V3,
    pub(crate) b: Basis,
    pub(crate) fp: f32,
    pub(crate) cx: f32,
    pub(crate) cy: f32,
    pub(crate) ortho: bool,
    pub(crate) dist: f32,
}
impl Proj {
    pub(crate) fn q(&self, p: V3) -> V3 {
        let d = sub(p, self.e);
        [dot(d, self.b.r), dot(d, self.b.u), dot(d, self.b.f)]
    }
    pub(crate) fn s(&self, q: V3) -> [f32; 2] {
        if self.ortho {
            let k = self.fp / self.dist;
            [self.cx + q[0] * k, self.cy - q[1] * k]
        } else {
            [self.cx + q[0] / q[2] * self.fp, self.cy - q[1] / q[2] * self.fp]
        }
    }
    pub(crate) fn ok(&self, q: V3) -> bool {
        self.ortho || q[2] > NR
    }
    pub(crate) fn pt(&self, p: V3) -> Option<[f32; 2]> {
        let q = self.q(p);
        self.ok(q).then(|| self.s(q))
    }
    pub(crate) fn line(&self, a: V3, b: V3) -> Option<[f32; 4]> {
        let (mut qa, mut qb) = (self.q(a), self.q(b));
        if !self.ortho {
            if qa[2] < NR && qb[2] < NR {
                return None;
            }
            let lerp = |p: V3, o: V3| {
                let k = (NR - p[2]) / (o[2] - p[2]);
                [p[0] + (o[0] - p[0]) * k, p[1] + (o[1] - p[1]) * k, NR]
            };
            if qa[2] < NR {
                qa = lerp(qa, qb);
            } else if qb[2] < NR {
                qb = lerp(qb, qa);
            }
        }
        let (sa, sb) = (self.s(qa), self.s(qb));
        Some([sa[0], sa[1], sb[0], sb[1]])
    }
    pub(crate) fn poly(&self, pts: &[V3]) -> Option<Vec<[f32; 2]>> {
        let qs: Vec<V3> = pts.iter().map(|p| self.q(*p)).collect();
        let mut out = vec![];
        for i in 0..qs.len() {
            let (a, b) = (qs[i], qs[(i + 1) % qs.len()]);
            let (ia, ib) = (self.ok(a), self.ok(b));
            if ia {
                out.push(a);
            }
            if ia != ib {
                let k = (NR - a[2]) / (b[2] - a[2]);
                out.push([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, NR]);
            }
        }
        (out.len() >= 3).then(|| out.into_iter().map(|q| self.s(q)).collect())
    }
}
