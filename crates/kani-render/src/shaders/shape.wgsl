// Flat-colored triangles for QtQuick.Shapes paths. Vertices are already in
// world space and carry their clip rectangle and final (opacity-scaled) color.

struct Frame {
    viewport: vec4<f32>,
};
@group(0) @binding(0) var<uniform> frame: Frame;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) world_pos: vec2<f32>,
    @location(2) clip: vec4<f32>,
};

@vertex
fn vs_main(
    @location(0) position: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) clip: vec4<f32>,
) -> VsOut {
    let vp = frame.viewport.xy;
    var out: VsOut;
    out.position = vec4<f32>(
        position.x / vp.x * 2.0 - 1.0,
        1.0 - position.y / vp.y * 2.0,
        0.0,
        1.0,
    );
    out.color = color;
    out.world_pos = position;
    out.clip = clip;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if (in.world_pos.x < in.clip.x || in.world_pos.y < in.clip.y ||
        in.world_pos.x > in.clip.x + in.clip.z || in.world_pos.y > in.clip.y + in.clip.w) {
        discard;
    }
    if (in.color.a <= 0.001) {
        discard;
    }
    return in.color;
}
