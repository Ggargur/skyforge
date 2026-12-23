// Colour grade of the finished frame (`grade.rs` is the CPU twin): the
// frame, drawn into a texture, is copied to the target with the image
// space's saturation, tint, contrast, brightness and fade.

struct Grade {
    // Saturation, brightness, contrast, tint amount.
    grade: vec4<f32>,
    // rgb tint colour.
    tint: vec4<f32>,
    // rgb fade colour, a its share.
    fade: vec4<f32>,
};

@group(0) @binding(0) var<uniform> grade: Grade;
@group(0) @binding(1) var t_frame: texture_2d<f32>;

struct GradeOut {
    @builtin(position) clip: vec4<f32>,
    // The frame's mean colour, which contrast scales around.
    @location(0) @interpolate(flat) mean: vec3<f32>,
};

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
// Texels of the mean, across and down.
const MEAN_GRID: vec2<u32> = vec2<u32>(32u, 18u);

fn frame_mean() -> vec3<f32> {
    let size = textureDimensions(t_frame);
    var sum = vec3<f32>(0.0);
    for (var y = 0u; y < MEAN_GRID.y; y++) {
        for (var x = 0u; x < MEAN_GRID.x; x++) {
            let at = (vec2<u32>(x, y) * 2u + 1u) * size / (MEAN_GRID * 2u);
            sum += textureLoad(t_frame, vec2<i32>(at), 0).rgb;
        }
    }
    return sum / f32(MEAN_GRID.x * MEAN_GRID.y);
}

// Saturation, then the tint: a share of the pixel becomes its luminance in
// the tint's colour.
fn coloured(src: vec3<f32>) -> vec3<f32> {
    let grey = dot(src, LUMA);
    let c = mix(vec3<f32>(grey), src, grade.grade.x);
    return mix(c, grey * grade.tint.rgb, grade.grade.w);
}

@vertex
fn vs_grade(@builtin(vertex_index) i: u32) -> GradeOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: GradeOut;
    o.clip = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    o.mean = frame_mean();
    return o;
}

@fragment
fn fs_grade(in: GradeOut) -> @location(0) vec4<f32> {
    let src = textureLoad(t_frame, vec2<i32>(in.clip.xy), 0);
    let pivot = vec3<f32>(dot(coloured(in.mean), LUMA));
    var c = (coloured(src.rgb) - pivot) * grade.grade.z + pivot;
    c = c * grade.grade.y;
    c = mix(max(c, vec3<f32>(0.0)), grade.fade.rgb, grade.fade.a);
    return vec4<f32>(c, src.a);
}
