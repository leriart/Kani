// SPDX-License-Identifier: AGPL-3.0-only
//! WGSL validation via `naga` and the user-shader interface.
//!
//! Built-in shaders (rectangles and textured quads) live in `src/shaders/`.
//! User [`crate::scene::NodeKind::Shader`] nodes must provide a complete WGSL
//! module containing `vs_main` and `fs_main` entry points and using the
//! uniform binding documented in [`USER_SHADER_TEMPLATE`]:
//!
//! ```wgsl
//! struct Uniforms {
//!     transform: vec4<f32>,          // m00, m01, m10, m11 (local -> world)
//!     translation_size: vec4<f32>,   // tx, ty, width, height (local pixels)
//!     viewport_opacity: vec4<f32>,   // viewport width, height, opacity, 0
//!     clip: vec4<f32>,               // world clip rect x, y, w, h
//!     params: array<vec4<f32>, 8>,   // node.uniforms, padded with zeros
//! };
//! @group(0) @binding(0) var<uniform> u: Uniforms;
//! ```
//!
//! The renderer draws a quad with `vertex_index` (triangle strip of four
//! vertices) and no vertex buffers, so `vs_main(@builtin(vertex_index)
//! vertex_index: u32) -> @builtin(position) vec4<f32>` must generate
//! positions from `u.transform`/`u.translation_size` and the viewport. The
//! template below is a good starting point: it paints using `u.params` and
//! applies the node's clip rectangle.

use std::fmt;

/// Maximum number of `vec4<f32>` uniform parameters passed to a user shader
/// (`32` floats). Extra floats are ignored.
pub const MAX_USER_UNIFORM_VECTORS: usize = 8;
/// Maximum number of scalar floats passed to a user shader.
pub const MAX_USER_UNIFORMS: usize = MAX_USER_UNIFORM_VECTORS * 4;

/// A known-good minimal user shader showing the required interface.
pub const USER_SHADER_TEMPLATE: &str = r#"
struct Uniforms {
    transform: vec4<f32>,
    translation_size: vec4<f32>,
    viewport_opacity: vec4<f32>,
    clip: vec4<f32>,
    params: array<vec4<f32>, 8>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) world_pos: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> VsOut {
    let corner = vec2<f32>(
        select(0.0, 1.0, vertex_index == 1u || vertex_index == 3u),
        select(0.0, 1.0, vertex_index >= 2u),
    );
    let local = corner * u.translation_size.zw;
    let m = u.transform;
    let world = vec2<f32>(
        m.x * local.x + m.y * local.y + u.translation_size.x,
        m.z * local.x + m.w * local.y + u.translation_size.y,
    );
    let viewport = u.viewport_opacity.xy;
    var out: VsOut;
    out.position = vec4<f32>(
        world.x / viewport.x * 2.0 - 1.0,
        1.0 - world.y / viewport.y * 2.0,
        0.0,
        1.0,
    );
    out.uv = corner;
    out.world_pos = world;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let c = u.clip;
    if (in.world_pos.x < c.x || in.world_pos.y < c.y ||
        in.world_pos.x > c.x + c.z || in.world_pos.y > c.y + c.w) {
        discard;
    }
    let base = u.params[0];
    let pulse = 0.5 + 0.5 * sin(in.uv.x * 6.2831853);
    return vec4<f32>(base.rgb * pulse, base.a * u.viewport_opacity.z);
}
"#;

/// Result of validating a WGSL module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedShader {
    /// Names of vertex entry points.
    pub vertex_entry_points: Vec<String>,
    /// Names of fragment entry points.
    pub fragment_entry_points: Vec<String>,
    /// Number of global bindings referenced by the module.
    pub bindings: usize,
}

impl ValidatedShader {
    pub fn has_vertex(&self, name: &str) -> bool {
        self.vertex_entry_points.iter().any(|n| n == name)
    }

    pub fn has_fragment(&self, name: &str) -> bool {
        self.fragment_entry_points.iter().any(|n| n == name)
    }
}

/// WGSL validation failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShaderError {
    pub message: String,
}

impl ShaderError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ShaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "shader validation error: {}", self.message)
    }
}

impl std::error::Error for ShaderError {}

/// Parses and validates WGSL with `naga`.
pub fn validate_wgsl(source: &str) -> Result<ValidatedShader, ShaderError> {
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|e| ShaderError::new(format!("parse: {}", format_naga_error(&e))))?;
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    );
    validator
        .validate(&module)
        .map_err(|e| ShaderError::new(format!("validate: {}", format_naga_error(&e))))?;
    let mut vertex_entry_points = Vec::new();
    let mut fragment_entry_points = Vec::new();
    for entry in &module.entry_points {
        match entry.stage {
            naga::ShaderStage::Vertex => vertex_entry_points.push(entry.name.clone()),
            naga::ShaderStage::Fragment => fragment_entry_points.push(entry.name.clone()),
            _ => {}
        }
    }
    let bindings = module.global_variables.iter().count();
    Ok(ValidatedShader {
        vertex_entry_points,
        fragment_entry_points,
        bindings,
    })
}

/// Validates a user shader node: must be valid WGSL and expose `vs_main` and
/// `fs_main`.
pub fn validate_user_shader(source: &str) -> Result<ValidatedShader, ShaderError> {
    let info = validate_wgsl(source)?;
    if !info.has_vertex("vs_main") {
        return Err(ShaderError::new("missing vertex entry point `vs_main`"));
    }
    if !info.has_fragment("fs_main") {
        return Err(ShaderError::new("missing fragment entry point `fs_main`"));
    }
    Ok(info)
}

fn format_naga_error<E: fmt::Display>(err: &E) -> String {
    // naga errors wrap a `WithSpan`/parse error implementing Display; the
    // display text includes the line/column and message.
    err.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_shaders_validate() {
        let rect = include_str!("shaders/rect.wgsl");
        let quad = include_str!("shaders/quad.wgsl");
        let shape = include_str!("shaders/shape.wgsl");
        let blur = include_str!("shaders/blur.wgsl");
        let shadow = include_str!("shaders/shadow.wgsl");
        let composite = include_str!("shaders/composite.wgsl");
        for (name, src) in [
            ("rect", rect),
            ("quad", quad),
            ("shape", shape),
            ("blur", blur),
            ("shadow", shadow),
            ("composite", composite),
        ] {
            let info = validate_wgsl(src).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(info.has_vertex("vs_main"), "{name}: missing vs_main");
            assert!(info.has_fragment("fs_main"), "{name}: missing fs_main");
        }
    }

    #[test]
    fn user_shader_template_validates() {
        let info = validate_user_shader(USER_SHADER_TEMPLATE).unwrap();
        assert!(info.has_vertex("vs_main"));
        assert!(info.has_fragment("fs_main"));
        assert!(info.bindings >= 1);
    }

    #[test]
    fn invalid_wgsl_is_rejected_with_message() {
        let err = validate_wgsl("fn broken( -> {").unwrap_err();
        assert!(!err.message.is_empty());
        let err = validate_user_shader("fn helper() -> f32 { return 1.0; }").unwrap_err();
        assert!(err.message.contains("vs_main"));
    }

    #[test]
    fn user_shader_requires_both_entry_points() {
        let only_vs = r#"
            @vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
        "#;
        let err = validate_user_shader(only_vs).unwrap_err();
        assert!(err.message.contains("fs_main"), "{}", err.message);
    }
}
