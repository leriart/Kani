// Separable Gaussian blur approximation for offscreen effect layers.
// One pass blurs along a single axis; callers ping-pong horizontally then
// vertically between two layer textures.

struct BlurParams {
    // xy: per-tap UV step along the blur axis; zw: reserved.
    step: vec4<f32>,
};
@group(0) @binding(0) var<uniform> params: BlurParams;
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
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = -8; i <= 8; i = i + 1) {
        let fi = f32(i);
        let w = exp(-fi * fi / 18.0);
        let uv = clamp(in.uv + params.step.xy * fi, vec2<f32>(0.0), vec2<f32>(1.0));
        sum = sum + textureSample(tex, samp, uv) * w;
        total = total + w;
    }
    let result = sum / max(total, 1e-5);
    if (result.a <= 1e-5) {
        discard;
    }
    // Layers store premultiplied alpha; render targets blend straight alpha.
    return vec4<f32>(result.rgb / result.a, result.a);
}
