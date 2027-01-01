struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) tex_coords: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VertexOutput {
    var out: VertexOutput;
    let u = f32((vi << 1u) & 2u);
    let v = f32(vi & 2u);
    out.position = vec4<f32>(u * 2.0 - 1.0, v * 2.0 - 1.0, 0.0, 1.0);
    // Flip V so top of image (v=0) maps to top of screen (ndc.y=+1)
    out.tex_coords = vec2<f32>(u, 1.0 - v);
    return out;
}

@group(0) @binding(0)
var t_wallpaper: texture_2d<f32>;
@group(0) @binding(1)
var s_wallpaper: sampler;

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(t_wallpaper, s_wallpaper, in.tex_coords);
    return vec4<f32>(color.rgb, 1.0);
}
