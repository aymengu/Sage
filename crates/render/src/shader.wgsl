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
    picked_wire: vec4<f32>,
    tint: vec4<f32>,
    point: vec4<f32>,
    picked_point: vec4<f32>,
    screen: vec4<f32>,    // viewport w, h, point size in pixels, face dot size in pixels
    outline: vec4<f32>,   // premultiplied outline colour
    extra: vec4<f32>,     // x = outline width in pixels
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

@fragment
fn fs_picked_wire() -> @location(0) vec4<f32> {
    return g.picked_wire;
}

struct PtOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) k: vec2<f32>,
};

// Points: one screen-space quad per instance, flag 0 = not drawn, 1 = point, 2 = picked point.
fn point_vertex(vi: u32, pos: vec3<f32>, flag: u32, size: f32) -> PtOut {
    var o: PtOut;
    if (flag == 0u) {
        o.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);   // outside the clip volume
        o.color = vec4<f32>(0.0);
        o.k = vec2<f32>(0.0);
        return o;
    }
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0));
    let k = corners[vi];
    var c = g.view_proj * vec4<f32>(pos, 1.0);
    c.z = c.z - 3e-5 * c.w;   // a little more than the wire, so a point wins over its own edges
    let half = size * 0.5;
    c.x = c.x + k.x * half * 2.0 / g.screen.x * c.w;
    c.y = c.y + k.y * half * 2.0 / g.screen.y * c.w;
    o.pos = c;
    o.color = select(g.point, g.picked_point, flag >= 2u);
    o.k = k;
    return o;
}

@vertex
fn vs_point(@builtin(vertex_index) vi: u32, @location(0) pos: vec3<f32>, @location(1) flag: u32) -> PtOut {
    return point_vertex(vi, pos, flag, g.screen.z);
}

// Face dots: the same quads at their own size, drawn by a pipeline that does not depth-test (X-ray only).
@vertex
fn vs_face_dot(@builtin(vertex_index) vi: u32, @location(0) pos: vec3<f32>, @location(1) flag: u32) -> PtOut {
    return point_vertex(vi, pos, flag, g.screen.w);
}

@fragment
fn fs_point(i: PtOut) -> @location(0) vec4<f32> {
    if (dot(i.k, i.k) > 1.0) {
        discard;
    }
    return i.color;
}

@fragment
fn fs_tint() -> @location(0) vec4<f32> {
    return g.tint;
}

// Outline: one thick screen-space segment per instance (two world points), drawn as a quad of 6 vertices. Same depth rule
// as the wire but pulled further toward the camera: a silhouette edge lies on a face seen almost edge-on.
@vertex
fn vs_outline(@builtin(vertex_index) vi: u32, @location(0) a: vec3<f32>, @location(1) b: vec3<f32>) -> @builtin(position) vec4<f32> {
    var ca = g.view_proj * vec4<f32>(a, 1.0);
    var cb = g.view_proj * vec4<f32>(b, 1.0);
    let eps = 1e-4;
    if (ca.w < eps && cb.w < eps) {
        return vec4<f32>(2.0, 2.0, 2.0, 1.0);   // behind the camera
    }
    // Cut the part behind the eye plane.
    if (ca.w < eps) {
        ca = mix(ca, cb, (eps - ca.w) / (cb.w - ca.w));
    } else if (cb.w < eps) {
        cb = mix(cb, ca, (eps - cb.w) / (ca.w - cb.w));
    }
    let half_px = g.extra.x * 0.5;
    let scr = g.screen.xy;
    let pa = ca.xy / ca.w * scr * 0.5;
    let pb = cb.xy / cb.w * scr * 0.5;
    var d = pb - pa;
    let len = length(d);
    d = select(vec2<f32>(1.0, 0.0), d / len, len > 1e-4);
    let n = vec2<f32>(-d.y, d.x);
    // 0: a-, 1: a+, 2: b+, 3: a-, 4: b+, 5: b-
    var side = array<f32, 6>(-1.0, 1.0, 1.0, -1.0, 1.0, -1.0);
    var end = array<f32, 6>(0.0, 0.0, 1.0, 0.0, 1.0, 1.0);
    let at_b = end[vi] > 0.5;
    var c = select(ca, cb, at_b);
    // Extend each end by half the width so corners of a polyline close up.
    let off = n * side[vi] * half_px + d * select(-half_px, half_px, at_b);
    c.x = c.x + off.x * 2.0 / scr.x * c.w;
    c.y = c.y + off.y * 2.0 / scr.y * c.w;
    c.z = c.z - 2e-4 * c.w;
    return c;
}

@fragment
fn fs_outline() -> @location(0) vec4<f32> {
    return g.outline;
}
