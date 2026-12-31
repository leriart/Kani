// SPDX-License-Identifier: AGPL-3.0-only
//! Lightweight QML source preprocessing for namespace enum constants.
//!
//! `qml-runtime` only resolves a few namespace objects (`Easing`, `Loader`).
//! Real QtQuick documents use enum constants such as `Text.AlignHCenter`,
//! `Gradient.Horizontal`, `PathArc.Clockwise`, `ShapePath.RoundCap`,
//! `Image.PreserveAspectCrop` or `Font.DemiBold` in bindings. Rewriting those
//! constants to their numeric values before handing the source to the engine
//! keeps the runtime crate untouched while letting the bridge read the same
//! numeric values it registers as type defaults.
//!
//! The scanner skips string literals and comments, so file paths, colors and
//! comments are never modified.

const CONSTANTS: &[(&str, &str)] = &[
    // PathArc direction (bridge treats 1 as clockwise).
    ("PathArc.Clockwise", "1"),
    ("PathArc.Counterclockwise", "2"),
    // Gradient orientation.
    ("Gradient.Vertical", "0"),
    ("Gradient.Horizontal", "1"),
    // Shape renderer types and pen styles.
    ("Shape.UnknownRenderer", "0"),
    ("Shape.GeometryRenderer", "1"),
    ("Shape.CurveRenderer", "2"),
    ("ShapePath.FlatCap", "0"),
    ("ShapePath.SquareCap", "1"),
    ("ShapePath.RoundCap", "2"),
    ("ShapePath.MiterJoin", "0"),
    ("ShapePath.BevelJoin", "1"),
    ("ShapePath.RoundJoin", "2"),
    ("ShapePath.OddEvenFill", "0"),
    ("ShapePath.WindingFill", "1"),
    // Text alignment / wrapping / elision.
    ("Text.AlignLeft", "1"),
    ("Text.AlignRight", "2"),
    ("Text.AlignHCenter", "4"),
    ("Text.AlignJustify", "8"),
    ("Text.AlignTop", "32"),
    ("Text.AlignBottom", "64"),
    ("Text.AlignVCenter", "128"),
    ("Text.NoWrap", "0"),
    ("Text.WordWrap", "1"),
    ("Text.WrapAnywhere", "2"),
    ("Text.Wrap", "3"),
    ("Text.ElideNone", "0"),
    ("Text.ElideRight", "1"),
    ("Text.ElideLeft", "2"),
    ("Text.ElideMiddle", "3"),
    ("Text.PlainText", "0"),
    ("Text.StyledText", "1"),
    ("Text.RichText", "2"),
    ("Text.AutoText", "3"),
    ("TextInput.AlignLeft", "1"),
    ("TextInput.AlignRight", "2"),
    ("TextInput.AlignHCenter", "4"),
    ("TextInput.AlignTop", "32"),
    ("TextInput.AlignBottom", "64"),
    ("TextInput.AlignVCenter", "128"),
    // Image fill modes.
    ("Image.Stretch", "0"),
    ("Image.PreserveAspectFit", "1"),
    ("Image.PreserveAspectCrop", "2"),
    ("Image.Tile", "3"),
    ("Image.TileVertically", "4"),
    ("Image.TileHorizontally", "5"),
    ("Image.Pad", "6"),
    ("AnimatedImage.Stretch", "0"),
    ("AnimatedImage.PreserveAspectFit", "1"),
    ("AnimatedImage.PreserveAspectCrop", "2"),
    ("AnimatedImage.Tile", "3"),
    // Font weights.
    ("Font.Thin", "100"),
    ("Font.ExtraLight", "200"),
    ("Font.Light", "300"),
    ("Font.Normal", "400"),
    ("Font.Medium", "500"),
    ("Font.DemiBold", "600"),
    ("Font.Bold", "700"),
    ("Font.ExtraBold", "800"),
    ("Font.Black", "900"),
];

/// Rewrites known namespace enum constants outside strings and comments.
pub fn rewrite_qml_enums(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'"' || c == b'\'' || c == b'`' {
            let quote = c;
            out.push(c as char);
            i += 1;
            while i < bytes.len() {
                let ch = bytes[i];
                out.push(ch as char);
                i += 1;
                if ch == b'\\' && i < bytes.len() {
                    out.push(bytes[i] as char);
                    i += 1;
                    continue;
                }
                if ch == quote {
                    break;
                }
            }
            continue;
        }
        if c == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                out.push(bytes[i] as char);
                i += 1;
            }
            continue;
        }
        if c == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            out.push_str("/*");
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                out.push(bytes[i] as char);
                i += 1;
            }
            if i + 1 < bytes.len() {
                out.push_str("*/");
                i += 2;
            }
            continue;
        }
        if is_ident_start(c) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_continue(bytes[i]) {
                i += 1;
            }
            // Continue reading dotted identifier chain segments.
            let mut chain_end = i;
            loop {
                if chain_end < bytes.len()
                    && bytes[chain_end] == b'.'
                    && chain_end + 1 < bytes.len()
                    && is_ident_start(bytes[chain_end + 1])
                {
                    let mut j = chain_end + 2;
                    while j < bytes.len() && is_ident_continue(bytes[j]) {
                        j += 1;
                    }
                    chain_end = j;
                } else {
                    break;
                }
            }
            let chain = &source[start..chain_end];
            if let Some((_, value)) = CONSTANTS.iter().find(|(name, _)| *name == chain) {
                out.push_str(value);
                i = chain_end;
            } else {
                out.push_str(&source[start..chain_end]);
                i = chain_end;
            }
            continue;
        }
        // Preserve multi-byte UTF-8 sequences byte-for-byte by copying chars.
        if c < 0x80 {
            out.push(c as char);
            i += 1;
        } else {
            let ch = source[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_enums_outside_strings_and_comments() {
        let src = r##"
            // Text.AlignHCenter in comment
            Text {
                text: "Text.AlignHCenter"
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                elide: Text.ElideRight
            }
            Gradient { orientation: Gradient.Horizontal }
            PathArc { direction: PathArc.Clockwise }
            Shape { preferredRendererType: Shape.CurveRenderer }
            Rectangle { color: "#ff0000" }
        "##;
        let out = rewrite_qml_enums(src);
        assert!(out.contains("horizontalAlignment: 4"));
        assert!(out.contains("wrapMode: 1"));
        assert!(out.contains("elide: 1"));
        assert!(out.contains("orientation: 1"));
        assert!(out.contains("direction: 1"));
        assert!(out.contains("preferredRendererType: 2"));
        assert!(out.contains("text: \"Text.AlignHCenter\""));
        assert!(out.contains("// Text.AlignHCenter in comment"));
        assert!(out.contains("color: \"#ff0000\""));
    }
}
