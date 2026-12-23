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
};

@vertex
fn vs_grade(@builtin(vertex_index) i: u32) -> GradeOut {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: GradeOut;
    o.clip = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

@fragment
fn fs_grade(in: GradeOut) -> @location(0) vec4<f32> {
    let src = textureLoad(t_frame, vec2<i32>(in.clip.xy), 0);
    var c = src.rgb;
    let grey = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    c = mix(vec3<f32>(grey), c, grade.grade.x);
    // The tint: a share of the pixel becomes its luminance in the tint's
    // colour.
    c = mix(c, grey * grade.tint.rgb, grade.grade.w);
    c = ((c - vec3<f32>(0.5)) * grade.grade.z + vec3<f32>(0.5)) * grade.grade.y;
    c = mix(max(c, vec3<f32>(0.0)), grade.fade.rgb, grade.fade.a);
    return vec4<f32>(c, src.a);
}
