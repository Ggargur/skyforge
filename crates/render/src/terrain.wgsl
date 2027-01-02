// Landscape shader. The `PointLight`/`Frame` declarations are taken from
// shader.wgsl at build time (see `terrain_shader_source`), so both shaders
// always agree on the frame uniform.
//
// Each quadrant binds up to 8 diffuse and 8 normal maps; per-vertex weights
// (two vec4) blend them. Lighting follows the lighting shader: ambient plus
// sun plus point lights, in gamma space by default. Vertex colours (VCLR)
// tint the blended diffuse. Distance fog is the lighting shader's.

@group(1) @binding(0) var d0: texture_2d<f32>;
@group(1) @binding(1) var d1: texture_2d<f32>;
@group(1) @binding(2) var d2: texture_2d<f32>;
@group(1) @binding(3) var d3: texture_2d<f32>;
@group(1) @binding(4) var d4: texture_2d<f32>;
@group(1) @binding(5) var d5: texture_2d<f32>;
@group(1) @binding(6) var d6: texture_2d<f32>;
@group(1) @binding(7) var d7: texture_2d<f32>;
@group(1) @binding(8) var n0: texture_2d<f32>;
@group(1) @binding(9) var n1: texture_2d<f32>;
@group(1) @binding(10) var n2: texture_2d<f32>;
@group(1) @binding(11) var n3: texture_2d<f32>;
@group(1) @binding(12) var n4: texture_2d<f32>;
@group(1) @binding(13) var n5: texture_2d<f32>;
@group(1) @binding(14) var n6: texture_2d<f32>;
@group(1) @binding(15) var n7: texture_2d<f32>;
@group(1) @binding(16) var s_land: sampler;

struct TerrainIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) w0: vec4<f32>,
    @location(5) w1: vec4<f32>,
};

struct TerrainOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec3<f32>,
    @location(4) w0: vec4<f32>,
    @location(5) w1: vec4<f32>,
};

fn terrain_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

@vertex
fn vs_terrain(v: TerrainIn) -> TerrainOut {
    var o: TerrainOut;
    o.clip = frame.view_proj * vec4<f32>(v.position, 1.0);
    o.world = v.position;
    o.normal = v.normal;
    o.uv = v.uv;
    var rgb = v.color.rgb;
    if frame.counts.y == 1u {
        rgb = terrain_srgb_to_linear(rgb);
    }
    o.color = rgb;
    o.w0 = v.w0;
    o.w1 = v.w1;
    return o;
}

@fragment
fn fs_terrain(in: TerrainOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let base = textureSample(d0, s_land, uv) * in.w0.x
        + textureSample(d1, s_land, uv) * in.w0.y
        + textureSample(d2, s_land, uv) * in.w0.z
        + textureSample(d3, s_land, uv) * in.w0.w
        + textureSample(d4, s_land, uv) * in.w1.x
        + textureSample(d5, s_land, uv) * in.w1.y
        + textureSample(d6, s_land, uv) * in.w1.z
        + textureSample(d7, s_land, uv) * in.w1.w;
    let nm = textureSample(n0, s_land, uv) * in.w0.x
        + textureSample(n1, s_land, uv) * in.w0.y
        + textureSample(n2, s_land, uv) * in.w0.z
        + textureSample(n3, s_land, uv) * in.w0.w
        + textureSample(n4, s_land, uv) * in.w1.x
        + textureSample(n5, s_land, uv) * in.w1.y
        + textureSample(n6, s_land, uv) * in.w1.z
        + textureSample(n7, s_land, uv) * in.w1.w;

    // Tangent frame: u runs east (+X), v runs south (-Y); the normal map's
    // green channel follows +dP/dv (DirectX convention).
    let n_geo = normalize(in.normal);
    let t = normalize(vec3<f32>(1.0, 0.0, 0.0) - n_geo * n_geo.x);
    let b = -cross(n_geo, t);
    let t_n = nm.xyz * 2.0 - 1.0;
    let n = normalize(t * t_n.x + b * t_n.y + n_geo * max(t_n.z, 0.0));

    var light = ambient_light(n);
    light += frame.sun_color.rgb * max(dot(n, frame.to_sun.xyz), 0.0) * sun_shadow(in.world, n_geo);
    let count = min(frame.counts.x, 16u);
    for (var i = 0u; i < count; i++) {
        let p = frame.points[i];
        let to_l = p.position_radius.xyz - in.world;
        let d = length(to_l);
        let r = max(p.position_radius.w, 1e-3);
        let att = pow(clamp(1.0 - d / r, 0.0, 1.0), max(p.color.w, 0.01));
        light += p.color.rgb * max(dot(n, to_l / max(d, 1e-4)), 0.0) * att;
    }
    let albedo = base.rgb * in.color;
    return vec4<f32>(apply_fog(albedo * max(light, vec3<f32>(0.0)), in.world), 1.0);
}
