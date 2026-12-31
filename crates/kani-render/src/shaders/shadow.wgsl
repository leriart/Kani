// Renders the alpha silhouette of a content layer tinted with the shadow
// color, shifted by the shadow offset, into a fresh transparent layer.

struct ShadowParams {
    // xy: UV offset; z: opacity multiplier; w: reserved.
    offset_opacity: vec4<f32>,
    color: vec4<f32>,
};
@group(0) @binding(0) var<uniform> params: ShadowParams;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VsOut {
    let corner = vec2<f32>(
        select(0.0, 1.0, vertex_index == 1u || vertex_index == 3u),
        select(0.0, 1.0, vertex_index >= 2u),
    );
    var out: VsOut;
    out.position = vec4<f32>(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
    out.uv = corner;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let sample_uv = in.uv - params.offset_opacity.xy;
    if (sample_uv.x < 0.0 || sample_uv.y < 0.0 || sample_uv.x > 1.0 || sample_uv.y > 1.0) {
        return vec4<f32>(0.0);
    }
    let alpha = textureSample(tex, samp, sample_uv).a;
    let out_a = params.color.a * alpha * params.offset_opacity.z;
    if (out_a <= 0.001) {
        discard;
    }
    return vec4<f32>(params.color.rgb, out_a);
}
