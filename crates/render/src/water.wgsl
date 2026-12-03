// Water shader (first pass). The `Frame` declaration, `apply_fog` and
// `ambient_light` come from shader.wgsl (see `water_shader_source`).
//
// Drawn after everything opaque, with the depth buffer bound read-only so
// the thickness of the water (surface minus scene below) can be measured.
// See `water.rs` for the model.

struct Water {
    inv_view_proj: mat4x4<f32>,
    shallow: vec4<f32>,
    deep: vec4<f32>,
    reflection: vec4<f32>,
    sky_horizon: vec4<f32>,
    sky_upper: vec4<f32>,
    sky_lower: vec4<f32>,
    params: vec4<f32>,
    screen: vec4<f32>,
    layers: array<vec4<f32>, 3>,
};

@group(1) @binding(0) var<uniform> water: Water;
@group(1) @binding(1) var t_depth: texture_depth_2d;
@group(1) @binding(2) var t_noise: texture_2d<f32>;
@group(1) @binding(3) var s_noise: sampler;

struct WaterIn {
    @location(0) position: vec3<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
};

struct WaterOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
};

@vertex
fn vs_water(v: WaterIn) -> WaterOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let world = model * vec4<f32>(v.position, 1.0);
    var o: WaterOut;
    o.clip = frame.view_proj * world;
    o.world = world.xyz;
    return o;
}

// World position of the opaque scene behind pixel `px`; `valid` is false
// where nothing was drawn (reverse-Z depth 0).
fn scene_position(px: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(
        px.x / water.screen.x * 2.0 - 1.0,
        1.0 - px.y / water.screen.y * 2.0,
        depth,
        1.0,
    );
    let p = water.inv_view_proj * ndc;
    return p.xyz / p.w;
}

fn noise_normal(world: vec3<f32>) -> vec3<f32> {
    var xy = vec2<f32>(0.0);
    for (var i = 0; i < 3; i++) {
        let l = water.layers[i];
        let uv = world.xy * l.z + l.xy * water.params.w;
        let s = textureSample(t_noise, s_noise, uv).xy * 2.0 - 1.0;
        xy += s * l.w;
    }
    return normalize(vec3<f32>(xy, 1.0));
}

@fragment
fn fs_water(in: WaterOut) -> @location(0) vec4<f32> {
    let px = in.clip.xy;
    let d = textureLoad(t_depth, vec2<i32>(px), 0);
    var thickness = 20000.0;
    if d > 0.0 {
        let scene = scene_position(px, d);
        thickness = max(in.world.z - scene.z, 0.0);
    }
    let depth_range = max(water.shallow.w, 1.0);
    let depth_t = 1.0 - exp(-thickness / depth_range);

    let to_eye = frame.eye.xyz - in.world;
    let dist = length(to_eye);
    let v = to_eye / max(dist, 1e-3);
    // Ripples calm down with distance to avoid shimmer.
    var n = noise_normal(in.world);
    n = normalize(mix(n, vec3<f32>(0.0, 0.0, 1.0), clamp(dist / 12000.0, 0.0, 0.8)));
    let c = clamp(dot(n, v), 0.0, 1.0);

    // Body colour: shallow to deep, lit by the ambient and a share of the sun.
    let light = ambient_light(vec3<f32>(0.0, 0.0, 1.0)) + frame.sun_color.rgb * 0.5;
    var body = mix(water.shallow.rgb, water.deep.rgb, depth_t) * light * 1.3;

    // Reflection: the sky toward the mirrored view ray, tinted by the
    // authored reflection colour (the colour alone indoors).
    let r = reflect(-v, n);
    let up = smoothstep(0.0, 0.6, abs(r.z));
    var reflected = water.reflection.rgb;
    if water.sky_lower.w > 0.5 {
        let sky = mix(water.sky_horizon.rgb, water.sky_upper.rgb, up);
        reflected = sky * mix(vec3<f32>(1.0), water.reflection.rgb * 1.8, 0.5);
    }
    let reflectivity = water.sky_horizon.w;
    var f = 0.02 + 0.98 * pow(1.0 - c, 5.0);
    f = clamp(f * reflectivity * 2.0 + water.reflection.w * 0.3, 0.0, 1.0);
    var col = mix(body, reflected, f);

    // Sun specular on the ripples.
    let to_sun = frame.to_sun.xyz;
    let h = normalize(v + to_sun);
    let spec = pow(max(dot(n, h), 0.0), max(water.sky_upper.w, 1.0));
    let sun_up = smoothstep(0.0, 0.15, to_sun.z);
    col += frame.sun_color.rgb * spec * sun_up * 1.5;

    // Water fog: toward the scene fog colour with distance.
    if frame.fog_params.z != 0.0 {
        let span = max(water.params.y - water.params.x, 1.0);
        let t = clamp((dist - water.params.x) / span, 0.0, 1.0) * water.deep.w;
        col = mix(col, frame.fog_far.rgb, t);
    }
    col = apply_fog(col, in.world);

    let shore = clamp(thickness / 24.0, 0.0, 1.0);
    var alpha = mix(0.35, water.params.z, depth_t);
    alpha = max(alpha, f) * shore;
    return vec4<f32>(col, alpha);
}
