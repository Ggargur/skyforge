// Sky pass (BSSkyShaderProperty): atmosphere gradient, cloud layers, stars,
// sun disc and glare. The `Frame` declaration is prepended from the lighting
// shader (see `sky_shader_source`). Geometry is centred on the eye, so the sky
// never parallaxes; it is drawn first without depth writes.

struct Sky {
    // tint (clouds, stars, sun) or upper sky colour
    c0: vec4<f32>,
    // lower sky colour
    c1: vec4<f32>,
    // horizon colour
    c2: vec4<f32>,
    // uv offset xy, scale zw
    uv: vec4<f32>,
    // billboard: unit direction to the sun xyz, half-size w
    dir: vec4<f32>,
    // kind, alpha, position scale
    params: vec4<f32>,
    model: mat4x4<f32>,
};

@group(1) @binding(0) var<uniform> sky: Sky;
@group(1) @binding(1) var t_tex: texture_2d<f32>;
@group(1) @binding(2) var s_tex: sampler;

const KIND_ATMOSPHERE: u32 = 0u;
const KIND_CLOUDS: u32 = 1u;
const KIND_STARS: u32 = 2u;
const KIND_DISC: u32 = 4u;
const SUN_DISTANCE: f32 = 400.0;

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_dome(
    @location(0) position: vec3<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
) -> VOut {
    var o: VOut;
    let p = (sky.model * vec4<f32>(position, 1.0)).xyz * sky.params.z;
    o.clip = frame.view_proj * vec4<f32>(frame.eye.xyz + p, 1.0);
    o.uv = uv * sky.uv.zw + sky.uv.xy;
    o.color = color;
    return o;
}

// Two triangles; twin of `billboard_axes` in sky.rs.
@vertex
fn vs_billboard(@builtin(vertex_index) i: u32) -> VOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let c = corners[i];
    let d = normalize(sky.dir.xyz);
    var helper = vec3<f32>(0.0, 0.0, 1.0);
    if abs(d.z) > 0.999 {
        helper = vec3<f32>(1.0, 0.0, 0.0);
    }
    let right = normalize(cross(helper, d));
    let up = cross(d, right);
    let size = sky.dir.w * SUN_DISTANCE;
    let p = d * SUN_DISTANCE + (right * c.x + up * c.y) * size;
    var o: VOut;
    o.clip = frame.view_proj * vec4<f32>(frame.eye.xyz + p, 1.0);
    o.uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    o.color = vec4<f32>(1.0);
    return o;
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4<f32> {
    let t = textureSample(t_tex, s_tex, in.uv);
    let kind = u32(sky.params.x);
    let alpha = sky.params.y;
    if kind == KIND_ATMOSPHERE {
        let rgb = in.color.r * sky.c2.rgb + in.color.g * sky.c1.rgb + in.color.b * sky.c0.rgb;
        return vec4<f32>(rgb, in.color.a * alpha);
    }
    if kind == KIND_CLOUDS {
        return vec4<f32>(t.rgb * sky.c0.rgb, t.a * in.color.a * alpha);
    }
    if kind == KIND_DISC {
        // The sun disc covers the sky behind it (premultiplied over): the
        // coverage is the texture's alpha, the colour the NAM0 `Sun`
        // colour times the texture.
        return vec4<f32>(t.rgb * sky.c0.rgb * t.a * alpha, t.a * alpha);
    }
    // Stars and the sun glare: additive, alpha scales the strength.
    return vec4<f32>(t.rgb * sky.c0.rgb, t.a * alpha);
}
