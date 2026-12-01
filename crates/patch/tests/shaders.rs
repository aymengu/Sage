//! No GPU in CI: every WGSL shader is parsed and validated with the same naga that wgpu uses,
//! assembled exactly as the pipeline compiles it. The string checks pin the encodings that the
//! cull and render shaders must keep in sync (see infinimesh docs/ARCHITECTURE.md).
use forge_patch::shaders::{self, CULL, RENDER};
use naga::{
    front::wgsl,
    valid::{Capabilities, ValidationFlags, Validator},
};

fn check(name: &str, src: &str) {
    let module = wgsl::parse_str(src).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(src)));
    Validator::new(ValidationFlags::all(), Capabilities::all())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
}

#[test]
fn render_shader_is_valid() {
    check("shader.wgsl", &shaders::render_source());
}

#[test]
fn cull_shader_is_valid() {
    check("cull.wgsl", &shaders::cull_source());
}

#[test]
fn hiz_shader_is_valid() {
    check("hiz.wgsl", &shaders::hiz_source());
}

#[test]
fn cull_has_all_entry_points() {
    for e in ["fn cull(", "fn reset(", "fn qreset(", "fn seed(", "fn next_round(", "fn expand(", "fn drain(", "fn recull("] {
        assert!(CULL.contains(e), "cull.wgsl lost entry point `{e}`");
    }
}

#[test]
fn list_packing_lives_in_one_place_and_matches_the_decoder() {
    let pack = "e0 | (e1 << 4u) | (e2 << 8u) | (e3 << 12u) | (d << 16u) | ((txh & 31u) << 22u) | ((tyh & 31u) << 27u)";
    assert_eq!(CULL.matches(pack).count(), 1);
    let pid = "pid | (((txh >> 5u) | ((tyh >> 5u) << 3u)) << 26u)";
    assert_eq!(CULL.matches(pid).count(), 1);
    // The render shader must decode the same fields.
    assert!(RENDER.contains("fn vs_core("), "render shader lost its shared vertex core");
    assert_eq!(RENDER.matches("lists[").count(), 1, "the lists decode lives only in vs_core");
}

#[test]
fn vertex_shader_samples_patch_scale_once() {
    let vs = &RENDER[RENDER.find("fn vs(").unwrap()..];
    let vs = &vs[..vs.find("@fragment").unwrap()];
    assert_eq!(vs.matches("patch_s(").count(), 1);
    assert_eq!(vs.matches("ptable[").count(), 1);
}

#[test]
fn quads_buffer_layout_is_four_indices_per_patch() {
    // forge_patch::Cage::quad_buffer / vertex_buffer rely on these accessors.
    let common = shaders::COMMON;
    assert!(common.contains("verts[i * 2u].xyz"), "position is the first vec4 of a vertex");
    assert!(common.contains("verts[i * 2u + 1u].xyz"), "normal is the second vec4");
    assert!(common.contains("quads[pid * 4u]"), "four indices per patch");
}
