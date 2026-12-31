use std::collections::BTreeMap;

use qml_runtime::{FunctionRef, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

#[test]
fn value_conversions_and_helpers() {
    assert!(!QmlValue::Undefined.is_truthy());
    assert!(!QmlValue::Null.is_truthy());
    assert!(!QmlValue::Bool(false).is_truthy());
    assert!(!QmlValue::Number(0.0).is_truthy());
    assert!(!QmlValue::String(String::new()).is_truthy());
    assert!(QmlValue::Array(Vec::new()).is_truthy());
    assert!(QmlValue::Map(BTreeMap::new()).is_truthy());

    assert_eq!(QmlValue::Bool(true).to_number_js(), 1.0);
    assert_eq!(QmlValue::Null.to_number_js(), 0.0);
    assert!(QmlValue::Undefined.to_number_js().is_nan());
    assert_eq!(QmlValue::String(" 12.5 ".to_string()).to_number_js(), 12.5);
    assert_eq!(QmlValue::String("0xff".to_string()).to_number_js(), 255.0);

    assert_eq!(QmlValue::Number(3.0).to_js_string(), "3");
    assert_eq!(QmlValue::Number(3.5).to_js_string(), "3.5");
    assert_eq!(QmlValue::Null.to_js_string(), "null");
    assert_eq!(QmlValue::Undefined.to_js_string(), "undefined");
    assert_eq!(
        QmlValue::Array(vec![QmlValue::Number(1.0), QmlValue::Null, QmlValue::Bool(true)])
            .to_js_string(),
        "1,,true"
    );

    assert_eq!(QmlValue::Number(1.0).type_of(), "number");
    assert_eq!(QmlValue::Null.type_of(), "object");
    assert_eq!(QmlValue::Array(Vec::new()).type_of(), "object");
    assert_eq!(
        QmlValue::Function(FunctionRef::Builtin("x".to_string())).type_of(),
        "function"
    );

    assert!(QmlValue::Number(1.0).strict_eq(&QmlValue::Number(1.0)));
    assert!(!QmlValue::Number(1.0).strict_eq(&QmlValue::String("1".to_string())));
    assert!(QmlValue::Number(1.0).loose_eq(&QmlValue::String("1".to_string())));
    assert!(QmlValue::Undefined.loose_eq(&QmlValue::Null));
    assert_eq!(
        QmlValue::String("a".to_string()).add(&QmlValue::Number(2.0)),
        QmlValue::String("a2".to_string())
    );
    assert_eq!(
        QmlValue::Number(2.0).add(&QmlValue::Number(3.0)),
        QmlValue::Number(5.0)
    );
}

#[test]
fn value_coercion_matches_property_kinds() {
    assert_eq!(
        QmlValue::String("42".to_string()).coerce(PropertyKind::Int),
        QmlValue::Number(42.0)
    );
    assert_eq!(
        QmlValue::Number(3.9).coerce(PropertyKind::Int),
        QmlValue::Number(3.0)
    );
    assert_eq!(
        QmlValue::Number(0.0).coerce(PropertyKind::Bool),
        QmlValue::Bool(false)
    );
    assert_eq!(
        QmlValue::Bool(true).coerce(PropertyKind::String),
        QmlValue::String("true".to_string())
    );
    assert_eq!(
        QmlValue::Number(5.0).coerce(PropertyKind::List),
        QmlValue::Array(vec![QmlValue::Number(5.0)])
    );
    assert_eq!(
        QmlValue::Undefined.coerce(PropertyKind::List),
        QmlValue::Array(Vec::new())
    );
    assert_eq!(
        QmlValue::default_for_kind(PropertyKind::Int),
        QmlValue::Number(0.0)
    );
    assert_eq!(
        QmlValue::default_for_kind(PropertyKind::String),
        QmlValue::String(String::new())
    );

    assert_eq!(QmlValue::from("hi"), QmlValue::String("hi".to_string()));
    assert_eq!(QmlValue::from(7i32), QmlValue::Number(7.0));
    assert_eq!(QmlValue::from(ObjectId(3)), QmlValue::Object(ObjectId(3)));
    assert_eq!(
        QmlValue::from(Some("x")),
        QmlValue::String("x".to_string())
    );
    assert_eq!(QmlValue::from(None::<&str>), QmlValue::Null);
}
