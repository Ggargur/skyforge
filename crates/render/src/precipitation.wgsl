// Precipitation: rain and snow particles in a box that follows the camera.
// The `Frame` declarations, `apply_fog` and `ambient_light` come from
// shader.wgsl at build time (see `precipitation_shader_source`).
//
// There is no vertex buffer: particle `i` (six vertices each) gets a fixed
// random place in the box from a hash of `i`, falls with time and wraps
// around the eye, so the box is always full and nothing is simulated on the
// CPU. Rain is a streak along its fall; snow faces the camera and drifts.
//
// UNVERIFIED against the original: how many particles a density means, the
// size scale, the drift of snow and the look of a streak.

@group(1) @binding(0) var t_particle: texture_2d<f32>;
@group(1) @binding(1) var s_particle: sampler;

struct Precipitation {
    // x: box side, y: opacity, z: time (s), w: 0 rain, 1 snow.
    params: vec4<f32>,
    // x: width, y: height, z: fall speed, w: spin (rad/s).
    shape: vec4<f32>,
    // x, y: sub-images across and down, z: drift radius, w: wind lean.
    atlas: vec4<f32>,
};
@group(1) @binding(2) var<uniform> precip: Precipitation;

struct PrecipOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world: vec3<f32>,
    @location(2) alpha: f32,
};

fn precip_hash(n: u32) -> u32 {
    var x = n * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    return (x >> 22u) ^ x;
}

fn precip_unit(n: u32) -> f32 {
    return f32(precip_hash(n) & 0xffffffu) / 16777216.0;
}

@vertex
fn vs_precip(@builtin(vertex_index) vi: u32) -> PrecipOut {
    var o: PrecipOut;
    let i = vi / 6u;
    let corner = vi % 6u;
    // Two triangles: (0,0) (1,0) (1,1), (0,0) (1,1) (0,1).
    var q = vec2<f32>(0.0, 0.0);
    if corner == 1u { q = vec2<f32>(1.0, 0.0); }
    if corner == 2u || corner == 4u { q = vec2<f32>(1.0, 1.0); }
    if corner == 5u { q = vec2<f32>(0.0, 1.0); }

    let side = max(precip.params.x, 1.0);
    let time = precip.params.z;
    let snow = precip.params.w > 0.5;
    let h = vec3<f32>(precip_unit(i * 3u), precip_unit(i * 3u + 1u), precip_unit(i * 3u + 2u));
    let r = precip_unit(i * 3u + 7u);
    // Each particle falls a little faster or slower than the next.
    let speed = precip.shape.z * (0.8 + 0.4 * r);
    var p = h * side;
    p.z -= time * speed;
    // Wind leans the fall the same way for all.
    let lean = vec2<f32>(0.8, 0.6) * precip.atlas.w;
    p = vec3<f32>(p.xy + lean * time * speed, p.z);
    if snow {
        let a = time * (0.5 + r) + r * 6.2831853;
        p = vec3<f32>(p.xy + vec2<f32>(cos(a), sin(a * 0.7)) * precip.atlas.z, p.z);
    }
    // Wrap into the box centred on the eye.
    let eye = frame.eye.xyz;
    let rel = (fract((p - eye) / side + vec3<f32>(0.5)) - vec3<f32>(0.5)) * side;
    let center = eye + rel;

    let to_eye = normalize(eye - center + vec3<f32>(0.0, 0.0, 1e-4));
    var across: vec3<f32>;
    var along: vec3<f32>;
    if snow {
        across = normalize(cross(vec3<f32>(0.0, 0.0, 1.0), to_eye) + vec3<f32>(1e-5, 0.0, 0.0));
        along = cross(to_eye, across);
        let spin = time * precip.shape.w * (r - 0.5) * 2.0 + r * 6.2831853;
        let c = cos(spin);
        let s = sin(spin);
        let a2 = across * c + along * s;
        along = along * c - across * s;
        across = a2;
    } else {
        along = normalize(vec3<f32>(-lean, 1.0));
        across = normalize(cross(along, to_eye) + vec3<f32>(1e-5, 0.0, 0.0));
    }
    // A streak is never thinner than about a pixel, or far rain would
    // flicker in and out of the raster.
    var width = precip.shape.x;
    if !snow {
        width = max(width, distance(eye, center) * 0.004);
    }
    let world = center
        + across * (q.x - 0.5) * width
        + along * (q.y - 0.5) * precip.shape.y;
    o.clip = frame.view_proj * vec4<f32>(world, 1.0);
    o.world = world;

    let nx = max(precip.atlas.x, 1.0);
    let ny = max(precip.atlas.y, 1.0);
    let cell = precip_hash(i * 3u + 11u);
    let cx = f32(cell % u32(nx));
    let cy = f32((cell / u32(nx)) % u32(ny));
    o.uv = (vec2<f32>(cx, cy) + vec2<f32>(q.x, 1.0 - q.y)) / vec2<f32>(nx, ny);

    // Particles fade toward the sides of the box, so the wrap never pops.
    let edge = max(abs(rel.x), max(abs(rel.y), abs(rel.z))) / (0.5 * side);
    o.alpha = precip.params.y * (1.0 - smoothstep(0.7, 1.0, edge));
    return o;
}

@fragment
fn fs_precip(in: PrecipOut) -> @location(0) vec4<f32> {
    let t = textureSample(t_particle, s_particle, in.uv);
    // Lit by the sky alone: drops and flakes have no facing.
    // The floor keeps them readable against a dark storm sky.
    let light = ambient_light(vec3<f32>(0.0, 0.0, 1.0)) + frame.sun_color.rgb * 0.5 + vec3<f32>(0.35);
    let rgb = apply_fog(t.rgb * max(light, vec3<f32>(0.0)), in.world);
    // Drops above the water show to an eye under it through the surface.
    return vec4<f32>(rgb, t.a * in.alpha * through_surface(in.world));
}
