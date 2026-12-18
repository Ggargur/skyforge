// Water shader. The `Frame` declaration, `apply_fog` and `ambient_light`
// come from shader.wgsl (see `water_shader_source`).
//
// Drawn after everything opaque, with the depth buffer bound read-only so
// the water in front of the scene can be measured, over a copy of the
// opaque scene (`t_scene`) that it refracts and reflects. See `water.rs`
// for the model; `composite` there is the CPU twin of `fs_water`.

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
    distortion: vec4<f32>,
    depth: vec4<f32>,
    layers: array<vec4<f32>, 3>,
};

@group(1) @binding(0) var<uniform> water: Water;
@group(1) @binding(1) var t_depth: texture_depth_2d;
@group(1) @binding(2) var t_noise0: texture_2d<f32>;
@group(1) @binding(3) var s_noise: sampler;
@group(1) @binding(4) var t_noise1: texture_2d<f32>;
@group(1) @binding(5) var t_noise2: texture_2d<f32>;
// The opaque scene behind the water, drawn before this pass.
@group(1) @binding(6) var t_scene: texture_2d<f32>;
@group(1) @binding(7) var s_scene: sampler;

// `SHORE_FADE` and `NO_SCENE_PATH` in water.rs.
const SHORE_FADE: f32 = 8.0;
const NO_SCENE_PATH: f32 = 1.0e5;

// Screen-space reflection march: steps, first step and growth (world
// units), longest ray, and the thickness a surface is assumed to have.
const SSR_STEPS: i32 = 40;
const SSR_FIRST_STEP: f32 = 16.0;
const SSR_GROWTH: f32 = 1.15;
const SSR_MAX_DISTANCE: f32 = 40000.0;
const SSR_REFINE: i32 = 5;

struct WaterIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(3) uv: vec2<f32>,
    // Alpha fades a water mesh out toward its edges; red 0 marks a shape
    // whose noise flows along its UVs (`WATER_FLOW_RED` in model.rs, 255
    // otherwise and on planes).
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
    // World-space surface normal (+z on planes).
    @location(2) normal: vec3<f32>,
    // Mesh UV in world units (a stream's flow) and 1 when the noise
    // follows it instead of world XY.
    @location(3) flow_uv: vec2<f32>,
    @location(4) flowing: f32,
};

@vertex
fn vs_water(v: WaterIn) -> WaterOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    let world = model * vec4<f32>(v.position, 1.0);
    var o: WaterOut;
    o.clip = frame.view_proj * world;
    o.world = world.xyz;
    o.fade = v.color.a;
    o.flow_uv = v.uv;
    o.flowing = select(0.0, 1.0, v.color.r < 0.5);
    o.normal = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz) * v.normal;
    return o;
}

// Whether the eye sees surface point `at` from below: it lies behind the
// surface's plane there, the normal turned to face up (a zero normal is
// up). `seen_from_below` in water.rs is the CPU twin (#116: comparing
// heights hid the parts of sloped meshes above eye height).
fn seen_from_below(normal: vec3<f32>, at: vec3<f32>, eye: vec3<f32>) -> bool {
    var n = normal;
    if dot(n, n) < 1e-12 {
        n = vec3<f32>(0.0, 0.0, 1.0);
    } else if n.z < 0.0 {
        n = -n;
    }
    return dot(n, eye - at) < 0.0;
}

// `WATER_INDEX` and `AIR_WATER_F0` in water.rs.
const WATER_INDEX: f32 = 1.33;
const AIR_WATER_F0: f32 = 0.02;

// The share of the surface seen from below that mirrors the water's own
// depths (`from_below` in water.rs): 1 past the critical angle (total
// internal reflection), Schlick's approximation before it.
fn from_below(cos_water: f32) -> f32 {
    let c = clamp(cos_water, 0.0, 1.0);
    let sin2_air = (1.0 - c * c) * WATER_INDEX * WATER_INDEX;
    if sin2_air >= 1.0 {
        return 1.0;
    }
    let cos_air = sqrt(1.0 - sin2_air);
    return AIR_WATER_F0 + (1.0 - AIR_WATER_F0) * pow(1.0 - cos_air, 5.0);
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

fn scene_depth(px: vec2<f32>) -> f32 {
    let size = vec2<i32>(water.screen.xy);
    let p = clamp(vec2<i32>(px), vec2<i32>(0), size - vec2<i32>(1));
    return textureLoad(t_depth, p, 0);
}

// Pixel coordinates of world point `p`; z is the clip w (<= 0 behind the
// eye).
fn to_pixel(p: vec3<f32>) -> vec3<f32> {
    let c = frame.view_proj * vec4<f32>(p, 1.0);
    let ndc = c.xy / max(c.w, 1e-4);
    return vec3<f32>(
        (ndc.x * 0.5 + 0.5) * water.screen.x,
        (0.5 - ndc.y * 0.5) * water.screen.y,
        c.w,
    );
}

// One noise layer. Over world XY it scrolls along the layer's wind
// heading; on a stream mesh (`flowing`) it follows the mesh's UVs, in
// world units, and scrolls along V at the layer's speed (TODO(unverified):
// the direction along V; the noise slope is not turned to the flow).
fn layer_normal(
    t: texture_2d<f32>,
    l: vec4<f32>,
    xy: vec2<f32>,
    flow_uv: vec2<f32>,
    flowing: f32,
) -> vec2<f32> {
    let planar = xy * l.z + l.xy * water.params.w;
    let along = flow_uv * l.z + vec2<f32>(0.0, length(l.xy)) * water.params.w;
    let uv = select(planar, along, flowing > 0.5);
    return (textureSample(t, s_noise, uv).xy * 2.0 - 1.0) * l.w;
}

fn noise_slope(world: vec3<f32>, flow_uv: vec2<f32>, flowing: f32) -> vec2<f32> {
    return layer_normal(t_noise0, water.layers[0], world.xy, flow_uv, flowing)
        + layer_normal(t_noise1, water.layers[1], world.xy, flow_uv, flowing)
        + layer_normal(t_noise2, water.layers[2], world.xy, flow_uv, flowing);
}

// Share of an effect at vertical depth `depth` (`WaterStyle::at_depth`).
fn at_depth(share: f32, depth: f32) -> f32 {
    let t = clamp(depth / max(water.deep.w, 1.0), 0.0, 1.0);
    return share + (1.0 - share) * t;
}

// How far a screen point is from the border, as a 0..1 fade.
fn edge_fade(px: vec2<f32>) -> f32 {
    let uv = px / water.screen.xy;
    let e = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    return clamp(e / 0.08, 0.0, 1.0);
}

// Marches the reflected ray from `origin` along `dir` through the depth
// buffer. Returns the scene colour where it meets the scene and, in w,
// how much of it to trust (0 for no hit).
fn trace_reflection(origin: vec3<f32>, dir: vec3<f32>) -> vec4<f32> {
    let eye = frame.eye.xyz;
    var t_prev = 0.0;
    var t = SSR_FIRST_STEP;
    var step = SSR_FIRST_STEP;
    for (var i = 0; i < SSR_STEPS; i++) {
        let p = origin + dir * t;
        let s = to_pixel(p);
        if s.z <= 0.0 || s.x < 0.0 || s.y < 0.0 || s.x >= water.screen.x || s.y >= water.screen.y {
            break;
        }
        let d = scene_depth(s.xy);
        if d > 0.0 {
            let scene = scene_position(s.xy, d);
            let ray_dist = distance(eye, p);
            let scene_dist = distance(eye, scene);
            // The ray went behind the scene: refine between the last two
            // points, then accept unless it slipped behind a thin edge.
            if scene_dist < ray_dist {
                var lo = t_prev;
                var hi = t;
                for (var j = 0; j < SSR_REFINE; j++) {
                    let mid = 0.5 * (lo + hi);
                    let q = origin + dir * mid;
                    let sq = to_pixel(q);
                    let dq = scene_depth(sq.xy);
                    let behind = dq > 0.0 && distance(eye, scene_position(sq.xy, dq)) < distance(eye, q);
                    if behind {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let q = origin + dir * hi;
                let sq = to_pixel(q);
                let dq = scene_depth(sq.xy);
                let gap = distance(eye, q) - distance(eye, scene_position(sq.xy, max(dq, 1e-7)));
                if dq <= 0.0 || gap > max(step * 2.0, 32.0) {
                    return vec4<f32>(0.0);
                }
                let c = textureSampleLevel(t_scene, s_scene, sq.xy / water.screen.xy, 0.0).rgb;
                let fade = edge_fade(sq.xy) * (1.0 - clamp(t / SSR_MAX_DISTANCE, 0.0, 1.0));
                return vec4<f32>(c, fade);
            }
        }
        t_prev = t;
        step *= SSR_GROWTH;
        t += step;
        if t > SSR_MAX_DISTANCE {
            break;
        }
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_water(in: WaterOut) -> @location(0) vec4<f32> {
    // Sample the noise first (uniform control flow).
    let slope = noise_slope(in.world, in.flow_uv, in.flowing);

    let to_eye = frame.eye.xyz - in.world;
    let dist = length(to_eye);
    let v = to_eye / max(dist, 1e-3);
    let below = seen_from_below(in.normal, in.world, frame.eye.xyz);

    // How much water lies in front of the scene straight behind the pixel.
    // Reverse-Z: 0 is the far plane, where nothing was drawn.
    let px = in.clip.xy;
    var depth = NO_SCENE_PATH;
    let d0 = scene_depth(px);
    if d0 > 0.0 {
        depth = max(in.world.z - scene_position(px, d0).z, 0.0);
    }
    if below {
        depth = 0.0;
    }

    // Ripples calm down with distance to avoid shimmer, and toward the
    // shore by the normals depth property.
    let calm = clamp(dist / 12000.0, 0.0, 0.8);
    let strength = (1.0 - calm) * at_depth(water.depth.z, depth);
    let n = normalize(vec3<f32>(slope * strength, 1.0));
    let c = clamp(dot(n, v), 0.0, 1.0);

    // Refraction: the scene seen through the surface, moved by the
    // ripples. Where the moved pixel shows something above the water, the
    // unmoved one is used, so nothing in front leaks into the water.
    let reference = water.distortion.z;
    let refr_scale = water.distortion.y * water.screen.x * at_depth(water.depth.y, depth)
        * min(1.0, reference / max(dist, 1.0));
    // The eye under water (`FrameUniform::under_water`) looking up at the
    // surface: what lies above it seen through the circle of refraction,
    // the fogged depths mirrored outside it. The frame's fog is the
    // under-water fog, counted along the way to the surface; the sky
    // (which is not fogged) gets it here.
    if below && frame.counts.w != 0u {
        let cos_water = clamp(-dot(n, v), 0.0, 1.0);
        let wpx = px + slope * strength * refr_scale;
        var window = textureSampleLevel(t_scene, s_scene, wpx / water.screen.xy, 0.0).rgb;
        if scene_depth(wpx) <= 0.0 {
            window = apply_fog(window, in.world);
        }
        let seen = mix(window, frame.fog_far.rgb, from_below(cos_water));
        let edge = clamp(in.fade, 0.0, 1.0);
        return vec4<f32>(seen * edge, edge);
    }
    var spx = px + slope * strength * refr_scale;
    let ds = scene_depth(spx);
    if ds > 0.0 && scene_position(spx, ds).z > in.world.z {
        spx = px;
    }
    let under_scene = textureSampleLevel(t_scene, s_scene, spx / water.screen.xy, 0.0).rgb;
    var path = NO_SCENE_PATH;
    var under_depth = depth;
    let dr = scene_depth(spx);
    if dr > 0.0 {
        let scene = scene_position(spx, dr);
        path = max(distance(scene, in.world), 0.0);
        under_depth = max(in.world.z - scene.z, 0.0);
    }

    let fog_near = water.shallow.w;
    let fog_far = water.deep.w;
    let fog_amount = water.reflection.w;
    var fog = clamp((path - fog_near) / max(fog_far - fog_near, 1.0), 0.0, 1.0) * fog_amount;
    // From below a surface that does not submerge the eye (a pond mesh
    // seen from under it) the above-water fog does not apply: leave the
    // surface clear rather than fogging what lies above it. Reflections
    // are off there already, as the depth below the surface is 0.
    if below {
        fog = 0.0;
        under_depth = 0.0;
    }
    let shore = clamp(depth / SHORE_FADE, 0.0, 1.0);

    // Body colour: shallow to deep, lit by the ambient and a share of the sun.
    let light = ambient_light(vec3<f32>(0.0, 0.0, 1.0)) + frame.sun_color.rgb * 0.5;
    let depth_t = clamp(under_depth / max(fog_far, 1.0), 0.0, 1.0);
    let body = mix(water.shallow.rgb, water.deep.rgb, depth_t) * light;

    // Reflection: the scene toward the mirrored view ray (normals scaled by
    // the reflection magnitude), else the sky (the reflection colour
    // indoors), blended from the solid reflection colour by the
    // reflectivity.
    let nr = normalize(mix(vec3<f32>(0.0, 0.0, 1.0), n, water.distortion.x));
    var r = reflect(-v, nr);
    r.z = abs(r.z);
    let up = smoothstep(0.0, 0.6, r.z);
    var sky = water.reflection.rgb;
    if water.sky_lower.w > 0.5 {
        sky = mix(water.sky_horizon.rgb, water.sky_upper.rgb, up);
    }
    var rendered = sky;
    if water.screen.z > 0.5 && !below && shore > 0.0 {
        let hit = trace_reflection(in.world, r);
        rendered = mix(sky, hit.rgb, hit.w);
    }
    let reflected = mix(water.reflection.rgb, rendered, water.sky_horizon.w);
    let f0 = water.params.x;
    let f = clamp(f0 + (1.0 - f0) * pow(1.0 - c, 5.0), 0.0, 1.0) * shore
        * at_depth(water.depth.x, depth);

    // Sun specular on the ripples.
    let to_sun = frame.to_sun.xyz;
    let h = normalize(v + to_sun);
    let spec_power = max(water.sky_upper.w, 1.0);
    let sun_up = smoothstep(0.0, 0.15, to_sun.z);
    let spec = frame.sun_color.rgb * pow(max(dot(n, h), 0.0), spec_power)
        * water.params.y * sun_up * shore * at_depth(water.depth.w, depth);

    // What the water adds over the scene (premultiplied by its coverage
    // `alpha`), fogged by distance; the scene copy is fogged already.
    let alpha = 1.0 - (1.0 - fog) * (1.0 - f);
    let src = body * fog * (1.0 - f) + reflected * f + spec;
    let fogged = apply_fog(src / max(alpha, 1e-4), in.world) * alpha;
    let added = select(src, fogged, alpha > 1e-4);
    let out = added + under_scene * (1.0 - alpha);
    let fade = clamp(in.fade, 0.0, 1.0);
    return vec4<f32>(out * fade, fade);
}

// The water's depth, written after its colour so the blended surfaces
// drawn after it are hidden where they lie under it (#115). Faded mesh
// edges (vertex alpha below a half) leave the depth alone.
@fragment
fn fs_water_depth(in: WaterOut) -> @location(0) vec4<f32> {
    if in.fade < 0.5 {
        discard;
    }
    // Seen from below the surface hides nothing: what lies above it
    // (fire, rain, glass) stays visible through the circle of refraction.
    if seen_from_below(in.normal, in.world, frame.eye.xyz) {
        discard;
    }
    return vec4<f32>(0.0);
}

// Copies the opaque scene into the target before the water is drawn over
// it.
struct BlitOut {
    @builtin(position) clip: vec4<f32>,
};

@vertex
fn vs_blit(@builtin(vertex_index) i: u32) -> BlitOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: BlitOut;
    o.clip = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

@fragment
fn fs_blit(in: BlitOut) -> @location(0) vec4<f32> {
    return textureLoad(t_scene, vec2<i32>(in.clip.xy), 0);
}
