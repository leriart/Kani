//! Conversions between `zvariant` values and the lightweight
//! [`kani_shell::services::mpris::VariantValue`] subset used by pure models.

use std::collections::{BTreeMap, HashMap};

use kani_shell::services::mpris::VariantValue;
use zbus::zvariant::{OwnedValue, Value};

/// Unwraps nested D-Bus variants (`v` inside `a{sv}`) to the concrete value.
pub fn unwrap_value<'a>(mut value: &'a Value<'a>) -> &'a Value<'a> {
    while let Value::Value(inner) = value {
        value = inner.as_ref();
    }
    value
}

/// Converts a `zvariant::Value` into the Kani pure-model subset.
pub fn value_to_variant(value: &Value<'_>) -> VariantValue {
    match unwrap_value(value) {
        Value::Bool(v) => VariantValue::Bool(*v),
        Value::U8(v) => VariantValue::UInt(u64::from(*v)),
        Value::I16(v) => VariantValue::Int(i64::from(*v)),
        Value::U16(v) => VariantValue::UInt(u64::from(*v)),
        Value::I32(v) => VariantValue::Int(i64::from(*v)),
        Value::U32(v) => VariantValue::UInt(u64::from(*v)),
        Value::I64(v) => VariantValue::Int(*v),
        Value::U64(v) => VariantValue::UInt(*v),
        Value::F64(v) => VariantValue::Double(*v),
        Value::Str(s) => VariantValue::String(s.to_string()),
        Value::ObjectPath(path) => VariantValue::String(path.to_string()),
        Value::Signature(sig) => VariantValue::String(sig.to_string()),
        Value::Array(array) => {
            let mut strings = Vec::with_capacity(array.len());
            for item in array.iter() {
                match unwrap_value(item) {
                    Value::Str(s) => strings.push(s.to_string()),
                    Value::ObjectPath(path) => strings.push(path.to_string()),
                    _ => return VariantValue::Other(format!("{value:?}")),
                }
            }
            VariantValue::StringList(strings)
        }
        other => VariantValue::Other(format!("{other:?}")),
    }
}

/// Converts an owned D-Bus value into the Kani pure-model subset.
pub fn owned_to_variant(value: &OwnedValue) -> VariantValue {
    value_to_variant(value)
}

/// Converts an `a{sv}` property map from zbus into Kani's variant subset.
pub fn owned_map_to_variants(map: &HashMap<String, OwnedValue>) -> BTreeMap<String, VariantValue> {
    map.iter()
        .map(|(key, value)| (key.clone(), owned_to_variant(value)))
        .collect()
}

/// Extracts a string from a raw D-Bus value.
pub fn value_as_str(value: &Value<'_>) -> Option<String> {
    match unwrap_value(value) {
        Value::Str(s) => Some(s.to_string()),
        Value::ObjectPath(path) => Some(path.to_string()),
        Value::Signature(sig) => Some(sig.to_string()),
        _ => None,
    }
}

/// Extracts a boolean from a raw D-Bus value.
pub fn value_as_bool(value: &Value<'_>) -> Option<bool> {
    match unwrap_value(value) {
        Value::Bool(v) => Some(*v),
        _ => None,
    }
}

/// Extracts an integer or floating-point number as `f64`.
pub fn value_as_f64(value: &Value<'_>) -> Option<f64> {
    match unwrap_value(value) {
        Value::U8(v) => Some(f64::from(*v)),
        Value::I16(v) => Some(f64::from(*v)),
        Value::U16(v) => Some(f64::from(*v)),
        Value::I32(v) => Some(f64::from(*v)),
        Value::U32(v) => Some(f64::from(*v)),
        Value::I64(v) => Some(*v as f64),
        Value::U64(v) => Some(*v as f64),
        Value::F64(v) => Some(*v),
        _ => None,
    }
}

/// Extracts an integer from a raw D-Bus value.
pub fn value_as_i64(value: &Value<'_>) -> Option<i64> {
    match unwrap_value(value) {
        Value::U8(v) => Some(i64::from(*v)),
        Value::I16(v) => Some(i64::from(*v)),
        Value::U16(v) => Some(i64::from(*v)),
        Value::I32(v) => Some(i64::from(*v)),
        Value::U32(v) => Some(i64::from(*v)),
        Value::I64(v) => Some(*v),
        Value::U64(v) => i64::try_from(*v).ok(),
        _ => None,
    }
}

/// Extracts a list of strings from an array of strings/object paths.
pub fn value_as_string_list(value: &Value<'_>) -> Option<Vec<String>> {
    match unwrap_value(value) {
        Value::Array(array) => {
            let mut out = Vec::with_capacity(array.len());
            for item in array.iter() {
                out.push(value_as_str(item)?);
            }
            Some(out)
        }
        _ => None,
    }
}

/// Returns key/value pairs for a D-Bus dictionary (`a{sv}` / `a{ss}`).
pub fn value_as_dict_entries(value: &Value<'_>) -> Vec<(String, VariantValue)> {
    match unwrap_value(value) {
        Value::Dict(dict) => dict
            .iter()
            .filter_map(|(key, value)| {
                let key = value_as_str(key)?;
                Some((key, value_to_variant(value)))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Returns raw key/value pairs for a D-Bus dictionary.
pub fn value_as_raw_dict_entries<'a>(
    value: &'a Value<'a>,
) -> Vec<(String, &'a Value<'a>)> {
    match unwrap_value(value) {
        Value::Dict(dict) => dict
            .iter()
            .filter_map(|(key, value)| Some((value_as_str(key)?, value)))
            .collect(),
        _ => Vec::new(),
    }
}
