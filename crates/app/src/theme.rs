use crate::prelude::*;

// ───────────────────────── colours & small math ─────────────────────────
pub(crate) fn c(h: u32) -> Hsla {
    rgb(h).into()
}
pub(crate) fn ca(h: u32, a: f32) -> Hsla {
    let mut x: Hsla = rgb(h).into();
    x.a = a;
    x
}
pub(crate) fn q8(x: f32) -> u32 {
    x.clamp(0.0, 255.0) as u32
}
pub(crate) fn cf(r: f32, g: f32, b: f32) -> Hsla {
    rgb((q8(r) << 16) | (q8(g) << 8) | q8(b)).into()
}
pub(crate) fn none() -> Hsla {
    hsla(0.0, 0.0, 0.0, 0.0)
}
