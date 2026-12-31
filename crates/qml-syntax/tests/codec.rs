// SPDX-License-Identifier: AGPL-3.0-only
use qml_syntax::{decode_document, encode_document, parse_str, DecodeError};

#[test]
fn ast_roundtrips_through_binary_codec() {
    let source = r#"
    //@ pragma UseQApplication
    pragma ComponentBehavior: Bound
    import QtQuick 2.15
    import Quickshell.Io as Io
    import "lib/viz.js" as Viz

    Item {
        id: root
        property int width: 10
        readonly property list<string> names: ["a", "b"]
        required property color accent
        default property var content
        property alias inner: child.value
        signal changed(int count, string label)
        enum Mode { Idle = 0, Running = 1 << 2 }
        function format(edge: string): real { return edge === "top" ? 3 : 1 }
        component Badge: Rectangle { width: 4 }
        onClicked: if (enabled) root.activate()
        Keys.onReturnPressed: { root.accept() }
        Component.onCompleted: root.ready = true
        Behavior on width { NumberAnimation { duration: 120 } }
        Item {
            id: child
            property var values: [1, 2, 3]
            property var data: { a: 1, b: "two" }
            property var nested: QtObject { property bool flag: true }
        }
    }
    "#;
    let document = parse_str(source).unwrap();
    let encoded = encode_document(&document);
    assert!(encoded.starts_with(b"QAST"));
    let decoded = decode_document(&encoded).unwrap();
    assert_eq!(decoded, document);
}

#[test]
fn codec_rejects_bad_input_cleanly() {
    assert_eq!(decode_document(b""), Err(DecodeError::UnexpectedEof));
    assert_eq!(decode_document(b"XXXX"), Err(DecodeError::BadMagic));
    let document = parse_str("QtObject { property int x: 1 }").unwrap();
    let mut encoded = encode_document(&document);
    let version = u16::from_le_bytes([encoded[4], encoded[5]]);
    encoded[4] = (version + 1) as u8;
    assert!(matches!(
        decode_document(&encoded),
        Err(DecodeError::UnsupportedVersion(_))
    ));
    let mut truncated = encode_document(&document);
    truncated.truncate(truncated.len() / 2);
    assert!(decode_document(&truncated).is_err());
    let mut trailing = encode_document(&document);
    trailing.push(0);
    assert!(matches!(
        decode_document(&trailing),
        Err(DecodeError::TrailingBytes(1))
    ));
    let encoded = encode_document(&document);
    for index in 0..encoded.len() {
        let mut mutated = encoded.clone();
        mutated[index] ^= 0xFF;
        let _ = decode_document(&mutated);
    }
}
