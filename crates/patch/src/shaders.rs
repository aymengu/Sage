//! WGSL sources. `common.wgsl` is prepended to the cull and render shaders; the Hi-Z shader
//! stands alone. Ported unchanged from infinimesh (see `docs/ARCHITECTURE.md` there for the
//! bind-group layouts and the `lists` encoding that cull and render must keep in sync).

pub const COMMON: &str = include_str!("../shaders/common.wgsl");
pub const CULL: &str = include_str!("../shaders/cull.wgsl");
pub const RENDER: &str = include_str!("../shaders/shader.wgsl");
pub const HIZ: &str = include_str!("../shaders/hiz.wgsl");

/// Culling / LOD compute shader, ready to compile.
pub fn cull_source() -> String {
    format!("{COMMON}\n{CULL}")
}

/// Vertex + fragment shader, ready to compile.
pub fn render_source() -> String {
    format!("{COMMON}\n{RENDER}")
}

/// Depth to Hi-Z pyramid compute shader, ready to compile.
pub fn hiz_source() -> String {
    HIZ.to_string()
}
