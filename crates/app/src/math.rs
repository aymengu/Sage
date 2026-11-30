use crate::prelude::*;

pub(crate) fn inr(r: R4, p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] <= r[0] + r[2] && p[1] >= r[1] && p[1] <= r[1] + r[3]
}
pub(crate) fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn mul(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub(crate) fn rotv(a: V3, r: V3) -> V3 {
    let [mut x, mut y, mut z] = a;
    let (cs, sn) = (r[0].cos(), r[0].sin());
    (y, z) = (y * cs - z * sn, y * sn + z * cs);
    let (cs, sn) = (r[1].cos(), r[1].sin());
    (x, z) = (x * cs + z * sn, -x * sn + z * cs);
    let (cs, sn) = (r[2].cos(), r[2].sin());
    (x, y) = (x * cs - y * sn, x * sn + y * cs);
    [x, y, z]
}
pub(crate) fn rotinv(a: V3, r: V3) -> V3 {
    let [mut x, mut y, mut z] = a;
    let (cs, sn) = ((-r[2]).cos(), (-r[2]).sin());
    (x, y) = (x * cs - y * sn, x * sn + y * cs);
    let (cs, sn) = ((-r[1]).cos(), (-r[1]).sin());
    (x, z) = (x * cs + z * sn, -x * sn + z * cs);
    let (cs, sn) = ((-r[0]).cos(), (-r[0]).sin());
    (y, z) = (y * cs - z * sn, y * sn + z * cs);
    [x, y, z]
}

pub(crate) struct Basis {
    pub(crate) ph: V3,
    pub(crate) f: V3,
    pub(crate) r: V3,
    pub(crate) u: V3,
}
pub(crate) fn basis(yaw: f32, pit: f32) -> Basis {
    let (a, b) = (yaw.cos(), yaw.sin());
    let (c2, d) = (pit.cos(), pit.sin());
    Basis { ph: [b * c2, -a * c2, d], f: [-b * c2, a * c2, -d], r: [a, b, 0.0], u: [-b * d, a * d, c2] }
}
