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
    // parallax height scale, parallax occlusion passes
    parallax: vec4<f32>,
    // effect falloff: start, stop (cosines), start and stop opacity
    falloff: vec4<f32>,
    // membrane fill and edge colour and alpha
    fill: vec4<f32>,
    edge: vec4<f32>,
    // membrane edge falloff exponent, holes threshold
    membrane: vec4<f32>,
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
const ENV_MAP: u32 = 131072u;
const ENV_MASK: u32 = 262144u;
const PARALLAX: u32 = 524288u;
const PARALLAX_OCCLUSION: u32 = 1048576u;
const DECAL: u32 = 2097152u;
const PALETTE_COLOR: u32 = 4194304u;
const PALETTE_ALPHA: u32 = 8388608u;
const FALLOFF: u32 = 16777216u;
const MEMBRANE: u32 = 33554432u;
const EDGE_INVERSE: u32 = 67108864u;
const HOLES: u32 = 134217728u;
const MODULATE: u32 = 268435456u;
const COVER: u32 = 536870912u;

@group(0) @binding(0) var<uniform> frame: Frame;

// The sun's shadow maps (shadow.rs); taken as a whole by the passes with
// their own shaders and left out where there are none (`shadow_source`).
const MAX_CASCADES: u32 = 4u;
// The part of a map's half width over which it blends into the next one.
const CASCADE_BLEND: f32 = 0.1;
// Texels a look-up may reach from its point.
const TAPS: f32 = 5.0;

struct SunShadow {
    // World to each map, reverse-Z.
    view_proj: array<mat4x4<f32>, 4>,
    // World units a texel covers, by map.
    texel: vec4<f32>,
    // x: maps, y: shadow distance, z: fade range before it, w: 1 / size.
    params: vec4<f32>,
};
@group(0) @binding(1) var<uniform> sun_maps: SunShadow;
@group(0) @binding(2) var t_sun_depth: texture_depth_2d_array;
@group(0) @binding(3) var s_sun_depth: sampler_comparison;

// `world` in map `i`: where in the texture, and its depth.
fn sun_map_at(i: u32, world: vec3<f32>) -> vec3<f32> {
    let p = sun_maps.view_proj[i] * vec4<f32>(world, 1.0);
    return vec3<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5, p.z);
}

// The share of the sun map `i` lets through at `world`, whose surface
// faces `n`: nine filtered taps under a tent. The point is first moved off
// its surface by as much as the taps reach along it, so that a slope does
// not shade itself.
fn sun_through_map(i: u32, world: vec3<f32>, n: vec3<f32>) -> f32 {
    let ndl = clamp(dot(n, frame.to_sun.xyz), 0.0, 1.0);
    let off = sun_maps.texel[i] * (0.5 + 2.0 * sqrt(1.0 - ndl * ndl));
    let at = sun_map_at(i, world + n * off);
    var lit = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let w = f32((2 - abs(x)) * (2 - abs(y))) / 16.0;
            let uv = at.xy + vec2<f32>(f32(x), f32(y)) * sun_maps.params.w;
            lit += w * textureSampleCompareLevel(t_sun_depth, s_sun_depth, uv, i, at.z);
        }
    }
    return lit;
}

// The share of the sun that reaches `world`, on a surface whose own normal
// (not the normal map's) is `n`: 1 in the open and past the shadow
// distance.
fn sun_shadow(world: vec3<f32>, n: vec3<f32>) -> f32 {
    let maps = min(u32(sun_maps.params.x), MAX_CASCADES);
    let fade = clamp((sun_maps.params.y - distance(frame.eye.xyz, world)) / max(sun_maps.params.z, 1.0), 0.0, 1.0);
    if maps == 0u || fade <= 0.0 {
        return 1.0;
    }
    // The finest map that holds the point, blended into the next one along
    // its edge.
    for (var i = 0u; i < maps; i++) {
        let at = abs(sun_map_at(i, world).xy * 2.0 - 1.0);
        let inside = 1.0 - max(at.x, at.y) - 2.0 * TAPS * sun_maps.params.w;
        if inside <= 0.0 {
            continue;
        }
        var lit = sun_through_map(i, world, n);
        if inside < CASCADE_BLEND && i + 1u < maps {
            lit = mix(sun_through_map(i + 1u, world, n), lit, inside / CASCADE_BLEND);
        }
        return mix(1.0, lit, fade);
    }
    return 1.0;
}
// End of the sun's shadow maps.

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
// Environment cube map (texture slot 4 of the envmap and eye types),
// black otherwise.
@group(1) @binding(7) var t_env: texture_cube<f32>;
// Environment mask (slot 5, red), white otherwise.
@group(1) @binding(8) var t_env_mask: texture_2d<f32>;
// Height map (slot 3 of the parallax types), mid grey otherwise.
@group(1) @binding(9) var t_height: texture_2d<f32>;

// One-sample parallax: the coordinates move along the tangent-space view
// direction by `height * PARALLAX_SCALE + PARALLAX_BIAS` (mid grey stays
// put). Twin of `PARALLAX_SCALE` / `PARALLAX_BIAS` in material.rs.
const PARALLAX_SCALE: f32 = 0.08;
const PARALLAX_BIAS: f32 = -0.04;

// Alpha-tested coverage kept at distance: the alpha of a minified texture
// is scaled by `1 + lod * ALPHA_MIP_SCALE` before the test, so foliage
// whose mips average its alpha toward the threshold does not thin out.
// Twin of `alpha_mip_scale` in material.rs.
const ALPHA_MIP_SCALE: f32 = 0.25;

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
    // Invariant: the blood pass is drawn at exactly the depth of the skin.
    @invariant @builtin(position) clip: vec4<f32>,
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
    // Blood only: the place in the decal's box, and how far the surface
    // faces the way the decal does.
    @location(11) blood: vec4<f32>,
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
    o.blood = vec4<f32>(0.0);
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

// The blended bone matrix of a skinned vertex.
fn skin_matrix(ids: vec4<u32>, weights: vec4<f32>, palette: u32) -> mat4x4<f32> {
    var skin = mat4x4<f32>(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    var total = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let w = weights[i];
        if w > 0.0 {
            skin += bones[palette + ids[i]] * w;
            total += w;
        }
    }
    if total <= 0.0 {
        skin = bones[palette];
    }
    return skin;
}

@vertex
fn vs_skinned(v: VsSkinnedIn) -> VsOut {
    let skin = skin_matrix(v.bone_ids, v.weights, v.palette);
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

// What the sun sees of a shape, drawn into a shadow map (`frame.view_proj`
// is the map's): its depth, with the holes of its alpha test.
struct CasterOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
};

fn cast_vertex(world: vec4<f32>, uv: vec2<f32>, alpha: f32) -> CasterOut {
    var o: CasterOut;
    o.clip = frame.view_proj * world;
    // Nearer the sun than the map's depth goes: at its near end.
    o.clip.z = min(o.clip.z, o.clip.w);
    o.uv = uv * mat.uv.zw + mat.uv.xy;
    o.alpha = select(1.0, alpha, has(VERTEX_ALPHA)) * mat.params.y;
    return o;
}

@vertex
fn vs_cast(v: VsIn) -> CasterOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3);
    return cast_vertex(model * vec4<f32>(v.position, 1.0), v.uv, v.color.a);
}

struct VsSkinnedCastIn {
    @location(0) position: vec3<f32>,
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
};

@vertex
fn vs_cast_skinned(v: VsSkinnedCastIn) -> CasterOut {
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3) * skin_matrix(v.bone_ids, v.weights, v.palette);
    let position = v.position + v.morph * v.morph_factor;
    return cast_vertex(model * vec4<f32>(position, 1.0), v.uv, v.color.a);
}

@fragment
fn fs_cast(in: CasterOut) {
    // Raised by the mip level where `shade_fragment` does it.
    let raise = alpha_mip_scale(in.uv);
    var alpha = textureSample(t_diffuse, s_tex, in.uv).a * in.alpha;
    if !has(BLENDED) || has(COVER) {
        alpha = alpha * raise;
    }
    if !alpha_passes(mat.flags.y, alpha, mat.params.z) {
        discard;
    }
}

// Blood over a skinned shape: the shape posed as `vs_skinned` does it,
// textured by where each vertex lies in the decal's box in the rest pose
// (see body.rs). `p0` to `p2` are the rows taking a vertex into the box.
struct VsBloodIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) p0: vec4<f32>,
    @location(3) p1: vec4<f32>,
    @location(4) p2: vec4<f32>,
    @location(5) m0: vec4<f32>,
    @location(6) m1: vec4<f32>,
    @location(7) m2: vec4<f32>,
    @location(8) m3: vec4<f32>,
    @location(9) bone_ids: vec4<u32>,
    @location(10) weights: vec4<f32>,
    @location(11) morph: vec3<f32>,
    @location(12) palette: u32,
    @location(13) morph_factor: f32,
};

@vertex
fn vs_blood(v: VsBloodIn) -> VsOut {
    let skin = skin_matrix(v.bone_ids, v.weights, v.palette);
    let model = mat4x4<f32>(v.m0, v.m1, v.m2, v.m3) * skin;
    let position = v.position + v.morph * v.morph_factor;
    let at = vec4<f32>(position, 1.0);
    let local = vec3<f32>(dot(v.p0, at), dot(v.p1, at), dot(v.p2, at));
    let n = normalize(v.normal);
    // The decal's u and v run along its x and against its y.
    let t = normalize(v.p0.xyz - n * dot(n, v.p0.xyz));
    let w = select(-1.0, 1.0, dot(cross(n, t), v.p1.xyz) >= 0.0);
    let uv = vec2<f32>(local.x + 0.5, 0.5 - local.y);
    var o = shade_vertex(model, position, v.normal, vec4<f32>(t, w), uv, vec4<f32>(1.0), 0u, 0u);
    o.blood = vec4<f32>(local, dot(n, normalize(v.p2.xyz)));
    return o;
}

// Outside the box, or on a surface turned away from the decal, nothing.
@fragment
fn fs_blood(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = shade_fragment(in, front);
    if any(abs(in.blood.xyz) > vec3<f32>(0.5)) || in.blood.w < 0.2 {
        discard;
    }
    return c;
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

// The view-angle falloff of an effect's opacity; twin of
// `Falloff::opacity` in effect.rs.
fn falloff(n_dot_v: f32) -> f32 {
    let x = abs(n_dot_v);
    let span = mat.falloff.y - mat.falloff.x;
    var t = select(0.0, 1.0, (x - mat.falloff.x) * sign(span) >= 0.0);
    if abs(span) >= 1e-6 {
        t = clamp((x - mat.falloff.x) / span, 0.0, 1.0);
    }
    let s = t * t * (3.0 - 2.0 * t);
    let a = max(mat.falloff.z, 0.0);
    let b = min(mat.falloff.w, 1.0);
    return a + (b - a) * s;
}

// Distance fog; twin of `Fog::at` in lights.rs (formula documented there).
// Additive layers fade to black instead of the fog colour.
fn apply_fog(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    if frame.fog_params.z == 0.0 {
        return color;
    }
    let near = frame.fog_near.w;
    let far = frame.fog_far.w;
    var d = distance(frame.eye.xyz, world);
    // The eye under water (`FrameUniform::under_water`): only the part of
    // the view ray below the surface counts (`distance_under_water` in
    // lights.rs).
    if frame.counts.w != 0u {
        let dz = world.z - frame.eye.z;
        if world.z > frame.fog_params.w && dz > 0.0 {
            d = d * clamp((frame.fog_params.w - frame.eye.z) / dz, 0.0, 1.0);
        }
    }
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

// The share of light from `world` that reaches an eye under water through
// the surface: 1 under it, else what `from_below` does not mirror, for a
// level surface (the static blended surfaces and the effects above the
// water are drawn after it and are not in the copy it refracts). 1 also for
// the view model (counts.w 2), which nothing of the world covers.
fn through_surface(world: vec3<f32>) -> f32 {
    if frame.counts.w != 1u || world.z <= frame.fog_params.w {
        return 1.0;
    }
    let to = world - frame.eye.xyz;
    return 1.0 - from_below(to.z / max(length(to), 1e-3));
}

// Ambient light for normal `n`: the directional cube when set, else the flat
// colour. The cube is in the records' order, +X, -X, +Y, -Y, +Z, -Z, and
// each colour is named for the way its light travels, so a face takes the
// one opposite its normal (-Z, the light from the sky, on a floor), weighted
// by the squared normal. TODO(unverified) for X and Y: docs/rendering.md,
// "The directional ambient".
fn ambient_light(n: vec3<f32>) -> vec3<f32> {
    if frame.counts.z == 0u {
        return frame.ambient.rgb;
    }
    let w = n * n;
    let cx = select(frame.ambient_cube[0].rgb, frame.ambient_cube[1].rgb, n.x >= 0.0);
    let cy = select(frame.ambient_cube[2].rgb, frame.ambient_cube[3].rgb, n.y >= 0.0);
    let cz = select(frame.ambient_cube[4].rgb, frame.ambient_cube[5].rgb, n.z >= 0.0);
    return cx * w.x + cy * w.y + cz * w.z;
}

// The tangent frame (tangent, bitangent, normal) of a fragment, before
// normal mapping.
fn tangent_frame(in: VsOut, front: bool) -> mat3x3<f32> {
    var n = normalize(in.normal);
    if !front && has(TWO_SIDED) {
        n = -n;
    }
    let t = normalize(in.tangent.xyz - n * dot(n, in.tangent.xyz));
    let b = cross(n, t) * in.tangent.w;
    return mat3x3<f32>(t, b, n);
}

// Texture coordinates moved by the height map: one sample for the
// parallax type, a march through the height field for parallax occlusion.
// `height` is the height map at the unmoved coordinates; `dx`, `dy` their
// screen derivatives (the march samples by gradient, outside uniform
// control flow).
fn parallax_uv(in: VsOut, front: bool, height: f32, dx: vec2<f32>, dy: vec2<f32>) -> vec2<f32> {
    if !has(PARALLAX) {
        return in.uv;
    }
    let tbn = tangent_frame(in, front);
    let v = normalize(frame.eye.xyz - in.world);
    let v_ts = vec3<f32>(dot(v, tbn[0]), dot(v, tbn[1]), dot(v, tbn[2]));
    if !has(PARALLAX_OCCLUSION) {
        return in.uv + v_ts.xy * (height * PARALLAX_SCALE + PARALLAX_BIAS);
    }
    // Steep parallax: step down from the top of the height field until
    // under it, then interpolate between the last two steps.
    let steps = clamp(mat.parallax.y, 4.0, 32.0);
    let depth = PARALLAX_SCALE * mat.parallax.x;
    let step = 1.0 / steps;
    let shift = v_ts.xy / max(v_ts.z, 0.25) * depth * step;
    var uv = in.uv;
    var layer = 0.0;
    var h = 1.0 - height;
    var prev_h = h;
    for (var i = 0; i < 32 && f32(i) < steps && layer < h; i++) {
        prev_h = h;
        uv -= shift;
        layer += step;
        h = 1.0 - textureSampleGrad(t_height, s_tex, uv, dx, dy).r;
    }
    let after = h - layer;
    let before = prev_h - (layer - step);
    let w = select(0.0, after / (after - before), abs(after - before) > 1e-5);
    return uv + shift * clamp(w, 0.0, 1.0);
}

// How much an alpha-tested texture's alpha is raised at mip level `lod`
// (see ALPHA_MIP_SCALE).
fn alpha_mip_scale(uv: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(t_diffuse));
    let dx = dpdx(uv) * size;
    let dy = dpdy(uv) * size;
    let lod = max(0.5 * log2(max(dot(dx, dx), dot(dy, dy))), 0.0);
    let levels = f32(textureNumLevels(t_diffuse) - 1u);
    return 1.0 + min(lod, levels) * ALPHA_MIP_SCALE;
}

@fragment
fn fs_main(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return seen_through_surface(shade_fragment(in, front), in.world);
}

// The skinned shapes are drawn before the water, blended ones (hair, beards,
// brows) included: they are in the copy it refracts, which mirrors them once.
@fragment
fn fs_skinned(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    return shade_fragment(in, front);
}

// A blended fragment above the water, for an eye under it, shows only
// through the surface. A multiplying one has no opacity to lower: it fades
// toward white, which leaves what is behind as it is for Zero/SrcColor (the
// multiplying pair of the game's NIFs) and DstColor/Zero (TODO(unverified):
// how the original draws effects above the water from below).
fn seen_through_surface(c: vec4<f32>, world: vec3<f32>) -> vec4<f32> {
    if !has(BLENDED) {
        return c;
    }
    let t = through_surface(world);
    if has(MODULATE) {
        // Other pairs (mods) have another neutral colour: none at all
        // past the critical angle.
        if t <= 0.0 {
            discard;
        }
        return vec4<f32>(mix(vec3<f32>(1.0), c.rgb, t), c.a);
    }
    // Blends that read the colour and not the alpha (mat.parallax.w).
    if mat.parallax.w > 0.5 {
        return c * t;
    }
    return vec4<f32>(c.rgb, c.a * t);
}

// The soft particle pass (`Renderer`'s particle pass): the scene's depth,
// read-only, and the camera's near plane (reverse infinite Z: the view
// distance of a depth value d is near / d, and 0 is infinitely far).
struct Soft {
    near: f32,
};
@group(2) @binding(1) var t_scene_depth: texture_depth_2d;
@group(2) @binding(2) var<uniform> soft: Soft;

// A soft effect (mat.parallax.z, the falloff depth in units, > 0) fades
// out over that distance as it nears the geometry behind it; the colour
// goes with the alpha when the blend does not read the alpha
// (mat.parallax.w = 1: additive One/One blends).
@fragment
fn fs_soft(in: VsOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    var c = seen_through_surface(shade_fragment(in, front), in.world);
    let depth = mat.parallax.z;
    if depth > 0.0 {
        let behind = textureLoad(t_scene_depth, vec2<i32>(in.clip.xy), 0);
        let here = soft.near / max(in.clip.z, 1e-9);
        let there = select(soft.near / behind, 1.0e9, behind <= 1e-9);
        let fade = clamp((there - here) / depth, 0.0, 1.0);
        c.a = c.a * fade;
        if mat.parallax.w > 0.5 {
            c = vec4<f32>(c.rgb * fade, c.a);
        }
    }
    return c;
}

fn shade_fragment(in: VsOut, front: bool) -> vec4<f32> {
    // Sample everything up front (uniform control flow).
    let height = textureSample(t_height, s_tex, in.uv).r;
    let uv = parallax_uv(in, front, height, dpdx(in.uv), dpdy(in.uv));
    let mip_alpha = alpha_mip_scale(uv);
    let diffuse = textureSample(t_diffuse, s_tex, uv);
    let nmap = textureSample(t_normal, s_tex, uv);
    let glow = textureSample(t_glow, s_tex, uv);
    let env_mask = textureSample(t_env_mask, s_tex, uv).r;
    // Effect palettes: the colour at (texel green, vertex red x emissive
    // red), the alpha at (texel alpha, vertex alpha); see `palette_uv`.
    // Sampled at the top mip between the outer texel centres: the
    // sampler repeats, and the palette's first and last columns differ.
    let vc = select(vec4<f32>(1.0), in.color, has(VERTEX_COLORS));
    let pal_half = vec2<f32>(0.5) / vec2<f32>(textureDimensions(t_glow, 0));
    let pal_color = textureSampleLevel(t_glow, s_tex, clamp(vec2<f32>(diffuse.g, vc.r * mat.emissive.r), pal_half, vec2<f32>(1.0) - pal_half), 0.0);
    let pal_alpha = textureSampleLevel(t_glow, s_tex, clamp(vec2<f32>(diffuse.a, in.color.a), pal_half, vec2<f32>(1.0) - pal_half), 0.0).a;

    // The shading normal; the normal map's alpha (or the slot-7 map of
    // model-space normals) masks specular.
    var n = normalize(in.normal);
    if !front && has(TWO_SIDED) {
        n = -n;
    }
    var spec_mask = 1.0;
    if has(NORMAL_MAP) {
        let t_n = nmap.xyz * 2.0 - 1.0;
        if has(MODEL_SPACE_NORMALS) {
            // Model-space maps store (x, z, y) in (r, g, b); see
            // tests/it/real_data.rs `model_space_normal_maps_store_xzy`.
            n = normalize(mat3x3<f32>(in.r0, in.r1, in.r2) * t_n.xzy);
            // Specular comes from the slot-7 map (red) when present.
            if has(SPEC_MAP) {
                spec_mask = glow.r;
            }
            if !front && has(TWO_SIDED) {
                n = -n;
            }
        } else {
            let tbn = tangent_frame(in, front);
            n = normalize(tbn * t_n);
            spec_mask = nmap.a;
        }
    }
    // Environment reflection: the cube map along the view reflected about
    // the normal, in world space (Z up), scaled by the type's strength
    // and masked by the environment mask, or by the specular mask when
    // there is none. Sampled here, in uniform control flow.
    let reflected = reflect(-normalize(frame.eye.xyz - in.world), n);
    var env = textureSample(t_env, s_tex, reflected).rgb;
    env = env * mat.params.w * select(spec_mask, env_mask, has(ENV_MASK));

    var base = diffuse;
    // Skin: the baked face tint map of a FaceGen head, else the actor's
    // skin tone (QNAM), overlaid on the diffuse map; then the face detail
    // map. Both blends work on gamma values, in either shading space.
    // (`has` reads a uniform, so the samples stay in uniform control flow.)
    if has(FACE_TINT) {
        let face_tint = textureSample(t_tint, s_tex, uv);
        base = vec4<f32>(from_gamma(overlay(to_gamma(base.rgb), to_gamma(face_tint.rgb))), base.a);
    } else if has(SKIN_TINT) && in.skin.a > 0.0 {
        base = vec4<f32>(from_gamma(overlay(to_gamma(base.rgb), to_gamma(in.skin.rgb))), base.a);
    }
    if has(FACE_DETAIL) {
        let detail = textureSample(t_detail, s_tex, uv).rgb;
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
    // Decals keep their mask's alpha: the raise is for foliage cards.
    if (!has(BLENDED) || has(COVER)) && !has(DECAL) {
        base.a = base.a * mip_alpha;
    }
    if !alpha_passes(mat.flags.y, base.a, mat.params.z) {
        discard;
    }
    // Opaque and alpha-tested surfaces cover what is behind them: the
    // texture and vertex alpha only fed the test above.
    var out_alpha = select(1.0, base.a, has(BLENDED));
    // One blended only to fade it covers by the material's opacity alone.
    if has(COVER) {
        out_alpha = mat.params.y;
    }

    // External_Emittance: the placing reference's emittance colour (a
    // light, or a region's weather by time of day) multiplies the NIF's
    // emissive colour; without one the NIF's colour stands. UNVERIFIED:
    // multiply rather than replace (vanilla's windows store white).
    var emissive = mat.emissive.rgb;
    if has(EXTERNAL_EMITTANCE) && in.emittance.a > 0.0 {
        emissive = emissive * in.emittance.rgb;
    }

    if has(MEMBRANE) {
        return membrane(in, diffuse, height, pal_color.rgb);
    }
    if has(UNLIT) {
        var rgb = base.rgb * emissive * mat.emissive.w;
        if has(PALETTE_COLOR) {
            rgb = pal_color.rgb * mat.emissive.w;
        }
        var a = out_alpha;
        if has(PALETTE_ALPHA) {
            a = pal_alpha * mat.params.y;
        }
        if has(FALLOFF) {
            a = a * falloff(dot(normalize(in.normal), normalize(frame.eye.xyz - in.world)));
        }
        return vec4<f32>(apply_fog(rgb, in.world), a);
    }

    let view = normalize(frame.eye.xyz - in.world);
    let gloss = max(mat.params.x, 1.0);
    let spec_on = has(SPECULAR);

    var light = ambient_light(n);
    var spec = vec3<f32>(0.0);

    let l_sun = frame.to_sun.xyz;
    // Shadowed by the surface's own normal: a normal map leans too far. A
    // shape with a model space map need not have one.
    var n_own = n;
    if !has(MODEL_SPACE_NORMALS) {
        n_own = normalize(in.normal);
        if !front && has(TWO_SIDED) {
            n_own = -n_own;
        }
    }
    var ndl_sun = max(dot(n, l_sun), 0.0);
    if ndl_sun > 0.0 {
        ndl_sun *= sun_shadow(in.world, n_own);
    }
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

    var reflection = vec3<f32>(0.0);
    if has(ENV_MAP) {
        reflection = env;
    }

    let color = base.rgb * max(light, vec3<f32>(0.0))
        + spec * mat.specular.rgb * mat.specular.w * spec_mask
        + emit
        + reflection;
    return vec4<f32>(apply_fog(color, in.world), out_alpha);
}

// An EFSH membrane over an actor: the fill texture (scrolled by the
// material's UV offset) tinted by the fill colour, plus a rim where the
// surface turns away from the view; holes cut by the holes texture
// (binding 9, sampled by the caller). Colours carry their alpha for
// additive blends.
fn membrane(in: VsOut, fill_tex: vec4<f32>, holes: f32, palette: vec3<f32>) -> vec4<f32> {
    if has(HOLES) && holes < mat.membrane.y {
        discard;
    }
    let n = normalize(in.normal);
    let v = normalize(frame.eye.xyz - in.world);
    var edge = 1.0 - abs(dot(n, v));
    if has(EDGE_INVERSE) {
        edge = 1.0 - edge;
    }
    let rim = pow(clamp(edge, 0.0, 1.0), max(mat.membrane.x, 0.01)) * mat.edge.a;
    var fill_rgb = fill_tex.rgb * mat.fill.rgb;
    var fill_a = fill_tex.a * mat.fill.a;
    if has(PALETTE_COLOR) {
        fill_rgb = palette * mat.fill.rgb;
    }
    let rgb = fill_rgb * fill_a + mat.edge.rgb * rim;
    let a = clamp(max(fill_a, rim), 0.0, 1.0);
    return vec4<f32>(apply_fog(rgb, in.world), a);
}
