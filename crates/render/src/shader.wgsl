// First-pass BSLightingShader approximation.
//
// Default (gamma) mode matches the original: textures sampled as UNORM,
// colours used as authored, lighting maths on gamma-encoded values, UNORM
// target. The optional linear mode (frame.counts.y == 1) samples colour
// through sRGB views, linearises vertex colours here and uniform colours on
// the CPU, and writes to an sRGB target.
// base * (ambient + diffuse) + specular + emissive. Normal maps are tangent space (DirectX convention:
// green follows +dP/dv in NIF UV space) or model space; the normal map
// alpha masks specular.

struct PointLight {
    position_radius: vec4<f32>,
    color: vec4<f32>,
};

struct Frame {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    to_sun: vec4<f32>,
    sun_color: vec4<f32>,
    ambient: vec4<f32>,
    fog_near: vec4<f32>,
    fog_far: vec4<f32>,
    fog_params: vec4<f32>,
    counts: vec4<u32>,
    ambient_cube: array<vec4<f32>, 6>,
    points: array<PointLight, 16>,
};

struct Material {
    uv: vec4<f32>,
    emissive: vec4<f32>,
    specular: vec4<f32>,
    // glossiness, opacity, alpha threshold, envmap scale
    params: vec4<f32>,
    // flag bits, alpha function
    flags: vec4<u32>,
};

const VERTEX_COLORS: u32 = 1u;
const VERTEX_ALPHA: u32 = 2u;
const MODEL_SPACE_NORMALS: u32 = 4u;
const SPECULAR: u32 = 8u;
const GLOW_MAP: u32 = 16u;
const OWN_EMIT: u32 = 32u;
const UNLIT: u32 = 64u;
const NORMAL_MAP: u32 = 128u;
const TWO_SIDED: u32 = 256u;
const FOG_TO_BLACK: u32 = 512u;
const TINT: u32 = 1024u;
const SPEC_MAP: u32 = 2048u;
const FACE_TINT: u32 = 4096u;
const SKIN_TINT: u32 = 8192u;
const FACE_DETAIL: u32 = 16384u;
const BLENDED: u32 = 32768u;
const EXTERNAL_EMITTANCE: u32 = 65536u;

@group(0) @binding(0) var<uniform> frame: Frame;

@group(1) @binding(0) var<uniform> mat: Material;
@group(1) @binding(1) var t_diffuse: texture_2d<f32>;
@group(1) @binding(2) var t_normal: texture_2d<f32>;
@group(1) @binding(3) var t_glow: texture_2d<f32>;
@group(1) @binding(4) var s_tex: sampler;
// Face tint map (texture slot 6 of face shaders), neutral grey otherwise.
@group(1) @binding(5) var t_tint: texture_2d<f32>;
// Face detail map (texture slot 3 of face shaders, raw UNORM), white
// otherwise.
@group(1) @binding(6) var t_detail: texture_2d<f32>;

// The shipped blank detail map's constant value: a detail map scales the
// diffuse colour relative to it.
const BLANK_DETAIL: vec3<f32> = vec3<f32>(66.0, 65.0, 66.0) / 255.0;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
    // External emittance colour (gamma encoded), alpha 1 when set.
    @location(9) emittance: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    // Model rotation columns, for model-space normal maps.
    @location(5) r0: vec3<f32>,
    @location(6) r1: vec3<f32>,
    @location(7) r2: vec3<f32>,
    // Actor skin tone and hair colour (alpha 1 when set), per instance.
    @location(8) @interpolate(flat) skin: vec4<f32>,
    @location(9) @interpolate(flat) hair: vec4<f32>,
    // The instance's external emittance colour, alpha 1 when set.
    @location(10) @interpolate(flat) emittance: vec4<f32>,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

// Colour (texture or tint) values in the active shading space to gamma
// encoding and back: the skin blends are defined on gamma values.
fn to_gamma(c: vec3<f32>) -> vec3<f32> {
    if frame.counts.y == 1u {
        return linear_to_srgb(c);
    }
    return c;
}

fn from_gamma(c: vec3<f32>) -> vec3<f32> {
    if frame.counts.y == 1u {
        return srgb_to_linear(c);
    }
    return c;
}

// An instance tint (RGBA8, gamma encoded; 0 = not set) as RGB plus a
// "set" alpha.
fn tint_color(packed: u32) -> vec4<f32> {
    if packed == 0u {
        return vec4<f32>(0.0);
    }
    var rgb = unpack4x8unorm(packed).rgb;
    if frame.counts.y == 1u {
        rgb = srgb_to_linear(rgb);
    }
    return vec4<f32>(rgb, 1.0);
}

// Overlay blend per channel; twin of `overlay` in material.rs.
fn overlay(base: vec3<f32>, tint: vec3<f32>) -> vec3<f32> {
    return select(
        vec3<f32>(1.0) - 2.0 * (vec3<f32>(1.0) - base) * (vec3<f32>(1.0) - tint),
        2.0 * base * tint,
        base < vec3<f32>(0.5),
    );
}

// Shared vertex stage: `model` takes the vertex to world space.
fn shade_vertex(model: mat4x4<f32>, position: vec3<f32>, normal: vec3<f32>, tangent: vec4<f32>, uv: vec2<f32>, color: vec4<f32>, skin: u32, hair: u32) -> VsOut {
    let rot = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
    let world = model * vec4<f32>(position, 1.0);
    var o: VsOut;
    o.clip = frame.view_proj * world;
    o.world = world.xyz;
    // Placement scale is uniform in Skyrim, so the rotation part is a
    // valid normal matrix up to length.
    o.normal = rot * normal;
    o.tangent = vec4<f32>(rot * tangent.xyz, tangent.w);
    o.uv = uv * mat.uv.zw + mat.uv.xy;
    // Vertex colours are gamma-encoded like textures.
    var rgb = color.rgb;
    if frame.counts.y == 1u {
        rgb = srgb_to_linear(rgb);
    }
    o.color = vec4<f32>(rgb, color.a);
    o.r0 = model[0].xyz;
    o.r1 = model[1].xyz;
    o.r2 = model[2].xyz;
    o.skin = tint_color(skin);
    o.hair = tint_color(hair);
    o.emittance = vec4<f32>(0.0);
    return o;
}

@vertex
fn vs_main(v: VsIn) -> VsOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    var o = shade_vertex(model, v.position, v.normal, v.tangent, v.uv, v.color, 0u, 0u);
    o.emittance = vec4<f32>(from_gamma(v.emittance.rgb), v.emittance.a);
    return o;
}

// GPU skinning: the bone palette of every drawn actor shape, `B * S` per
// bone (see `skin.rs`), indexed from the instance's palette base.
@group(2) @binding(0) var<storage, read> bones: array<mat4x4<f32>>;

struct VsSkinnedIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
    @location(9) bone_ids: vec4<u32>,
    @location(10) weights: vec4<f32>,
    @location(11) morph: vec3<f32>,
    @location(12) palette: u32,
    @location(13) morph_factor: f32,
    // Packed skin tone and hair colour.
    @location(14) tints: vec2<u32>,
    // Normal and tangent offsets toward the weight sibling, halved, as
    // snorm16 pairs: (n.x, n.y), (n.z, t.x), (t.y, t.z).
    @location(15) morph_dirs: vec3<u32>,
};

@vertex
fn vs_skinned(v: VsSkinnedIn) -> VsOut {
    var skin = mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    var total = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let w = v.weights[i];
        if w > 0.0 {
            skin += bones[v.palette + v.bone_ids[i]] * w;
            total += w;
        }
    }
    if total <= 0.0 {
        skin = bones[v.palette];
    }
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3) * skin;
    let position = v.position + v.morph * v.morph_factor;
    var normal = v.normal;
    var tangent = v.tangent;
    if v.morph_factor != 0.0 {
        let a = unpack2x16snorm(v.morph_dirs.x) * 2.0;
        let b = unpack2x16snorm(v.morph_dirs.y) * 2.0;
        let c = unpack2x16snorm(v.morph_dirs.z) * 2.0;
        let n = v.normal + vec3<f32>(a.x, a.y, b.x) * v.morph_factor;
        let t = v.tangent.xyz + vec3<f32>(b.y, c.x, c.y) * v.morph_factor;
        // Opposite directions blend to nothing: keep the file's own then.
        normal = select(v.normal, normalize(n), dot(n, n) > 1e-8);
        tangent = vec4<f32>(select(v.tangent.xyz, normalize(t), dot(t, t) > 1e-8), v.tangent.w);
    }
    return shade_vertex(model, position, normal, tangent, v.uv, v.color, v.tints.x, v.tints.y);
}

fn alpha_passes(func: u32, a: f32, t: f32) -> bool {
    switch func {
        case 1u: { return a < t; }
        case 2u: { return a == t; }
        case 3u: { return a <= t; }
        case 4u: { return a > t; }
        case 5u: { return a != t; }
        case 6u: { return a >= t; }
        case 7u: { return false; }
        default: { return true; }
    }
}

fn has(bit: u32) -> bool {
    return (mat.flags.x & bit) != 0u;
}

// Distance fog; twin of `Fog::at` in lights.rs (formula documented there).
// Additive layers fade to black instead of the fog colour.
fn apply_fog(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    if frame.fog_params.z == 0.0 {
        return color;
    }
    let near = frame.fog_near.w;
    let far = frame.fog_far.w;
    let d = distance(frame.eye.xyz, world);
    var t = select(0.0, 1.0, d >= far);
    if far > near {
        t = clamp((d - near) / (far - near), 0.0, 1.0);
    }
    let power = select(1.0, frame.fog_params.x, frame.fog_params.x > 0.0);
    let fmax = select(1.0, min(frame.fog_params.y, 1.0), frame.fog_params.y > 0.0);
    let amount = min(pow(t, power), fmax);
    var fog = mix(frame.fog_near.rgb, frame.fog_far.rgb, t);
    if has(FOG_TO_BLACK) {
        fog = vec3<f32>(0.0);
    }
    return mix(color, fog, amount);
}

// Ambient light for normal `n`: the directional cube when set, else the flat
// colour. Cube faces are +X, -X, +Y, -Y, +Z, -Z weighted by the squared
// normal (the usual ambient cube).
fn ambient_light(n: vec3<f32>) -> vec3<f32> {
    if frame.counts.z == 0u {
        return frame.ambient.rgb;
    }
    let w = n * n;
    let cx = select(frame.ambient_cube[1].rgb, frame.ambient_cube[0].rgb, n.x >= 0.0);
    let cy = select(frame.ambient_cube[3].rgb, frame.ambient_cube[2].rgb, n.y >= 0.0);
    let cz = select(frame.ambient_cube[5].rgb, frame.ambient_cube[4].rgb, n.z >= 0.0);
    return cx * w.x + cy * w.y + cz * w.z;
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // Sample everything up front (uniform control flow).
    let diffuse = textureSample(t_diffuse, s_tex, in.uv);
    let nmap = textureSample(t_normal, s_tex, in.uv);
    let glow = textureSample(t_glow, s_tex, in.uv);

    var base = diffuse;
    // Skin: the baked face tint map of a FaceGen head, else the actor's
    // skin tone (QNAM), overlaid on the diffuse map; then the face detail
    // map. Both blends work on gamma values, in either shading space.
    // (`has` reads a uniform, so the samples stay in uniform control flow.)
    if has(FACE_TINT) {
        let face_tint = textureSample(t_tint, s_tex, in.uv);
        base = vec4<f32>(from_gamma(overlay(to_gamma(base.rgb), to_gamma(face_tint.rgb))), base.a);
    } else if has(SKIN_TINT) && in.skin.a > 0.0 {
        base = vec4<f32>(from_gamma(overlay(to_gamma(base.rgb), to_gamma(in.skin.rgb))), base.a);
    }
    if has(FACE_DETAIL) {
        let detail = textureSample(t_detail, s_tex, in.uv).rgb;
        let g = clamp(to_gamma(base.rgb) * detail / BLANK_DETAIL, vec3<f32>(0.0), vec3<f32>(1.0));
        base = vec4<f32>(from_gamma(g), base.a);
    }
    if has(TINT) {
        // Hair: the actor's hair colour when it has one, else the NIF's.
        var hair = unpack4x8unorm(mat.flags.z).rgb;
        if in.hair.a > 0.0 {
            hair = in.hair.rgb;
        }
        base = vec4<f32>(base.rgb * hair, base.a);
    }
    if has(VERTEX_COLORS) {
        base = vec4<f32>(base.rgb * in.color.rgb, base.a);
    }
    if has(VERTEX_ALPHA) {
        base.a = base.a * in.color.a;
    }
    base.a = base.a * mat.params.y;
    if !alpha_passes(mat.flags.y, base.a, mat.params.z) {
        discard;
    }
    // Opaque and alpha-tested surfaces cover what is behind them: the
    // texture and vertex alpha only fed the test above.
    let out_alpha = select(1.0, base.a, has(BLENDED));

    // External_Emittance: the placing reference's emittance colour (a
    // light, or a region's weather by time of day) multiplies the NIF's
    // emissive colour; without one the NIF's colour stands. UNVERIFIED:
    // multiply rather than replace (vanilla's windows store white).
    var emissive = mat.emissive.rgb;
    if has(EXTERNAL_EMITTANCE) && in.emittance.a > 0.0 {
        emissive = emissive * in.emittance.rgb;
    }

    if has(UNLIT) {
        return vec4<f32>(apply_fog(base.rgb * emissive * mat.emissive.w, in.world), out_alpha);
    }

    var n = normalize(in.normal);
    if !front && has(TWO_SIDED) {
        n = -n;
    }
    var spec_mask = 1.0;
    if has(NORMAL_MAP) {
        let t_n = nmap.xyz * 2.0 - 1.0;
        if has(MODEL_SPACE_NORMALS) {
            // Model-space maps store (x, z, y) in (r, g, b); see
            // tests/real_data.rs `model_space_normal_maps_store_xzy`.
            n = normalize(mat3x3<f32>(in.r0, in.r1, in.r2) * t_n.xzy);
            // Specular comes from the slot-7 map (red) when present.
            if has(SPEC_MAP) {
                spec_mask = glow.r;
            }
            if !front && has(TWO_SIDED) {
                n = -n;
            }
        } else {
            let t = normalize(in.tangent.xyz - n * dot(n, in.tangent.xyz));
            let b = cross(n, t) * in.tangent.w;
            n = normalize(t * t_n.x + b * t_n.y + n * t_n.z);
            spec_mask = nmap.a;
        }
    }

    let view = normalize(frame.eye.xyz - in.world);
    let gloss = max(mat.params.x, 1.0);
    let spec_on = has(SPECULAR);

    var light = ambient_light(n);
    var spec = vec3<f32>(0.0);

    let l_sun = frame.to_sun.xyz;
    let ndl_sun = max(dot(n, l_sun), 0.0);
    light += frame.sun_color.rgb * ndl_sun;
    if spec_on {
        let h = normalize(l_sun + view);
        spec += frame.sun_color.rgb * pow(max(dot(n, h), 0.0), gloss) * ndl_sun;
    }

    let count = min(frame.counts.x, 16u);
    for (var i = 0u; i < count; i++) {
        let p = frame.points[i];
        let to_l = p.position_radius.xyz - in.world;
        let d = length(to_l);
        let r = max(p.position_radius.w, 1e-3);
        // Linear fade to the radius, shaped by the light's falloff exponent
        // (color.w); negative lights carry a negative colour.
        let att = pow(clamp(1.0 - d / r, 0.0, 1.0), max(p.color.w, 0.01));
        let l = to_l / max(d, 1e-4);
        let ndl = max(dot(n, l), 0.0);
        light += p.color.rgb * ndl * att;
        if spec_on {
            let h = normalize(l + view);
            spec += p.color.rgb * pow(max(dot(n, h), 0.0), gloss) * ndl * att;
        }
    }

    // Emission: the glow map's colour, else the surface's own colour
    // (Own_Emit tints the diffuse, it does not paint the emissive colour
    // over it: glowing windows keep their mullions, nirnroot its leaves).
    // The glow map is not also multiplied by the diffuse: deathbell's glow
    // slot holds its own diffuse texture, and with the diffuse multiplied
    // in, Falmer totem crystals, lexicon runes and Falmer drips go dark.
    var emit = vec3<f32>(0.0);
    if has(GLOW_MAP) {
        emit = glow.rgb * emissive * mat.emissive.w;
    } else if has(OWN_EMIT) {
        emit = base.rgb * emissive * mat.emissive.w;
    }

    let color = base.rgb * max(light, vec3<f32>(0.0))
        + spec * mat.specular.rgb * mat.specular.w * spec_mask
        + emit;
    return vec4<f32>(apply_fog(color, in.world), out_alpha);
}
