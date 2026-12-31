// Textured quad shader for glyph atlas and image quads. Color is multiplied
// with the sampled texture (glyph atlas is white RGB + coverage alpha).

struct Frame {
    viewport: vec4<f32>,
};
@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world_pos: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) clip: vec4<f32>,
    @location(4) flags: vec4<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    @location(0) matrix: vec4<f32>,
    @location(1) translation: vec2<f32>,
    @location(2) size: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) clip: vec4<f32>,
    @location(5) uv_rect: vec4<f32>,
    @location(6) flags: vec4<f32>,
) -> VsOut {
    let corner = vec2<f32>(
        select(0.0, 1.0, vertex_index == 1u || vertex_index == 3u),
        select(0.0, 1.0, vertex_index >= 2u),
    );
    let local = corner * size;
    let world = vec2<f32>(
        matrix.x * local.x + matrix.y * local.y + translation.x,
        matrix.z * local.x + matrix.w * local.y + translation.y,
    );
    let vp = frame.viewport.xy;
    var out: VsOut;
    out.position = vec4<f32>(
        world.x / vp.x * 2.0 - 1.0,
        1.0 - world.y / vp.y * 2.0,
        0.0,
        1.0,
    );
    let t = corner * flags.yz;
    out.uv = uv_rect.xy + t * (uv_rect.zw - uv_rect.xy);
    out.world_pos = world;
    out.color = color;
    out.clip = clip;
    out.flags = flags;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if (in.world_pos.x < in.clip.x || in.world_pos.y < in.clip.y ||
        in.world_pos.x > in.clip.x + in.clip.z || in.world_pos.y > in.clip.y + in.clip.w) {
        discard;
    }
    var uv = in.uv;
    if (in.flags.x > 0.5) {
        uv = fract(uv);
    }
    var s = textureSample(tex, samp, uv);
    if (in.flags.w > 0.5) {
        // Offscreen effect layers store premultiplied alpha.
        s = vec4<f32>(s.rgb / max(s.a, 1e-5), s.a);
    }
    let out = vec4<f32>(s.rgb * in.color.rgb, s.a * in.color.a);
    if (out.a <= 0.001) {
        discard;
    }
    return out;
}
