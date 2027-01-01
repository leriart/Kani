// SPDX-License-Identifier: AGPL-3.0-only
//! Deterministic parser/codec fuzz and robustness tests.
//!
//! No fuzzing dependency is used: a tiny splitmix64 PRNG drives bounded,
//! reproducible inputs so the suite stays fast and deterministic in CI.

use qml_syntax::{
    decode_document, encode_document, parse_object, parse_str, DecodeError, Document, ValueExpr,
};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next() % bound as u64) as usize
        }
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 24) as u8
    }
}

const UNICODE_EDGE_CHARS: &[char] = &[
    '\u{0}',
    '\u{1}',
    '\u{7f}',
    '\u{80}',
    '\u{a0}',
    '\u{200b}',
    '\u{202e}',
    '\u{301}',
    '\u{feff}',
    '\u{fffd}',
    'é',
    'ß',
    '中',
    '😀',
    '🧪',
];

fn assert_valid_error(error: &qml_syntax::Error) {
    if let qml_syntax::Error::Parse(parse) = error {
        assert!(parse.line >= 1, "{error:?}");
        assert!(parse.column >= 1, "{error:?}");
        assert!(!parse.message.is_empty(), "{error:?}");
    }
}

fn check_source(source: &str) {
    match parse_str(source) {
        Ok(document) => {
            let encoded = encode_document(&document);
            assert!(encoded.starts_with(b"QAST"));
            let decoded = decode_document(&encoded).expect("parser output must round-trip");
            assert_eq!(decoded, document);
        }
        Err(error) => assert_valid_error(&error),
    }
    // Parser entry points share the same recovery invariants.
    if let Err(error) = parse_object(source) {
        assert_valid_error(&error);
    }
}

#[test]
fn parser_structured_corrupt_inputs_fail_cleanly() {
    let cases: &[(&str, Option<&str>)] = &[
        ("Item { text: \"unterminated", Some("unterminated")),
        ("Item { text: 'unterminated", Some("unterminated")),
        ("Item { text: \"trailing escape\\", Some("unterminated")),
        ("Item { /* unterminated comment", Some("unterminated")),
        ("Item { x: /unterminated regex\n y: 1 }", Some("regular expression")),
        ("Item { x: `unterminated template\n y: 1 }", None),
        ("Item {\n width: 10\n", Some("unterminated")),
        ("Item { function f(a, b { return a; } }", Some("expected")),
        ("Item { enum E { A = [1, 2 } }", Some("unbalanced")),
        ("Item { property list<Item x: null }", None),
        ("import", Some("identifier")),
        ("import \"unterminated", Some("unterminated")),
        ("import QtQuick as", Some("identifier")),
        ("import QtQuick 2.15 as 9bad", Some("identifier")),
        ("pragma", Some("identifier")),
        ("Item { onClicked: {", Some("unterminated")),
        ("Item { onClicked: /abc", Some("unterminated")),
        ("Item { property var x: [1, 2", Some("unbalanced")),
        ("Item { Keys.onPressed: (event) => { if (event) { } } }", None),
        ("Item { random garbage }", None),
        ("\0Item { property int \0x: 1 }", None),
        ("Item { property string s: \"a\0b\" }", None),
        ("Item { // comment with \0 nul\n width: 1 }", None),
    ];
    for (source, expected) in cases {
        match parse_str(source) {
            Ok(_) => {
                // Only the deliberately valid/lenient sources may parse.
                assert!(
                    expected.is_none(),
                    "expected error containing {:?} for {:?}",
                    expected,
                    source
                );
            }
            Err(error) => {
                assert_valid_error(&error);
                if let Some(expected) = expected {
                    assert!(
                        error.message().contains(expected),
                        "for {source:?}: expected message containing {expected:?}, got {error}"
                    );
                }
            }
        }
    }

    // Arbitrary valid UTF-8 edge characters must never panic. Multi-byte
    // chars inside strings, identifiers, comments and bindings are valid input.
    for ch in UNICODE_EDGE_CHARS {
        let sources = [
            format!("Item {{ property string s: \"{ch}\" }}"),
            format!("Item {{ // {ch}\n width: 1 }}"),
            format!("Item {{ property int {ch}x: 1 }}"),
            format!("Item {{ x: 1 {ch} 2 }}"),
            format!("import \"{ch}\"\nItem {{}}"),
            format!("{ch}"),
            format!("Item {{ text: {ch} }}"),
        ];
        for source in sources {
            check_source(&source);
        }
    }

    // BOM and combining sequences at boundaries.
    check_source("\u{feff}import QtQuick\nItem { property string label: \"e\u{301}😀\" }");
    check_source("Item { property string s: \"\\u{1f600}\" }");
    check_source("Item { property string s: \"\\");

    // Huge numbers and long identifiers/strings must stay bounded and parse
    // (bindings are kept as raw source) or return a structured error.
    let digits = "9".repeat(4096);
    for source in [
        format!("Item {{ property var n: {digits} }}"),
        format!("Item {{ property real n: 1e{digits} }}"),
        format!("Item {{ property var n: -{digits}.{digits}e+{digits} }}"),
        format!("Item {{ enum E {{ Huge = {digits} }} }}"),
        format!("Item {{ property string s: \"{digits}\" }}"),
        format!("Item {{ property int {}: 1 }}", "a".repeat(1024)),
    ] {
        check_source(&source);
    }

    // Malformed/non-UTF-8-adjacent byte sequences are represented as valid
    // UTF-8 replacement chars when callers decode bytes lossily.
    check_source(&String::from_utf8_lossy(&[0xff, 0xfe, b'I', b'{', 0x00]));
}

#[test]
fn parser_deep_nesting_hits_recursion_limit_without_stack_overflow() {
    // Run on a modest stack to catch accidental recursion growth.
    let handle = std::thread::Builder::new()
        .name("qml-parser-depth".into())
        .stack_size(1024 * 1024)
        .spawn(|| {
            for depth in [256usize, 2_000, 20_000] {
                let nested = format!(
                    "Item {{{}{}",
                    "Item {".repeat(depth),
                    "}".repeat(depth + 1)
                );
                let error = parse_str(&nested).expect_err("deep object nesting must be rejected");
                assert_valid_error(&error);
                assert!(
                    error.message().contains("nesting depth"),
                    "depth {depth}: {error}"
                );

                let value_nested = format!(
                    "Item {{ property var x: {}1{} }}",
                    "Item { property var v: ".repeat(depth),
                    " }".repeat(depth)
                );
                assert!(parse_str(&value_nested).is_err(), "depth {depth}");

                let components = format!(
                    "Item {{ {}Item {{}} {} }}",
                    "component C: ".repeat(depth),
                    "}".repeat(depth)
                );
                assert!(parse_str(&components).is_err(), "depth {depth}");

                let types = format!(
                    "Item {{ property {}int{} x: 1 }}",
                    "list<".repeat(depth),
                    ">".repeat(depth)
                );
                let error = parse_str(&types).expect_err("deep generic types must be rejected");
                assert!(
                    error.message().contains("nesting depth"),
                    "depth {depth}: {error}"
                );
            }

            // Deep arrays/unbalanced delimiters stay linear/bounded.
            let arrays = format!("Item {{ property var x: {}{} }}", "[".repeat(5_000), "]".repeat(5_000));
            check_source(&arrays);
            let unbalanced = format!("Item {{ property var x: {}", "[".repeat(20_000));
            let error = parse_str(&unbalanced).expect_err("unbalanced array must fail");
            assert_valid_error(&error);

            // Moderate nesting remains supported and round-trips through codec.
            let depth = 16;
            let moderate = format!(
                "Item {{ Item {{ {} property int leaf: 7 {} }} }}",
                "Item { ".repeat(depth),
                " }".repeat(depth)
            );
            let document = parse_str(&moderate).expect("moderate nesting must parse");
            let decoded = decode_document(&encode_document(&document)).unwrap();
            assert_eq!(decoded, document);
        })
        .expect("spawn parser depth test");
    handle.join().expect("parser depth thread must not panic");
}

const SEEDS: &[&str] = &[
    "import QtQuick 2.15\nRectangle { id: root; width: 10; height: 20; color: \"#fff\" }\n",
    "import Quickshell\nShellRoot { PanelWindow { anchors.top: true; implicitHeight: 32 } }\n",
    "Item { property list<string> names: [\"a\", \"b\"]; signal s(int x); function f(a: int): real { return a / 2; } }\n",
    "Item { enum E { A = 1, B = 2 }; component C: Rectangle { width: 4 }; Keys.onPressed: (e) => { e.accepted = true; } }\n",
    "pragma ComponentBehavior: Bound\nimport \"lib/viz.js\" as Viz\nQtObject { property var data: { a: [1, 2], b: /re/g.test(\"x\") } }\n",
    "//@ pragma UseQApplication\nItem { onClicked: if (enabled) { x = 1; } else { y = `t${a}`; } }\n",
];

fn random_char(rng: &mut Rng) -> char {
    if rng.below(8) == 0 {
        UNICODE_EDGE_CHARS[rng.below(UNICODE_EDGE_CHARS.len())]
    } else {
        const ALPHABET: &[u8] = b"abcXYZ0129_{}[]()<>:'\",;./\\*+-=!?`\n\r\t @#$%^&|~";
        ALPHABET[rng.below(ALPHABET.len())] as char
    }
}

#[test]
fn parser_deterministic_random_fuzz_is_bounded_and_safe() {
    let mut rng = Rng::new(0x5eed_7e57_c0de_f00d);
    for iteration in 0..1200 {
        let mode = iteration % 4;
        let source = match mode {
            0 => {
                // Random char soup with structural lexis mixed in.
                let len = rng.below(220);
                let mut out = String::with_capacity(len);
                for _ in 0..len {
                    out.push(random_char(&mut rng));
                }
                out
            }
            1 => {
                // Mutate a valid seed by deleting/replacing/inserting chars.
                let seed = SEEDS[rng.below(SEEDS.len())];
                let mut chars: Vec<char> = seed.chars().collect();
                let edits = 1 + rng.below(12);
                for _ in 0..edits {
                    if chars.is_empty() {
                        chars.push(random_char(&mut rng));
                        continue;
                    }
                    match rng.below(4) {
                        0 => {
                            let idx = rng.below(chars.len());
                            chars.remove(idx);
                        }
                        1 => {
                            let idx = rng.below(chars.len());
                            chars[idx] = random_char(&mut rng);
                        }
                        2 => {
                            let idx = rng.below(chars.len() + 1);
                            chars.insert(idx, random_char(&mut rng));
                        }
                        _ => {
                            let start = rng.below(chars.len());
                            let end = (start + 1 + rng.below(8)).min(chars.len());
                            chars.drain(start..end);
                        }
                    }
                }
                chars.into_iter().collect()
            }
            2 => {
                // Structured token soup resembling QML members/imports.
                const TOKENS: &[&str] = &[
                    "import ", "pragma ", "property ", "readonly ", "required ", "default ",
                    "signal ", "function ", "enum ", "component ", "on", "QtObject", "Item",
                    "Rectangle", "list<", ">", "{", "}", "[", "]", "(", ")", ":", ";", ",",
                    "\"", "'", "`", "//", "/*", "*/", "/", "\\", "\n", " ", "123", "1e999",
                    "as", "id", "0x", "??", "=>", "onClicked", "Text", "x", "1",
                ];
                let count = rng.below(80);
                let mut out = String::new();
                for _ in 0..count {
                    out.push_str(TOKENS[rng.below(TOKENS.len())]);
                }
                out
            }
            _ => {
                // Unterminated constructs with random payloads.
                let prefix = [
                    "Item { x: \"",
                    "Item { /*",
                    "Item { x: /",
                    "Item { x: `",
                    "Item { function f() {",
                    "import \"",
                    "Item { property var x: [",
                    "Item { enum E {",
                    "Item { component C: Item {",
                ][rng.below(9)];
                let len = rng.below(80);
                let mut out = String::from(prefix);
                for _ in 0..len {
                    out.push(random_char(&mut rng));
                }
                out
            }
        };
        check_source(&source);
    }
}

#[test]
fn ast_codec_handles_corrupt_truncated_and_hostile_bytes() {
    let source = r#"
        import QtQuick
        import Quickshell.Io as Io
        QtObject {
            id: root
            property int n: 42
            property list<string> names: ["a", "b"]
            signal changed(int value)
            function f(x: real): real { return x * 2; }
            enum Mode { A = 1, B = 2 }
            component Badge: Rectangle { width: 3 }
            Item { property var nested: { a: [1, 2] } }
        }
    "#;
    let document = parse_str(source).unwrap();
    let encoded = encode_document(&document);
    assert_eq!(decode_document(&encoded).unwrap(), document);

    // Every truncation prefix must fail cleanly (except the complete input).
    for len in 0..encoded.len() {
        let result = decode_document(&encoded[..len]);
        assert!(result.is_err(), "truncated at {len} must fail");
    }

    // Every single-byte corruption and insertion/deletion must not panic.
    for index in 0..encoded.len() {
        let mut mutated = encoded.clone();
        mutated[index] ^= 0xA5;
        let _ = decode_document(&mutated);
        mutated[index] = 0xFF;
        let _ = decode_document(&mutated);
    }
    for index in (0..encoded.len()).step_by(7) {
        let mut truncated = encoded.clone();
        truncated.remove(index);
        let _ = decode_document(&truncated);
        let mut extended = encoded.clone();
        extended.insert(index, 0x7F);
        let _ = decode_document(&extended);
    }

    // Invalid UTF-8 in a string payload, even with valid framing.
    let mut invalid_utf8 = b"QAST".to_vec();
    invalid_utf8.extend_from_slice(&1u16.to_le_bytes());
    invalid_utf8.extend_from_slice(&0u64.to_le_bytes()); // imports
    invalid_utf8.extend_from_slice(&0u64.to_le_bytes()); // pragmas
    invalid_utf8.extend_from_slice(&1u64.to_le_bytes()); // type name len
    invalid_utf8.push(0xFF);
    assert_eq!(decode_document(&invalid_utf8), Err(DecodeError::InvalidUtf8));

    // Hostile length prefixes must be rejected without allocating.
    let hostile_len = |len: u64| {
        let mut bytes = b"QAST".to_vec();
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&len.to_le_bytes());
        bytes
    };
    assert!(matches!(
        decode_document(&hostile_len(u64::MAX)),
        Err(DecodeError::InvalidLength { .. })
    ));
    assert!(matches!(
        decode_document(&hostile_len(1_000_000_000)),
        Err(DecodeError::InvalidLength { .. })
    ));

    // Bad version/tag/magic/trailing bytes.
    let mut bad_version = encoded.clone();
    bad_version[4..6].copy_from_slice(&u16::MAX.to_le_bytes());
    assert_eq!(
        decode_document(&bad_version),
        Err(DecodeError::UnsupportedVersion(u16::MAX))
    );
    let mut trailing = encoded.clone();
    trailing.extend_from_slice(b"junk");
    assert_eq!(decode_document(&trailing), Err(DecodeError::TrailingBytes(4)));

    // Random bytes, including magic/version-prefixed random payloads.
    let mut rng = Rng::new(0xdead_beef_1234_5678);
    for iteration in 0..1500 {
        let len = if iteration % 5 == 0 {
            rng.below(16)
        } else {
            rng.below(512)
        };
        let mut bytes: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        if iteration % 3 == 0 && bytes.len() >= 2 {
            let mut prefixed = b"QAST".to_vec();
            prefixed.extend_from_slice(&1u16.to_le_bytes());
            prefixed.extend_from_slice(&bytes);
            bytes = prefixed;
        }
        let _ = decode_document(&bytes);
    }

    // Excessive AST nesting is rejected by the decoder depth guard.
    let mut deep_document: Document = parse_str("QtObject { property var x: 1 }").unwrap();
    let mut value = ValueExpr::Array(vec![ValueExpr::Binding("1".into())]);
    for _ in 0..600 {
        value = ValueExpr::Array(vec![value]);
    }
    deep_document.root.properties[0].default = Some(value);
    let deep_bytes = encode_document(&deep_document);
    assert_eq!(decode_document(&deep_bytes), Err(DecodeError::TooDeep));
}
