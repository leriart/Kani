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


/// Supported GLSL uniform types in the fallback fragment translator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlslUniformKind {
    Float,
    Vec2,
    Vec3,
    Vec4,
    Int,
    Bool,
    Sampler2D,
}

impl GlslUniformKind {
    /// Number of scalar floats consumed in the shader uniform parameter slot
    /// (always one padded `vec4` per non-sampler uniform).
    pub fn slot_width(self) -> usize {
        match self {
            Self::Float | Self::Int | Self::Bool => 1,
            Self::Vec2 => 2,
            Self::Vec3 => 3,
            Self::Vec4 => 4,
            Self::Sampler2D => 0,
        }
    }

    pub fn glsl_name(self) -> &'static str {
        match self {
            Self::Float => "float",
            Self::Vec2 => "vec2",
            Self::Vec3 => "vec3",
            Self::Vec4 => "vec4",
            Self::Int => "int",
            Self::Bool => "bool",
            Self::Sampler2D => "sampler2D",
        }
    }
}

/// One GLSL `uniform` declaration mapped onto a `u.params[slot]` vector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlslUniform {
    pub name: String,
    pub kind: GlslUniformKind,
    pub slot: usize,
}

/// Result of translating a GLSL fragment shader to the Kani user-shader WGSL
/// interface (`uniforms.params` slots are consumed in declaration order).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslatedGlsl {
    pub wgsl: String,
    pub uniforms: Vec<GlslUniform>,
    /// Name of the `sampler2D` variable sampled by `texture2D`, when present.
    pub texture_sampler: Option<String>,
    /// All `sampler2D` uniforms in declaration order (binding 1/2, 3/4, ...).
    pub texture_samplers: Vec<String>,
}

/// Returns true when source looks like GLSL/QML ShaderEffect shader code
/// rather than WGSL.
pub fn looks_like_glsl(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    if lower.contains("fn ") || lower.contains("var<") || lower.contains("@fragment") || lower.contains("@vertex") {
        return false;
    }
    lower.contains("void main")
        || lower.contains("#version")
        || lower.contains("gl_fragcolor")
        || lower.contains("gl_position")
        || lower.contains("texture2d(")
        || (lower.contains("uniform ") && lower.contains(';'))
}

const GLSL_VS_HEADER_BASE: &str = r#"
struct Uniforms {
    transform: vec4<f32>,
    translation_size: vec4<f32>,
    viewport_opacity: vec4<f32>,
    clip: vec4<f32>,
    params: array<vec4<f32>, 8>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var kani_source_tex: texture_2d<f32>;
@group(0) @binding(2) var kani_source_samp: sampler;
"#;

const GLSL_VS_REST: &str = r#"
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
"#;

fn glsl_header(sampler_count: usize) -> String {
    let mut out = String::from(GLSL_VS_HEADER_BASE);
    for i in 1..sampler_count.max(1) {
        out.push_str(&format!(
            "@group(0) @binding({}) var kani_source_tex_{i}: texture_2d<f32>;\n@group(0) @binding({}) var kani_source_samp_{i}: sampler;\n",
            1 + 2 * i,
            2 + 2 * i
        ));
    }
    out.push_str(GLSL_VS_REST);
    out
}

/// Translates a common subset of GLSL/QML fragment shaders into a complete
/// WGSL user shader module suitable for [`validate_user_shader`].
///
/// Supported:
/// * `uniform` declarations of `float`/`vec2`/`vec3`/`vec4`/`int`/`bool`
///   (mapped to `u.params[slot]`) and a single `sampler2D` source.
/// * `varying vec2` aliases for the generated UV coordinate.
/// * `texture2D`/`texture`, `gl_FragColor`, `gl_FragCoord`, constructors,
///   simple local variables, `if`/`else`, assignments and arithmetic.
///
/// Unsupported constructs (loops, helper functions, matrices, arrays,
/// multiple sampled textures, ternary expressions, preprocessor conditionals)
/// return a descriptive [`ShaderError`] instead of silently stubbing the
/// effect.
pub fn translate_glsl_fragment(source: &str) -> Result<TranslatedGlsl, ShaderError> {
    let cleaned = strip_glsl_comments(source);
    let mut defines: Vec<(String, String)> = Vec::new();
    let mut declarations: Vec<String> = Vec::new();
    let mut main_start: Option<usize> = None;
    let mut offset = 0usize;
    for raw_line in cleaned.split_inclusive('\n') {
        let line = raw_line.trim();
        if line.is_empty() {
            offset += raw_line.len();
            continue;
        }
        if line.starts_with('#') {
            let directive = line[1..].trim();
            if let Some(rest) = directive.strip_prefix("define") {
                let rest = rest.trim();
                let mut parts = rest.splitn(2, char::is_whitespace);
                if let (Some(name), Some(value)) = (parts.next(), parts.next()) {
                    if !name.contains('(') {
                        defines.push((name.to_string(), value.trim().to_string()));
                    }
                }
            } else if directive.starts_with("version")
                || directive.starts_with("ifdef")
                || directive.starts_with("ifndef")
                || directive.starts_with("if")
                || directive.starts_with("else")
                || directive.starts_with("elif")
                || directive.starts_with("endif")
                || directive.starts_with("extension")
                || directive.starts_with("pragma")
            {
                // Allow conditional guards generated by Qt (`#ifdef GL_ES`,
                // precision blocks); no active define branching is needed for
                // the common fragment subset.
            } else {
                return Err(ShaderError::new(format!(
                    "unsupported GLSL preprocessor directive `{line}`"
                )));
            }
            offset += raw_line.len();
            continue;
        }
        if let Some(pos) = line.find("void main") {
            let before = line[..pos].trim();
            if !before.is_empty() {
                declarations.push(before.to_string());
            }
            main_start = Some(offset + raw_line.find("void main").unwrap_or(0));
            break;
        }
        declarations.push(line.to_string());
        offset += raw_line.len();
    }
    let Some(main_start) = main_start else {
        return Err(ShaderError::new("GLSL shader has no `void main()` entry point"));
    };
    let tail = &cleaned[main_start..];
    let open = tail
        .find('{')
        .ok_or_else(|| ShaderError::new("GLSL main has no opening brace"))?;
    let signature = tail[..open].trim();
    let params = signature
        .strip_prefix("void")
        .map(str::trim)
        .unwrap_or(signature)
        .trim_start_matches("main")
        .trim();
    if !(params == "()" || params == "(void)") {
        return Err(ShaderError::new(
            "GLSL main parameters are not supported by the fallback translator",
        ));
    }
    let body_start = main_start + open + 1;
    let body_end = find_matching_brace(&cleaned, main_start + open)
        .ok_or_else(|| ShaderError::new("GLSL main has an unbalanced brace"))?;
    let body = &cleaned[body_start..body_end];

    let mut uniforms: Vec<GlslUniform> = Vec::new();
    let mut samplers: Vec<String> = Vec::new();
    let mut varyings: Vec<String> = Vec::new();
    let decl_text = declarations.join(" ");
    for stmt in decl_text.split(';') {
        let stmt = stmt.trim();
        if stmt.is_empty() {
            continue;
        }
        let words: Vec<&str> = stmt.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        // Strip layout(...) qualifiers.
        let stmt_clean = remove_balanced_call(stmt, "layout");
        let mut words: Vec<&str> = stmt_clean.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let is_uniform = words[0] == "uniform";
        let is_varying = matches!(words[0], "varying" | "in");
        if !is_uniform && !is_varying {
            if words[0].starts_with("precision") {
                continue;
            }
            return Err(ShaderError::new(format!(
                "unsupported GLSL global declaration `{stmt}` (only uniform/varying declarations are supported)"
            )));
        }
        if is_uniform {
            words.remove(0);
        } else {
            words.remove(0);
        }
        words.retain(|w| !matches!(*w, "lowp" | "mediump" | "highp" | "flat" | "smooth"));
        if words.len() < 2 {
            return Err(ShaderError::new(format!(
                "malformed GLSL declaration `{stmt}`"
            )));
        }
        let ty = words[0];
        let rest = words[1..].join(" ");
        let names: Vec<&str> = rest
            .split(',')
            .map(|n| n.split('=').next().unwrap_or("").trim())
            .filter(|n| !n.is_empty())
            .collect();
        if is_varying {
            if ty != "vec2" {
                return Err(ShaderError::new(format!(
                    "unsupported GLSL varying type `{ty}`; only vec2 varyings are supported"
                )));
            }
            varyings.extend(names.into_iter().map(str::to_string));
            continue;
        }
        let kind = match ty {
            "float" | "highp float" | "mediump float" | "lowp float" => GlslUniformKind::Float,
            "vec2" => GlslUniformKind::Vec2,
            "vec3" => GlslUniformKind::Vec3,
            "vec4" => GlslUniformKind::Vec4,
            "int" => GlslUniformKind::Int,
            "bool" => GlslUniformKind::Bool,
            "sampler2D" => GlslUniformKind::Sampler2D,
            other => {
                return Err(ShaderError::new(format!(
                    "unsupported GLSL uniform type `{other}` (supported: float, vec2, vec3, vec4, int, bool, sampler2D)"
                )));
            }
        };
        for name in names {
            if !is_identifier(name) {
                return Err(ShaderError::new(format!(
                    "unsupported GLSL uniform declarator `{name}`"
                )));
            }
            if kind == GlslUniformKind::Sampler2D {
                samplers.push(name.to_string());
                uniforms.push(GlslUniform {
                    name: name.to_string(),
                    kind,
                    slot: 0,
                });
            } else {
                let slot = uniforms
                    .iter()
                    .filter(|u| u.kind != GlslUniformKind::Sampler2D)
                    .count();
                if slot >= MAX_USER_UNIFORM_VECTORS {
                    return Err(ShaderError::new(format!(
                        "GLSL shader uses more than {MAX_USER_UNIFORM_VECTORS} uniform vectors"
                    )));
                }
                uniforms.push(GlslUniform {
                    name: name.to_string(),
                    kind,
                    slot,
                });
            }
        }
    }
    if samplers.len() > MAX_USER_UNIFORM_VECTORS / 2 {
        return Err(ShaderError::new(format!(
            "GLSL shader uses more than {} sampler2D uniforms",
            MAX_USER_UNIFORM_VECTORS / 2
        )));
    }
    let texture_sampler = samplers.first().cloned();
    let texture_samplers = samplers.clone();

    // Helper functions / zero-argument constructs.
    let mut body_wgsl = String::new();
    // Apply simple #define constant substitution.
    let mut translated_body = body.to_string();
    for (name, value) in &defines {
        let replacement = convert_glsl_expr(value, &samplers)?;
        translated_body = replace_identifier(&translated_body, name, &replacement);
    }
    translate_glsl_block(
        &translated_body,
        &samplers,
        &mut body_wgsl,
    )?;

    let mut out = String::new();
    out.push_str(&glsl_header(samplers.len()));
    out.push_str("\n@fragment\nfn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n");
    out.push_str("    let c = u.clip;\n");
    out.push_str("    if (in.world_pos.x < c.x || in.world_pos.y < c.y || in.world_pos.x > c.x + c.z || in.world_pos.y > c.y + c.w) { discard; }\n");
    for uniform in &uniforms {
        if uniform.kind == GlslUniformKind::Sampler2D {
            continue;
        }
        let slot = uniform.slot;
        let expr = match uniform.kind {
            GlslUniformKind::Float => format!("u.params[{slot}].x"),
            GlslUniformKind::Vec2 => format!("u.params[{slot}].xy"),
            GlslUniformKind::Vec3 => format!("u.params[{slot}].xyz"),
            GlslUniformKind::Vec4 => format!("u.params[{slot}]"),
            GlslUniformKind::Int => format!("i32(u.params[{slot}].x)"),
            GlslUniformKind::Bool => format!("(u.params[{slot}].x != 0.0)"),
            GlslUniformKind::Sampler2D => unreachable!(),
        };
        out.push_str(&format!("    let {} = {expr};\n", uniform.name));
    }
    for varying in &varyings {
        if varying == "qt_TexCoord0" || varying == "v_texcoord" || varying == "uv" {
            out.push_str(&format!("    let {varying} = in.uv;\n"));
        } else {
            out.push_str(&format!("    let {varying} = in.uv;\n"));
        }
    }
    out.push_str("    var result = vec4<f32>(0.0);\n");
    out.push_str(&body_wgsl);
    out.push_str("    return result;\n}\n");

    validate_user_shader(&out).map_err(|err| {
        ShaderError::new(format!(
            "GLSL translation produced invalid WGSL: {}",
            err.message
        ))
    })?;
    Ok(TranslatedGlsl {
        wgsl: out,
        uniforms,
        texture_sampler,
        texture_samplers,
    })
}

fn strip_glsl_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

fn find_matching_brace(source: &str, open_index: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (idx, ch) in source[open_index..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open_index + idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn remove_balanced_call(stmt: &str, name: &str) -> String {
    let Some(start) = stmt.find(&format!("{name}(")) else {
        return stmt.to_string();
    };
    let mut depth = 0i32;
    let mut end = None;
    for (idx, ch) in stmt[start..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(start + idx + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    match end {
        Some(end) => format!("{}{}", &stmt[..start], &stmt[end..]),
        None => stmt.to_string(),
    }
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c == '_' || c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

fn replace_identifier(source: &str, name: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let bytes = source.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch == '_' || ch.is_ascii_alphabetic() {
            let start = i;
            i += 1;
            while i < bytes.len() {
                let c = bytes[i] as char;
                if c == '_' || c.is_ascii_alphanumeric() {
                    i += 1;
                } else {
                    break;
                }
            }
            let ident = &source[start..i];
            if ident == name {
                out.push_str(replacement);
            } else {
                out.push_str(ident);
            }
        } else {
            out.push(ch);
            i += 1;
        }
    }
    out
}

fn convert_glsl_expr(expr: &str, samplers: &[String]) -> Result<String, ShaderError> {
    let mut s = expr.trim().to_string();
    if s.contains('?') {
        return Err(ShaderError::new(
            "GLSL ternary `?:` expressions are not supported by the fallback translator",
        ));
    }
    for (glsl, wgsl) in [
        ("vec2(", "vec2<f32>("),
        ("vec3(", "vec3<f32>("),
        ("vec4(", "vec4<f32>("),
        ("ivec2(", "vec2<i32>("),
        ("ivec3(", "vec3<i32>("),
        ("ivec4(", "vec4<i32>("),
        ("mat2(", "mat2x2<f32>("),
        ("mat3(", "mat3x3<f32>("),
        ("mat4(", "mat4x4<f32>("),
        ("float(", "f32("),
        ("int(", "i32("),
    ] {
        s = s.replace(glsl, wgsl);
    }
    // Common function renames.
    s = replace_call(&s, "atan", "atan2", 2);
    s = replace_call(&s, "mod", "kani_mod", 2);
    s = replace_call(&s, "texture2D", "kani_texture", 2);
    s = replace_call(&s, "texture", "kani_texture", 2);
    s = s.replace("gl_FragColor", "result");
    s = s.replace("gl_FragCoord", "in.position");
    s = s.replace("gl_PointCoord", "in.uv");
    s = s.replace("gl_FrontFacing", "true");
    // Expand kani_texture calls into textureSample with our fixed bindings.
    s = expand_texture_calls(&s, samplers)?;
    // Expand mod(a, b) to `a - b * floor(a / b)` for literal/simple args.
    s = expand_mod_calls(&s);
    Ok(s)
}

fn replace_call(source: &str, from: &str, to: &str, arity: usize) -> String {
    let needle = format!("{from}(");
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(pos) = rest.find(&needle) {
        let before = &rest[..pos];
        let boundary_ok = pos == 0
            || !(rest.as_bytes()[pos - 1] as char).is_ascii_alphanumeric()
                && rest.as_bytes()[pos - 1] != b'_';
        out.push_str(before);
        if !boundary_ok {
            out.push_str(&needle);
            rest = &rest[pos + needle.len()..];
            continue;
        }
        let args_start = pos + needle.len();
        let mut depth = 1i32;
        let bytes = rest.as_bytes();
        let mut i = args_start;
        while i < bytes.len() {
            match bytes[i] as char {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        if i >= bytes.len() {
            out.push_str(&needle);
            rest = &rest[args_start..];
            continue;
        }
        let inner = &rest[args_start..i];
        if inner.split(',').count() == arity {
            out.push_str(to);
            out.push('(');
            out.push_str(inner);
            out.push(')');
        } else {
            out.push_str(&needle);
            out.push_str(inner);
            out.push(')');
        }
        rest = &rest[i + 1..];
    }
    out.push_str(rest);
    out
}

fn expand_texture_calls(source: &str, sampler_names: &[String]) -> Result<String, ShaderError> {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(pos) = rest.find("kani_texture(") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + "kani_texture(".len()..];
        let Some(close) = after.find(')') else {
            return Err(ShaderError::new("unterminated texture() call in GLSL body"));
        };
        let inner = &after[..close];
        let args = split_call_args(inner);
        if args.len() != 2 {
            return Err(ShaderError::new(
                "texture2D() requires (sampler, uv) arguments",
            ));
        }
        let sampler = args[0].trim();
        let index = sampler_names
            .iter()
            .position(|name| name == sampler)
            .unwrap_or_else(|| {
                if sampler_names.is_empty() {
                    0
                } else {
                    usize::MAX
                }
            });
        if index == usize::MAX {
            return Err(ShaderError::new(format!(
                "unknown sampler `{sampler}` in texture2D() (declared: {})",
                sampler_names.join(", ")
            )));
        }
        let uv = convert_glsl_expr(args[1], sampler_names)?;
        let (tex, samp) = if index == 0 {
            ("kani_source_tex".to_string(), "kani_source_samp".to_string())
        } else {
            (format!("kani_source_tex_{index}"), format!("kani_source_samp_{index}"))
        };
        out.push_str(&format!("textureSample({tex}, {samp}, {uv})"));
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn split_call_args(inner: &str) -> Vec<&str> {
    let mut args = Vec::new();
    let mut depth = 0i32;
    let mut start = 0usize;
    for (idx, ch) in inner.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                args.push(&inner[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    args.push(&inner[start..]);
    args
}

fn expand_mod_calls(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(pos) = rest.find("kani_mod(") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + "kani_mod(".len()..];
        let Some(close) = after.find(')') else {
            out.push_str("kani_mod(");
            rest = after;
            continue;
        };
        let inner = &after[..close];
        let args = split_call_args(inner);
        if args.len() == 2 {
            let a = args[0].trim();
            let b = args[1].trim();
            out.push_str(&format!("({a} - {b} * floor({a} / {b}))"));
        } else {
            out.push_str(&format!("kani_mod({inner})"));
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

fn glsl_type_to_wgsl(ty: &str) -> Option<&'static str> {
    match ty {
        "float" => Some("f32"),
        "vec2" => Some("vec2<f32>"),
        "vec3" => Some("vec3<f32>"),
        "vec4" => Some("vec4<f32>"),
        "int" => Some("i32"),
        "bool" => Some("bool"),
        "mat2" => Some("mat2x2<f32>"),
        "mat3" => Some("mat3x3<f32>"),
        "mat4" => Some("mat4x4<f32>"),
        _ => None,
    }
}

/// Translates GLSL statements/blocks. Rejects loop/switch constructs instead
/// of emitting invalid code.
fn translate_glsl_block(
    body: &str,
    samplers: &[String],
    out: &mut String,
) -> Result<(), ShaderError> {
    let mut stmt = String::new();
    let mut chars = body.chars().peekable();
    let mut brace_depth = 0usize;
    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                let header = stmt.trim();
                if !header.is_empty() {
                    check_unsupported_stmt(header)?;
                    let converted = translate_glsl_statement(header, samplers)?;
                    emit_line(out, &converted);
                    stmt.clear();
                }
                emit_line(out, "{");
                brace_depth += 1;
            }
            '}' => {
                let tail = stmt.trim();
                if !tail.is_empty() {
                    check_unsupported_stmt(tail)?;
                    let converted = translate_glsl_statement(tail, samplers)?;
                    emit_line(out, &converted);
                    stmt.clear();
                }
                if brace_depth == 0 {
                    return Err(ShaderError::new("unexpected `}` in GLSL main"));
                }
                brace_depth -= 1;
                emit_line(out, "}");
            }
            ';' => {
                let text = stmt.trim();
                if !text.is_empty() {
                    check_unsupported_stmt(text)?;
                    let converted = translate_glsl_statement(text, samplers)?;
                    emit_line(out, &converted);
                }
                stmt.clear();
            }
            _ => stmt.push(ch),
        }
    }
    let tail = stmt.trim();
    if !tail.is_empty() {
        check_unsupported_stmt(tail)?;
        let converted = translate_glsl_statement(tail, samplers)?;
        emit_line(out, &converted);
    }
    if brace_depth != 0 {
        return Err(ShaderError::new("unbalanced braces in GLSL main"));
    }
    Ok(())
}

fn emit_line(out: &mut String, line: &str) {
    if line == "{" || line == "}" {
        out.push_str("    ");
        out.push_str(line);
        out.push('\n');
    } else {
        out.push_str("    ");
        out.push_str(line);
        out.push('\n');
    }
}

fn check_unsupported_stmt(stmt: &str) -> Result<(), ShaderError> {
    let first = stmt.split_whitespace().next().unwrap_or("");
    if first.starts_with("for") || first.starts_with("while") || first.starts_with("switch") {
        return Err(ShaderError::new(format!(
            "GLSL `{first}` loops/switch are not supported by the fallback translator"
        )));
    }
    if stmt.contains("++") || stmt.contains("--") {
        return Err(ShaderError::new(
            "GLSL increment/decrement operators are not supported by the fallback translator",
        ));
    }
    if stmt.contains('?') {
        return Err(ShaderError::new(
            "GLSL ternary `?:` expressions are not supported by the fallback translator",
        ));
    }
    if stmt.starts_with("return") && !stmt[6..].trim().is_empty() {
        return Err(ShaderError::new(
            "GLSL main should assign gl_FragColor rather than returning a value",
        ));
    }
    Ok(())
}

fn translate_glsl_statement(
    stmt: &str,
    samplers: &[String],
) -> Result<String, ShaderError> {
    let trimmed = stmt.trim();
    // Control-flow headers retain their trailing keyword (`if (...) {}` is
    // split at `{`, so the header has no brace here).
    let mut words = trimmed.split_whitespace();
    let first = words.next().unwrap_or("");
    if first == "if" || first == "else" {
        if let Some(rest) = trimmed.strip_prefix("else if") {
            return Ok(format!(
                "else if {}",
                convert_condition(rest.trim(), samplers)?
            ));
        }
        if first == "else" {
            let condition = trimmed[first.len()..].trim();
            if condition.is_empty() {
                return Ok("else".into());
            }
        }
        let condition = trimmed[first.len()..].trim();
        return Ok(format!(
            "if {}",
            convert_condition(condition, samplers)?
        ));
    }
    if first == "discard" {
        return Ok("discard;".into());
    }
    if trimmed == "return" {
        return Ok("return;".into());
    }
    if let Some(rest) = trimmed.strip_prefix("return") {
        let expr = convert_glsl_expr(rest.trim(), samplers)?;
        return Ok(format!("return {expr};"));
    }
    if first == "const" {
        // Ignore const qualifier and treat as local variable.
        return translate_glsl_statement(&trimmed[5..], samplers);
    }
    // Local variable declaration: `type name = init` or `type name`.
    if let Some((ty, rest)) = split_decl_type(trimmed) {
        let wgsl_ty = glsl_type_to_wgsl(ty).ok_or_else(|| {
            ShaderError::new(format!("unsupported GLSL type `{ty}` in local declaration"))
        })?;
        let rest = rest.trim();
        let (name, init) = match rest.find('=') {
            Some(eq) => (rest[..eq].trim(), Some(rest[eq + 1..].trim())),
            None => (rest, None),
        };
        if !is_identifier(name) {
            return Err(ShaderError::new(format!(
                "unsupported GLSL local declaration `{trimmed}`"
            )));
        }
        return match init {
            Some(expr) => {
                let converted = convert_glsl_expr(expr, samplers)?;
                Ok(format!("var {name}: {wgsl_ty} = {converted};"))
            }
            None => Ok(format!("var {name}: {wgsl_ty};")),
        };
    }
    // Plain expression/assignment statement.
    let converted = convert_glsl_expr(trimmed, samplers)?;
    Ok(format!("{converted};"))
}

fn split_decl_type(stmt: &str) -> Option<(&str, &str)> {
    let trimmed = stmt.trim_start();
    for ty in [
        "float", "vec2", "vec3", "vec4", "int", "bool", "mat2", "mat3", "mat4",
    ] {
        if let Some(rest) = trimmed.strip_prefix(ty) {
            if rest.starts_with(char::is_whitespace) {
                return Some((ty, rest.trim_start()));
            }
        }
    }
    None
}

fn convert_condition(cond: &str, samplers: &[String]) -> Result<String, ShaderError> {
    let inner = cond
        .trim()
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(cond.trim());
    convert_glsl_expr(inner, samplers)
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

    #[test]
    fn translates_common_glsl_fragment_shader() {
        let glsl = r#"
            #version 450
            #ifdef GL_ES
            precision mediump float;
            #endif
            uniform float u_time;
            uniform vec4 tint;
            uniform sampler2D source;
            varying highp vec2 qt_TexCoord0;
            void main() {
                vec4 base = texture2D(source, qt_TexCoord0);
                float pulse = 0.5 + 0.5 * sin(u_time);
                gl_FragColor = base * tint * pulse;
            }
        "#;
        let translated = translate_glsl_fragment(glsl).unwrap();
        assert_eq!(translated.uniforms.len(), 3);
        assert_eq!(translated.uniforms[0].name, "u_time");
        assert_eq!(translated.uniforms[0].slot, 0);
        assert_eq!(translated.uniforms[1].kind, GlslUniformKind::Vec4);
        assert_eq!(translated.texture_sampler.as_deref(), Some("source"));
        assert!(translated.wgsl.contains("textureSample(kani_source_tex"));
        let info = validate_user_shader(&translated.wgsl).unwrap();
        assert!(info.has_vertex("vs_main"));
        assert!(info.has_fragment("fs_main"));
    }

    #[test]
    fn glsl_translator_handles_if_else() {
        let source = r#"
            uniform float t;
            void main() {
                if (t > 0.5) {
                    gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0);
                } else {
                    gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0);
                }
            }
        "#;
        let translated = translate_glsl_fragment(source).unwrap();
        assert!(translated.wgsl.contains("if "));
        assert!(translated.wgsl.contains("else"));
    }

    #[test]
    fn glsl_translator_reports_unsupported_constructs_clearly() {
        let err = translate_glsl_fragment(
            "uniform float t; void main() { for (int i = 0; i < 4; i++) { } gl_FragColor = vec4(1.0); }",
        )
        .unwrap_err();
        assert!(err.message.contains("for"), "{}", err.message);
        let err = translate_glsl_fragment(
            "uniform mat4 m; void main() { gl_FragColor = vec4(1.0); }",
        )
        .unwrap_err();
        assert!(err.message.contains("mat4"), "{}", err.message);
        let multi = translate_glsl_fragment(
            "uniform sampler2D a; uniform sampler2D b; void main() { gl_FragColor = texture2D(b, vec2(0.0)); }",
        )
        .unwrap();
        assert_eq!(multi.texture_samplers, vec!["a".to_string(), "b".to_string()]);
        assert!(multi.wgsl.contains("kani_source_tex_1"), "{}", multi.wgsl);
        assert!(multi.wgsl.contains("textureSample(kani_source_tex_1, kani_source_samp_1"), "{}", multi.wgsl);
    }
}
