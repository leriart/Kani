// Rounded-rectangle shader: solid color, linear/radial gradient, border.
// One instance per rect; a 4-vertex triangle strip is generated from
// vertex_index.

struct Frame {
    viewport: vec4<f32>,
};
@group(0) @binding(0) var<uniform> frame: Frame;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) world_pos: vec2<f32>,
    @location(2) size: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) clip: vec4<f32>,
    @location(5) aux: vec4<f32>,
    @location(6) grad0: vec4<f32>,
    @location(7) grad1: vec4<f32>,
    @location(8) stop0: vec4<f32>,
    @location(9) stop1: vec4<f32>,
    @location(10) stop2: vec4<f32>,
    @location(11) stop3: vec4<f32>,
    @location(12) stop_pos: vec4<f32>,
    @location(13) border_color: vec4<f32>,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vertex_index: u32,
    @location(0) matrix: vec4<f32>,
    @location(1) translation: vec2<f32>,
    @location(2) size: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) clip: vec4<f32>,
    @location(5) aux: vec4<f32>,
    @location(6) grad0: vec4<f32>,
    @location(7) grad1: vec4<f32>,
    @location(8) stop0: vec4<f32>,
    @location(9) stop1: vec4<f32>,
    @location(10) stop2: vec4<f32>,
    @location(11) stop3: vec4<f32>,
    @location(12) stop_pos: vec4<f32>,
    @location(13) border_color: vec4<f32>,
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
    out.local = local;
    out.world_pos = world;
    out.size = size;
    out.color = color;
    out.clip = clip;
    out.aux = aux;
    out.grad0 = grad0;
    out.grad1 = grad1;
    out.stop0 = stop0;
    out.stop1 = stop1;
    out.stop2 = stop2;
    out.stop3 = stop3;
    out.stop_pos = stop_pos;
    out.border_color = border_color;
    return out;
}

fn sample_gradient(t: f32, c0: vec4<f32>, c1: vec4<f32>, c2: vec4<f32>, c3: vec4<f32>, p: vec4<f32>) -> vec4<f32> {
    let x = clamp(t, 0.0, 1.0);
    if (x <= p.x) { return c0; }
    if (x <= p.y) {
        let k = (x - p.x) / max(p.y - p.x, 1e-5);
        return mix(c0, c1, k);
    }
    if (x <= p.z) {
        let k = (x - p.y) / max(p.z - p.y, 1e-5);
        return mix(c1, c2, k);
    }
    if (x <= p.w) {
        let k = (x - p.z) / max(p.w - p.z, 1e-5);
        return mix(c2, c3, k);
    }
    return c3;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if (in.world_pos.x < in.clip.x || in.world_pos.y < in.clip.y ||
        in.world_pos.x > in.clip.x + in.clip.z || in.world_pos.y > in.clip.y + in.clip.w) {
        discard;
    }
    let size = max(in.size, vec2<f32>(0.001, 0.001));
    let radius = clamp(in.aux.x, 0.0, min(size.x, size.y) * 0.5);
    let border_width = clamp(in.aux.y, 0.0, min(size.x, size.y) * 0.5);
    let kind = in.aux.z;

    let p = in.local;
    let half_size = size * 0.5;
    let q = abs(p - half_size) - (half_size - vec2<f32>(radius, radius));
    let dist = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - radius;

    let shape_alpha = clamp(0.5 - dist, 0.0, 1.0);
    var inner_alpha = shape_alpha;
    if (border_width > 0.0) {
        inner_alpha = clamp(0.5 - (dist + border_width), 0.0, 1.0);
    }
    let border_alpha = max(shape_alpha - inner_alpha, 0.0);

    var paint = in.color;
    if (kind > 0.5 && kind < 1.5) {
        let start = in.grad0.xy;
        let end = in.grad0.zw;
        let d = end - start;
        let t = dot(p - start, d) / max(dot(d, d), 1e-5);
        paint = sample_gradient(t, in.stop0, in.stop1, in.stop2, in.stop3, in.stop_pos);
    } else if (kind > 1.5) {
        let center = in.grad1.xy;
        let r = max(in.grad1.z, 1e-5);
        let t = length(p - center) / r;
        paint = sample_gradient(t, in.stop0, in.stop1, in.stop2, in.stop3, in.stop_pos);
    }

    let fill_a = paint.a * inner_alpha;
    let border_a = in.border_color.a * border_alpha;
    let out_a = border_a + fill_a * (1.0 - border_a);
    if (out_a <= 0.001) {
        discard;
    }
    let rgb = (in.border_color.rgb * border_a + paint.rgb * fill_a * (1.0 - border_a)) / out_a;
    return vec4<f32>(rgb, out_a);
}
