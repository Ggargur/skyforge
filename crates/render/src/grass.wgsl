// Landscape grass. The `PointLight`/`Frame` declarations, `apply_fog` and
// `ambient_light` are taken from shader.wgsl at build time (see
// `grass_shader_source`).
//
// One draw per grass model and cell, instanced: an instance is a root
// position, a yaw about its up axis (the ground normal for grass that fits
// the slope), a scale, a tint and a sway phase. Lighting is the ground's:
// ambient plus sun on the up axis, so both faces of a blade are lit alike
// and a field has no dark backs. Instances fade out with distance by
// shrinking into the ground and by a rising alpha threshold.
//
// UNVERIFIED against the original: the sway (shape, amplitude, how the
// wave period maps to a speed) and the fade look.

@group(1) @binding(0) var t_diffuse: texture_2d<f32>;
@group(1) @binding(1) var s_grass: sampler;

struct GrassShape {
    // x: alpha-test threshold, y: model height, z: 1 with vertex colours.
    params: vec4<f32>,
};
@group(1) @binding(2) var<uniform> shape: GrassShape;

struct GrassFrame {
    // x: time (s), y: fade start, z: fade range, w: wind.
    params: vec4<f32>,
};
@group(2) @binding(0) var<uniform> grass: GrassFrame;

// Sway of the tips in a light breeze, as a share of the model height.
const GRASS_SWAY: f32 = 0.06;

struct GrassIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) root_yaw: vec4<f32>,
    @location(6) scale_wave: vec3<f32>,
    @location(7) up_phase: vec4<f32>,
    @location(8) tint: vec4<f32>,
};

struct GrassOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec3<f32>,
    @location(3) up: vec3<f32>,
    @location(4) fade: f32,
};

fn grass_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

// How much of an instance `d` from the eye is left; twin of
// `GrassFrame::fade` in grass.rs.
fn grass_fade(d: f32) -> f32 {
    if grass.params.z <= 0.0 {
        return select(0.0, 1.0, d < grass.params.y);
    }
    return 1.0 - clamp((d - grass.params.y) / grass.params.z, 0.0, 1.0);
}

@vertex
fn vs_grass(v: GrassIn) -> GrassOut {
    var o: GrassOut;
    let root = v.root_yaw.xyz;
    let fade = grass_fade(distance(frame.eye.xyz, root));
    let up = normalize(v.up_phase.xyz);
    // Model space: scale, sway, then yaw about +Z.
    let height = max(shape.params.y, 1.0);
    let lift = clamp(v.position.z / height, 0.0, 1.0);
    var p = v.position * vec3<f32>(v.scale_wave.x, v.scale_wave.x, v.scale_wave.y * sqrt(fade));
    let phase = v.up_phase.w * 3.14159265 + dot(root.xy, vec2<f32>(0.0031, 0.0047));
    let t = grass.params.x * v.scale_wave.z + phase;
    let sway = (sin(t) + 0.4 * sin(2.3 * t + 1.7)) * GRASS_SWAY * height * grass.params.w * lift * lift;
    let c = cos(v.root_yaw.w);
    let s = sin(v.root_yaw.w);
    var local = vec3<f32>(c * p.x - s * p.y, s * p.x + c * p.y, p.z);
    // The wind blows along one direction for the whole field.
    local = local + vec3<f32>(0.8, 0.6, 0.0) * sway;
    // Lean +Z onto the up axis.
    let side = normalize(cross(vec3<f32>(0.0, 1.0, 0.0), up));
    let fwd = cross(up, side);
    let world = root + side * local.x + fwd * local.y + up * local.z;
    o.clip = frame.view_proj * vec4<f32>(world, 1.0);
    if fade <= 0.0 {
        // Collapsed: every vertex at one point outside the view.
        o.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
    o.world = world;
    o.uv = v.uv;
    var rgb = mix(vec3<f32>(1.0), v.color.rgb, shape.params.z) * v.tint.rgb;
    if frame.counts.y == 1u {
        rgb = grass_srgb_to_linear(rgb);
    }
    o.color = rgb;
    o.up = up;
    o.fade = fade;
    return o;
}

@fragment
fn fs_grass(in: GrassOut) -> @location(0) vec4<f32> {
    let base = textureSample(t_diffuse, s_grass, in.uv);
    // Mips average the blades' alpha toward the threshold: raise it with
    // the mip level (as the lighting shader's ALPHA_MIP_SCALE) so distant
    // grass keeps its density until it fades.
    let texel = in.uv * vec2<f32>(textureDimensions(t_diffuse));
    let footprint = max(length(dpdx(texel)), length(dpdy(texel)));
    let mip = min(max(log2(max(footprint, 1e-6)), 0.0), f32(textureNumLevels(t_diffuse) - 1u));
    if base.a * (1.0 + mip * 0.25) * in.fade < shape.params.x {
        discard;
    }
    let n = normalize(in.up);
    var light = ambient_light(n);
    light += frame.sun_color.rgb * max(dot(n, frame.to_sun.xyz), 0.0) * sun_shadow(in.world, n);
    let albedo = base.rgb * in.color;
    return vec4<f32>(apply_fog(albedo * max(light, vec3<f32>(0.0)), in.world), 1.0);
}
