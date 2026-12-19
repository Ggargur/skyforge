// Blood on the screen: up to 32 splats, quads over the frame. No vertex
// buffer: splat `i` (six vertices each) is read from the uniform, turned
// about its centre, and cut from the 2 by 2 atlas.
//
// The colour atlas gives the splat's red, the alpha atlas (its alpha
// channel) its shape; the splat's opacity scales that.

@group(0) @binding(0) var t_color: texture_2d<f32>;
@group(0) @binding(1) var t_alpha: texture_2d<f32>;
@group(0) @binding(2) var s_blood: sampler;

struct ScreenBlood {
    // x: width over height, y: splats.
    head: vec4<f32>,
    // Per splat: (centre x, centre y, size, turn), (opacity, cell, 0, 0).
    splats: array<vec4<f32>, 64>,
};
@group(0) @binding(3) var<uniform> blood: ScreenBlood;

struct BloodOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) opacity: f32,
};

@vertex
fn vs_blood(@builtin(vertex_index) vi: u32) -> BloodOut {
    var o: BloodOut;
    let i = vi / 6u;
    let corner = vi % 6u;
    if f32(i) >= blood.head.y {
        o.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        o.uv = vec2<f32>(0.0);
        o.opacity = 0.0;
        return o;
    }
    var q = vec2<f32>(0.0, 0.0);
    if corner == 1u { q = vec2<f32>(1.0, 0.0); }
    if corner == 2u || corner == 4u { q = vec2<f32>(1.0, 1.0); }
    if corner == 5u { q = vec2<f32>(0.0, 1.0); }

    let g = blood.splats[2u * i];
    let m = blood.splats[2u * i + 1u];
    let c = cos(g.w);
    let s = sin(g.w);
    let local = (q - vec2<f32>(0.5)) * g.z;
    let turned = vec2<f32>(local.x * c - local.y * s, local.x * s + local.y * c);
    // The size is a share of the screen's height; a unit of it is two
    // across the clip space's height and 2 / aspect across its width.
    let center = vec2<f32>(g.x * 2.0 - 1.0, 1.0 - g.y * 2.0);
    o.clip = vec4<f32>(center + vec2<f32>(turned.x * 2.0 / blood.head.x, turned.y * 2.0), 0.0, 1.0);

    let cell = u32(m.y);
    let origin = vec2<f32>(f32(cell % 2u), f32(cell / 2u));
    o.uv = (origin + vec2<f32>(q.x, 1.0 - q.y)) * 0.5;
    o.opacity = m.x;
    return o;
}

@fragment
fn fs_blood(in: BloodOut) -> @location(0) vec4<f32> {
    let rgb = textureSample(t_color, s_blood, in.uv).rgb;
    let a = textureSample(t_alpha, s_blood, in.uv).a * in.opacity;
    return vec4<f32>(rgb, a);
}
