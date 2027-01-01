// Final effect composite: color adjustments, levels/gamma/threshold, blend,
// displacement, magnifier, perspective, inner shadow and advanced blurs.
// Layer textures store premultiplied alpha; this pass converts to straight
// alpha for output (the render target blend stores premultiplied again).

struct CompositeParams {
    adjust: vec4<f32>,
    colorization: vec4<f32>,
    // x: shadow_present, y: mask_present, z: mask_invert, w: op_kind
    flags: vec4<f32>,
    // minimumInput, maximumInput, minimumOutput, maximumOutput
    levels: vec4<f32>,
    // gamma, threshold, smoothness, displacement
    misc: vec4<f32>,
    // blend mode, zoom, radius_uv, angle
    misc2: vec4<f32>,
    // center/offset x, y, perspective h8, grid
    misc3: vec4<f32>,
    persp0: vec4<f32>,
    persp1: vec4<f32>,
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

fn luma(rgb: vec3<f32>) -> f32 {
    return dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn blend_mode(src: vec3<f32>, dst: vec3<f32>, mode: i32) -> vec3<f32> {
    if (mode == 0) { return src; }
    if (mode == 1) { return min(src + dst, vec3<f32>(1.0)); }
    if (mode == 2) { return src * dst; }
    if (mode == 3) { return src + dst - src * dst; }
    if (mode == 4) {
        return select(2.0 * src * dst, 1.0 - 2.0 * (1.0 - src) * (1.0 - dst), dst < vec3<f32>(0.5));
    }
    if (mode == 5) { return min(src, dst); }
    if (mode == 6) { return max(src, dst); }
    if (mode == 7) {
        return select(min(vec3<f32>(1.0), dst / max(1.0 - src, vec3<f32>(1e-5))), vec3<f32>(1.0), src >= vec3<f32>(1.0));
    }
    if (mode == 8) {
        return select(1.0 - min(vec3<f32>(1.0), (1.0 - dst) / max(src, vec3<f32>(1e-5))), vec3<f32>(0.0), src <= vec3<f32>(0.0));
    }
    if (mode == 9) {
        return select(2.0 * src * dst, 1.0 - 2.0 * (1.0 - src) * (1.0 - dst), src > vec3<f32>(0.5));
    }
    if (mode == 10) {
        let d = select((16.0 * dst - 12.0) * dst + 4.0, sqrt(dst), dst <= vec3<f32>(0.25));
        return select(dst - (1.0 - 2.0 * src) * dst * (1.0 - dst), dst + (2.0 * src - 1.0) * (d - dst), src > vec3<f32>(0.5));
    }
    if (mode == 11) { return abs(src - dst); }
    if (mode == 12) { return src + dst - 2.0 * src * dst; }
    if (mode == 13) { return min(src / max(dst, vec3<f32>(1e-5)), vec3<f32>(1.0)); }
    if (mode == 14) { return max(src - dst, vec3<f32>(0.0)); }
    return src;
}

fn rotate_uv(uv: vec2<f32>, center: vec2<f32>, angle: f32) -> vec2<f32> {
    let p = uv - center;
    let s = sin(angle);
    let c = cos(angle);
    return center + vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    var uv = in.uv;
    let op = i32(params.flags.w + 0.5);
    var result = unpremultiply(textureSample(content_tex, content_samp, uv));

    if (op == 1) {
        let fg = unpremultiply(textureSample(shadow_tex, shadow_samp, uv));
        let blended = blend_mode(fg.rgb, result.rgb, i32(params.misc2.x + 0.5));
        let out_a = result.a + fg.a * (1.0 - result.a);
        result = vec4<f32>(clamp(blended, vec3<f32>(0.0), vec3<f32>(1.0)), out_a);
    } else if (op == 2) {
        let disp = textureSample(shadow_tex, shadow_samp, uv);
        let offset = (disp.rg - vec2<f32>(0.5)) * params.misc.w;
        result = unpremultiply(textureSample(content_tex, content_samp, clamp(uv + offset, vec2<f32>(0.0), vec2<f32>(1.0))));
    } else if (op == 3) {
        let center = vec2<f32>(0.5, 0.5);
        let radius = params.misc2.z;
        let d = length(uv - center);
        if (radius > 0.0 && d > radius) {
            result = vec4<f32>(0.0);
        } else {
            let zoom = max(params.misc2.y, 0.01);
            let src_uv = center + (uv - center) / zoom + params.misc3.xy;
            if (src_uv.x < 0.0 || src_uv.y < 0.0 || src_uv.x > 1.0 || src_uv.y > 1.0) {
                result = vec4<f32>(0.0);
            } else {
                result = unpremultiply(textureSample(content_tex, content_samp, src_uv));
            }
        }
    } else if (op == 4) {
        let h = vec3<f32>(
            params.persp0.x * uv.x + params.persp0.y * uv.y + params.persp0.z,
            params.persp0.w * uv.x + params.persp1.x * uv.y + params.persp1.y,
            params.persp1.z * uv.x + params.persp1.w * uv.y + params.misc3.z,
        );
        let w = max(abs(h.z), 1e-5) * select(-1.0, 1.0, h.z >= 0.0);
        let src_uv = h.xy / w;
        if (src_uv.x < 0.0 || src_uv.y < 0.0 || src_uv.x > 1.0 || src_uv.y > 1.0) {
            result = vec4<f32>(0.0);
        } else {
            result = unpremultiply(textureSample(content_tex, content_samp, src_uv));
        }
        if (params.misc3.w > 0.5) {
            let grid_x = abs(fract(src_uv.x * 8.0) - 0.5);
            let grid_y = abs(fract(src_uv.y * 8.0) - 0.5);
            if (grid_x > 0.47 || grid_y > 0.47) {
                result = vec4<f32>(0.1, 0.8, 1.0, 1.0);
            }
        }
    } else if (op == 5) {
        let shadow = textureSample(shadow_tex, shadow_samp, uv);
        let edge = clamp(result.a - shadow.a, 0.0, 1.0);
        let shadow_color = unpremultiply(shadow);
        result = vec4<f32>(mix(result.rgb, shadow_color.rgb, clamp(edge * 2.0, 0.0, 1.0)), result.a);
    } else if (op == 7) {
        let center = vec2<f32>(0.5, 0.5) + params.misc3.xy;
        let len = params.misc2.y;
        var sum = vec4<f32>(0.0);
        var total = 0.0;
        for (var i = 0; i < 8; i = i + 1) {
            let t = f32(i) / 7.0;
            let sample_uv = mix(uv, center, -t * len);
            let w = 1.0 - t * 0.5;
            sum = sum + unpremultiply(textureSample(content_tex, content_samp, clamp(sample_uv, vec2<f32>(0.0), vec2<f32>(1.0)))) * w;
            total = total + w;
            let sample_uv2 = mix(uv, center, t * len);
            sum = sum + unpremultiply(textureSample(content_tex, content_samp, clamp(sample_uv2, vec2<f32>(0.0), vec2<f32>(1.0)))) * w;
            total = total + w;
        }
        result = sum / max(total, 1e-5);
    } else if (op == 8) {
        let center = vec2<f32>(0.5, 0.5) + params.misc3.xy;
        let angle = params.misc2.w;
        var sum = vec4<f32>(0.0);
        var total = 0.0;
        for (var i = 0; i < 9; i = i + 1) {
            let t = (f32(i) / 8.0 - 0.5) * angle;
            let sample_uv = rotate_uv(uv, center, t);
            sum = sum + unpremultiply(textureSample(content_tex, content_samp, clamp(sample_uv, vec2<f32>(0.0), vec2<f32>(1.0))));
            total = total + 1.0;
        }
        result = sum / max(total, 1e-5);
    } else if (op == 9) {
        let mask = textureSample(mask_tex, mask_samp, uv);
        let intensity = clamp(luma(mask.rgb / max(mask.a, 1e-5)) * mask.a, 0.0, 1.0);
        let radius = params.misc2.z * intensity;
        var sum = vec4<f32>(0.0);
        for (var i = 0; i < 9; i = i + 1) {
            let a = f32(i) * 0.7853982;
            let off = vec2<f32>(cos(a), sin(a)) * radius;
            sum = sum + unpremultiply(textureSample(content_tex, content_samp, clamp(uv + off, vec2<f32>(0.0), vec2<f32>(1.0))));
        }
        result = sum / 9.0;
    }

    var rgb = result.rgb;
    // Levels.
    let min_in = params.levels.x;
    let max_in = params.levels.y;
    let min_out = params.levels.z;
    let max_out = params.levels.w;
    let inv_range = 1.0 / max(max_in - min_in, 1e-5);
    rgb = vec3<f32>(min_out) + clamp((rgb - vec3<f32>(min_in)) * inv_range, vec3<f32>(0.0), vec3<f32>(1.0)) * (max_out - min_out);
    // Gamma.
    let gamma = max(params.misc.x, 1e-4);
    if (abs(gamma - 1.0) > 1e-4) {
        rgb = pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / gamma));
    }
    if (op == 6) {
        let threshold = params.misc.y;
        let smoothness = max(params.misc.z, 0.0);
        let src_l = luma(rgb);
        let mask_l = luma(unpremultiply(textureSample(shadow_tex, shadow_samp, uv)).rgb);
        let value = select(src_l, mask_l, params.misc2.w > 0.5);
        let factor = smoothstep(threshold - smoothness * 0.5, threshold + smoothness * 0.5 + 1e-5, value);
        result.a = result.a * factor;
    }
    rgb = rgb + vec3<f32>(params.adjust.x);
    rgb = (rgb - vec3<f32>(0.5)) * (1.0 + params.adjust.y) + vec3<f32>(0.5);
    let l = luma(rgb);
    rgb = mix(vec3<f32>(l), rgb, params.adjust.z);
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let colorize = clamp(params.adjust.w, 0.0, 1.0);
    rgb = mix(rgb, params.colorization.rgb, colorize);
    result = vec4<f32>(rgb, result.a);
    if (params.flags.x > 0.5 && (op == 0 || op == 6)) {
        let shadow = unpremultiply(textureSample(shadow_tex, shadow_samp, uv));
        // Shadow is composited *behind* the content.
        let out_a = result.a + shadow.a * (1.0 - result.a);
        if (out_a > 1e-5) {
            let out_rgb = (result.rgb * result.a + shadow.rgb * shadow.a * (1.0 - result.a)) / out_a;
            result = vec4<f32>(out_rgb, out_a);
        } else {
            result = vec4<f32>(0.0);
        }
    }
    if (params.flags.y > 0.5) {
        let mask_sample = textureSample(mask_tex, mask_samp, uv);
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
