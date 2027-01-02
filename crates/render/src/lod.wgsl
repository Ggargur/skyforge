// Distant LOD shader (terrain `.btr` and objects `.bto`). The
// `PointLight`/`Frame` declarations, `apply_fog` and `ambient_light` are
// taken from shader.wgsl at build time (see `lod_shader_source`).
//
// Vertices are in world space. Lighting is the lighting shader's ambient
// plus sun, in gamma space by default; LOD draws no point lights. Terrain
// LOD binds a model-space normal map (x, z, y in r, g, b like the lighting
// shader's); objects use their vertex normals and a tangent-space map.
// Terrain LOD is discarded over the cells drawn at full detail (`mask`).

@group(1) @binding(0) var t_diffuse: texture_2d<f32>;
@group(1) @binding(1) var t_normal: texture_2d<f32>;
@group(1) @binding(2) var s_lod: sampler;

struct LodShape {
    // x: flag bits.
    flags: vec4<u32>,
    // x: alpha-test threshold; y: fade (share of pixels drawn); z: 1 when
    // fading out (the inverted dither pattern).
    params: vec4<f32>,
};
@group(1) @binding(3) var<uniform> shape: LodShape;

// Cells drawn at full detail: a 32×32 window from `origin`, one bit per
// cell, row-major from the south-west.
struct LodMask {
    origin: vec4<i32>,
    bits: array<vec4<u32>, 8>,
    // Those of them whose models are still loading.
    waiting: array<vec4<u32>, 8>,
};
@group(2) @binding(0) var<uniform> mask: LodMask;
// Landscape noise (`textures/terrain/noise.dds`), when `mask.origin.z` is 1.
@group(2) @binding(1) var t_noise: texture_2d<f32>;
@group(2) @binding(2) var s_noise: sampler;

const LOD_MODEL_SPACE: u32 = 1u;
const LOD_ALPHA_TEST: u32 = 2u;
const LOD_CLIP: u32 = 4u;
const LOD_NORMAL_MAP: u32 = 8u;
const LOD_TWO_SIDED: u32 = 16u;
const LOD_MASK_SIZE: i32 = 32;
// Game units per repeat of the noise texture (one cell), and how strongly
// it varies the terrain's colour around its mean.
const LOD_NOISE_TILE: f32 = 4096.0;
const LOD_NOISE_STRENGTH: f32 = 0.35;
// How far terrain LOD drops at the loaded cells (the depth of the skirts
// along the edges of the vanilla terrain LOD blocks).
const LOD_DROP: f32 = 1000.0;

struct LodIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
};

struct LodOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec3<f32>,
};

fn lod_has(bit: u32) -> bool {
    return (shape.flags.x & bit) != 0u;
}

fn lod_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

// Whether the cell under world position `p` is drawn at full detail.
fn cell_loaded(p: vec2<f32>) -> bool {
    let c = vec2<i32>(floor(p / 4096.0)) - mask.origin.xy;
    if c.x < 0 || c.y < 0 || c.x >= LOD_MASK_SIZE || c.y >= LOD_MASK_SIZE {
        return false;
    }
    let bit = u32(c.y * LOD_MASK_SIZE + c.x);
    let word = mask.bits[bit / 128u][(bit / 32u) % 4u];
    return ((word >> (bit % 32u)) & 1u) != 0u;
}

// Whether the trees under `p` are drawn by their cell: it is loaded and
// its models are in.
fn trees_hidden(p: vec2<f32>) -> bool {
    if !cell_loaded(p) {
        return false;
    }
    let c = vec2<i32>(floor(p / 4096.0)) - mask.origin.xy;
    let bit = u32(c.y * LOD_MASK_SIZE + c.x);
    let word = mask.waiting[bit / 128u][(bit / 32u) % 4u];
    return ((word >> (bit % 32u)) & 1u) == 0u;
}

// Whether a vertex at `p` touches a loaded cell (on a border, any of the
// cells meeting there counts).
fn touches_loaded(p: vec2<f32>) -> bool {
    return cell_loaded(p + vec2<f32>(-1.0, -1.0)) || cell_loaded(p + vec2<f32>(1.0, -1.0))
        || cell_loaded(p + vec2<f32>(-1.0, 1.0)) || cell_loaded(p + vec2<f32>(1.0, 1.0));
}

// The noise factor at `p`: 1 on average. The texture is divided by its
// own mean (its smallest mip), so any replacement is neutral overall;
// far away the mips blend it to that mean and it fades out.
fn lod_noise(p: vec2<f32>) -> f32 {
    let n = textureSample(t_noise, s_noise, p / LOD_NOISE_TILE).r;
    let mean = max(textureSampleLevel(t_noise, s_noise, vec2<f32>(0.5), 16.0).r, 0.02);
    return mix(1.0, n / mean, LOD_NOISE_STRENGTH);
}

// Whether the screen-door fade leaves out the pixel at `pix`. A block
// fading in keeps the pixels whose dither value is under its fade; one
// fading out the others, so the two never overlap.
fn lod_faded_out(pix: vec2<f32>) -> bool {
    let fade = shape.params.y;
    if fade >= 1.0 {
        return false;
    }
    var d = fract(52.9829189 * fract(dot(floor(pix), vec2<f32>(0.06711056, 0.00583715))));
    if shape.params.z > 0.5 {
        d = 1.0 - d;
    }
    return d >= fade;
}

@vertex
fn vs_lod(v: LodIn) -> LodOut {
    var o: LodOut;
    var p = v.position;
    // Terrain LOD vertices on or in loaded cells drop (like the files'
    // own skirts) so the LOD next to the loaded landscape slopes under its
    // edge instead of leaving a step to see the sky through. What lies
    // over the loaded cells is discarded anyway.
    if lod_has(LOD_CLIP) && touches_loaded(p.xy) {
        p.z = p.z - LOD_DROP;
    }
    o.clip = frame.view_proj * vec4<f32>(p, 1.0);
    o.world = p;
    o.normal = v.normal;
    o.tangent = v.tangent;
    o.uv = v.uv;
    var rgb = v.color.rgb;
    if frame.counts.y == 1u {
        rgb = lod_srgb_to_linear(rgb);
    }
    o.color = rgb;
    return o;
}

@fragment
fn fs_lod(in: LodOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    if (lod_has(LOD_CLIP) && cell_loaded(in.world.xy)) || lod_faded_out(in.clip.xy) {
        discard;
    }
    let base = textureSample(t_diffuse, s_lod, in.uv);
    let nmap = textureSample(t_normal, s_lod, in.uv);
    if lod_has(LOD_ALPHA_TEST) && base.a < shape.params.x {
        discard;
    }
    var n = normalize(in.normal);
    if lod_has(LOD_MODEL_SPACE) {
        n = normalize((nmap.xyz * 2.0 - 1.0).xzy);
    } else if lod_has(LOD_NORMAL_MAP) && dot(in.tangent.xyz, in.tangent.xyz) > 0.0 {
        let t_n = nmap.xyz * 2.0 - 1.0;
        let t = normalize(in.tangent.xyz - n * dot(n, in.tangent.xyz));
        let b = cross(n, t) * in.tangent.w;
        n = normalize(t * t_n.x + b * t_n.y + n * t_n.z);
    }
    if !front && lod_has(LOD_TWO_SIDED) {
        n = -n;
    }
    var light = ambient_light(n);
    var n_own = n;
    if !lod_has(LOD_MODEL_SPACE) {
        n_own = normalize(in.normal);
        if !front && lod_has(LOD_TWO_SIDED) {
            n_own = -n_own;
        }
    }
    light += frame.sun_color.rgb * max(dot(n, frame.to_sun.xyz), 0.0) * sun_shadow(in.world, n_own);
    var albedo = base.rgb * in.color;
    if lod_has(LOD_CLIP) && mask.origin.z == 1 {
        albedo = albedo * lod_noise(in.world.xy);
    }
    return vec4<f32>(apply_fog(albedo * max(light, vec3<f32>(0.0)), in.world), 1.0);
}

// Tree LOD: one camera-facing quad per instance, standing on its base and
// turned about z only. Six vertices per instance, no vertex buffer.
struct TreeIn {
    @location(0) position: vec3<f32>,
    // Width and height (game units).
    @location(1) size: vec2<f32>,
    // Atlas rectangle: u min, v min (top), u max, v max (bottom).
    @location(2) uv: vec4<f32>,
};

struct TreeOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) uv: vec2<f32>,
    // Horizontal direction from the tree to the eye.
    @location(2) facing: vec2<f32>,
};

@vertex
fn vs_tree(@builtin(vertex_index) vi: u32, t: TreeIn) -> TreeOut {
    var o: TreeOut;
    // Trees of cells drawn at full detail are drawn by those cells.
    if trees_hidden(t.position.xy) {
        o.clip = vec4<f32>(0.0, 0.0, -2.0, 1.0);
        return o;
    }
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let c = corners[vi % 6u];
    var to_eye = frame.eye.xy - t.position.xy;
    let len = length(to_eye);
    if len > 0.001 {
        to_eye = to_eye / len;
    } else {
        to_eye = vec2<f32>(0.0, -1.0);
    }
    let right = vec3<f32>(-to_eye.y, to_eye.x, 0.0);
    let p = t.position + right * ((c.x - 0.5) * t.size.x) + vec3<f32>(0.0, 0.0, c.y * t.size.y);
    o.clip = frame.view_proj * vec4<f32>(p, 1.0);
    o.world = p;
    o.uv = vec2<f32>(mix(t.uv.x, t.uv.z, c.x), mix(t.uv.w, t.uv.y, c.y));
    o.facing = to_eye;
    return o;
}

@fragment
fn fs_tree(in: TreeOut) -> @location(0) vec4<f32> {
    let base = textureSample(t_diffuse, s_lod, in.uv);
    // Mips average the leaves' alpha toward the background's: scale alpha
    // up with the mip level so distant trees keep their outline.
    let texel = in.uv * vec2<f32>(textureDimensions(t_diffuse));
    let footprint = max(length(dpdx(texel)), length(dpdy(texel)));
    let mip = max(log2(max(footprint, 1e-6)), 0.0);
    let alpha = base.a * (1.0 + mip * 0.25);
    if alpha < shape.params.x || lod_faded_out(in.clip.xy) {
        discard;
    }
    // A rounded crown: the normal leans from up toward the viewer.
    let n = normalize(vec3<f32>(in.facing * 0.7, 1.0));
    var light = ambient_light(n);
    light += frame.sun_color.rgb * max(dot(n, frame.to_sun.xyz), 0.0) * sun_shadow(in.world, n);
    return vec4<f32>(apply_fog(base.rgb * max(light, vec3<f32>(0.0)), in.world), 1.0);
}
