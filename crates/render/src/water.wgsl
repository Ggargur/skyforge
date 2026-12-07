// Water shader. The `Frame` declaration, `apply_fog` and `ambient_light`
// come from shader.wgsl (see `water_shader_source`).
//
// Drawn after everything opaque, with the depth buffer bound read-only so
// the water in front of the scene can be measured, and blended
// premultiplied. See `water.rs` for the model; `composite` there is the CPU
// twin of the blend set up here.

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

// `SHORE_FADE` and `NO_SCENE_PATH` in water.rs.
const SHORE_FADE: f32 = 8.0;
const NO_SCENE_PATH: f32 = 1.0e5;

struct WaterIn {
    @location(0) position: vec3<f32>,
    @location(4) color: vec4<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
};

struct WaterOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    // Vertex alpha: fades a water mesh out toward its edges (the loader
    // sets it to 1 unless the shape has `Vertex_Alpha`); 1 on planes.
    @location(1) fade: f32,
};

@vertex
fn vs_water(v: WaterIn) -> WaterOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let world = model * vec4<f32>(v.position, 1.0);
    var o: WaterOut;
    o.clip = frame.view_proj * world;
    o.world = world.xyz;
    o.fade = v.color.a;
    return o;
}

// World position of the opaque scene behind pixel `px` at depth `depth`.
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
    let to_eye = frame.eye.xyz - in.world;
    let dist = length(to_eye);
    let v = to_eye / max(dist, 1e-3);

    // How much water lies in front of the scene: the path along the view
    // ray (fog) and the vertical depth (colour, shore). Reverse-Z: 0 is
    // the far plane, where nothing was drawn.
    let px = in.clip.xy;
    let d = textureLoad(t_depth, vec2<i32>(px), 0);
    var path = NO_SCENE_PATH;
    var depth = NO_SCENE_PATH;
    if d > 0.0 {
        let scene = scene_position(px, d);
        path = max(distance(scene, in.world), 0.0);
        depth = max(in.world.z - scene.z, 0.0);
    }
    let fog_near = water.shallow.w;
    let fog_far = water.deep.w;
    let fog_amount = water.reflection.w;
    var fog = clamp((path - fog_near) / max(fog_far - fog_near, 1.0), 0.0, 1.0) * fog_amount;
    // From below the surface the above-water fog does not apply (the
    // under-water view is not modelled yet): leave the surface clear rather
    // than fogging what lies above it. Reflections are off there already,
    // as the depth below the surface is 0.
    if frame.eye.z < in.world.z {
        fog = 0.0;
        depth = 0.0;
    }
    let shore = clamp(depth / SHORE_FADE, 0.0, 1.0);

    // Ripples calm down with distance to avoid shimmer.
    var n = noise_normal(in.world);
    n = normalize(mix(n, vec3<f32>(0.0, 0.0, 1.0), clamp(dist / 12000.0, 0.0, 0.8)));
    let c = clamp(dot(n, v), 0.0, 1.0);

    // Body colour: shallow to deep, lit by the ambient and a share of the sun.
    let light = ambient_light(vec3<f32>(0.0, 0.0, 1.0)) + frame.sun_color.rgb * 0.5;
    let depth_t = clamp(depth / max(fog_far, 1.0), 0.0, 1.0);
    let body = mix(water.shallow.rgb, water.deep.rgb, depth_t) * light;

    // Reflection: the sky toward the mirrored view ray, tinted by the
    // authored reflection colour (the colour alone indoors).
    let r = reflect(-v, n);
    let up = smoothstep(0.0, 0.6, abs(r.z));
    var reflected = water.reflection.rgb;
    if water.sky_lower.w > 0.5 {
        let sky = mix(water.sky_horizon.rgb, water.sky_upper.rgb, up);
        reflected = sky * mix(vec3<f32>(1.0), water.reflection.rgb * 1.8, 0.5);
    }
    let f0 = water.params.x;
    let f = clamp((f0 + (1.0 - f0) * pow(1.0 - c, 5.0)) * water.sky_horizon.w, 0.0, 1.0) * shore;

    // Sun specular on the ripples.
    let to_sun = frame.to_sun.xyz;
    let h = normalize(v + to_sun);
    let spec_power = max(water.sky_upper.w, 1.0);
    let sun_up = smoothstep(0.0, 0.15, to_sun.z);
    let spec = frame.sun_color.rgb * pow(max(dot(n, h), 0.0), spec_power)
        * water.params.y * sun_up * shore;

    // Premultiplied: the blend keeps (1 - alpha) of the scene behind.
    let alpha = 1.0 - (1.0 - fog) * (1.0 - f);
    let src = body * fog * (1.0 - f) + reflected * f + spec;
    // Distance fog over what the water adds; the scene behind is fogged
    // already, at about the same distance.
    let fogged = apply_fog(src / max(alpha, 1e-4), in.world) * alpha;
    let out = select(src, fogged, alpha > 1e-4);
    return vec4<f32>(out, alpha) * clamp(in.fade, 0.0, 1.0);
}
