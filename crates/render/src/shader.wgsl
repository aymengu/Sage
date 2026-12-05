struct Globals {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,       // xyz = eye position, w = 1 perspective / 0 orthographic
    fwd: vec4<f32>,       // xyz = camera forward (used for orthographic view vector)
    key_dir: vec4<f32>,   // xyz = direction towards the key light (world space)
    up: vec4<f32>,        // xyz = world up, w = key light strength
    sky: vec4<f32>,       // rgb = hemisphere colour from above
    ground: vec4<f32>,    // rgb = hemisphere colour from below
    base: vec4<f32>,      // rgb = surface colour, a = opacity
    wire: vec4<f32>,      // premultiplied wire colour
};
@group(0) @binding(0) var<uniform> g: Globals;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
};
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) normal: vec3<f32>,
    @location(1) @interpolate(perspective, centroid) world: vec3<f32>,
};

@vertex
fn vs_main(v: VsIn) -> VsOut {
    var o: VsOut;
    o.clip = g.view_proj * vec4<f32>(v.pos, 1.0);
    o.normal = v.normal;
    o.world = v.pos;
    return o;
}

@fragment
fn fs_main(i: VsOut) -> @location(0) vec4<f32> {
    var n = normalize(i.normal);
    // Two-sided lighting: the normal always faces the camera, so the result does not
    // depend on the face winding of the imported mesh.
    let to_eye = select(-g.fwd.xyz, g.eye.xyz - i.world, g.eye.w > 0.5);
    if (dot(n, to_eye) < 0.0) {
        n = -n;
    }
    let hemi = mix(g.ground.rgb, g.sky.rgb, 0.5 + 0.5 * dot(n, normalize(g.up.xyz)));
    let key = g.up.w * max(dot(n, normalize(g.key_dir.xyz)), 0.0);
    let lit = g.base.rgb * (hemi + vec3<f32>(key));
    let a = g.base.a;
    return vec4<f32>(min(lit, vec3<f32>(1.0)) * a, a);   // premultiplied alpha
}

// Wire: the mesh's edges as lines over its points, one flat colour.
@vertex
fn vs_wire(@location(0) pos: vec3<f32>) -> @builtin(position) vec4<f32> {
    var c = g.view_proj * vec4<f32>(pos, 1.0);
    // Pull toward the camera (clip z / w shrinks by 1e-5) so an edge on a face wins the depth test against it.
    c.z = c.z - 1e-5 * c.w;
    return c;
}

@fragment
fn fs_wire() -> @location(0) vec4<f32> {
    return g.wire;
}
