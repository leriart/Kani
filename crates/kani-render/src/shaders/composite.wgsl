// Final MultiEffect composite: applies brightness/contrast/saturation and
// colorization to the content layer and places the shadow layer behind it.
// Layer textures store premultiplied alpha; this pass converts to straight
// alpha for output (the render target blend stores premultiplied again).

struct CompositeParams {
    // x: brightness, y: contrast, z: saturation, w: colorization amount
    adjust: vec4<f32>,
    colorization: vec4<f32>,
    // x: shadow_present, y: mask_present, z: mask_invert, w: reserved
    flags: vec4<f32>,
};
@group(0) @binding(0) var<uniform> params: CompositeParams;
@group(1) @binding(0) var content_tex: texture_2d<f32>;
@group(1) @binding(1) var content_samp: sampler;
@group(2) @binding(0) var shadow_tex: texture_2d<f32>;
@group(2) @binding(1) var shadow_samp: sampler;
@group(3) @binding(0) var mask_tex: texture_2d<f32>;
@group(3) @binding(1) var mask_samp: sampler;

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

fn unpremultiply(c: vec4<f32>) -> vec4<f32> {
    if (c.a <= 1e-5) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(c.rgb / c.a, c.a);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let content = unpremultiply(textureSample(content_tex, content_samp, in.uv));
    var rgb = content.rgb;
    rgb = rgb + vec3<f32>(params.adjust.x);
    rgb = (rgb - vec3<f32>(0.5)) * (1.0 + params.adjust.y) + vec3<f32>(0.5);
    let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    rgb = mix(vec3<f32>(luma), rgb, params.adjust.z);
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let colorize = clamp(params.adjust.w, 0.0, 1.0);
    rgb = mix(rgb, params.colorization.rgb, colorize);
    var result = vec4<f32>(rgb, content.a);
    if (params.flags.x > 0.5) {
        let shadow = unpremultiply(textureSample(shadow_tex, shadow_samp, in.uv));
        let out_a = shadow.a + result.a * (1.0 - shadow.a);
        if (out_a > 1e-5) {
            let out_rgb = (shadow.rgb * shadow.a + result.rgb * result.a * (1.0 - shadow.a)) / out_a;
            result = vec4<f32>(out_rgb, out_a);
        } else {
            result = vec4<f32>(0.0);
        }
    }
    if (params.flags.y > 0.5) {
        let mask_sample = textureSample(mask_tex, mask_samp, in.uv);
        var factor = clamp(mask_sample.a, 0.0, 1.0);
        if (params.flags.z > 0.5) {
            factor = 1.0 - factor;
        }
        result = vec4<f32>(result.rgb * factor, result.a * factor);
    }
    if (result.a <= 1e-4) {
        discard;
    }
    return result;
}
