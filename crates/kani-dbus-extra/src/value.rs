// SPDX-License-Identifier: AGPL-3.0-only
//! Owned, bus-independent property value representation.
//!
//! All mapping code operates on [`PropValue`] maps so it can be unit tested
//! without a bus. The real adapters convert D-Bus replies (`zvariant::Value`)
//! into this representation at the boundary.

use std::collections::{BTreeMap, HashMap};

use zvariant::{OwnedValue, Value as ZValue};

/// A D-Bus value converted to an owned, test-friendly representation.
#[derive(Debug, Clone, PartialEq)]
pub enum PropValue {
    String(String),
    Bool(bool),
    Int(i64),
    UInt(u64),
    Double(f64),
    Bytes(Vec<u8>),
    StrList(Vec<String>),
    List(Vec<PropValue>),
    Map(BTreeMap<String, PropValue>),
    Structure(Vec<PropValue>),
    /// Any value that has no mapping in the subset above.
    Other(String),
}

/// Property name -> value map (`a{sv}` / `GetAll` result).
pub type PropMap = BTreeMap<String, PropValue>;

impl PropValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            PropValue::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            PropValue::Bool(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            PropValue::Int(v) => Some(*v),
            PropValue::UInt(v) => i64::try_from(*v).ok(),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            PropValue::UInt(v) => Some(*v),
            PropValue::Int(v) => u64::try_from(*v).ok(),
            _ => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        self.as_i64().and_then(|v| i32::try_from(v).ok())
    }

    pub fn as_u32(&self) -> Option<u32> {
        self.as_u64().and_then(|v| u32::try_from(v).ok())
    }

    pub fn as_i16(&self) -> Option<i16> {
        self.as_i64().and_then(|v| i16::try_from(v).ok())
    }

    pub fn as_u8(&self) -> Option<u8> {
        self.as_u64().and_then(|v| u8::try_from(v).ok())
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            PropValue::Double(v) => Some(*v),
            PropValue::Int(v) => Some(*v as f64),
            PropValue::UInt(v) => Some(*v as f64),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            PropValue::Bytes(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_str_list(&self) -> Option<Vec<String>> {
        match self {
            PropValue::StrList(v) => Some(v.clone()),
            PropValue::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(item.as_str()?.to_string());
                }
                Some(out)
            }
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&PropMap> {
        match self {
            PropValue::Map(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[PropValue]> {
        match self {
            PropValue::List(items) | PropValue::Structure(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_structure(&self) -> Option<&[PropValue]> {
        match self {
            PropValue::Structure(items) => Some(items),
            _ => None,
        }
    }
}

/// Converts a `zvariant::Value` into the owned representation.
pub fn from_value(value: &ZValue<'_>) -> PropValue {
    match value {
        ZValue::U8(v) => PropValue::UInt(u64::from(*v)),
        ZValue::Bool(v) => PropValue::Bool(*v),
        ZValue::I16(v) => PropValue::Int(i64::from(*v)),
        ZValue::U16(v) => PropValue::UInt(u64::from(*v)),
        ZValue::I32(v) => PropValue::Int(i64::from(*v)),
        ZValue::U32(v) => PropValue::UInt(u64::from(*v)),
        ZValue::I64(v) => PropValue::Int(*v),
        ZValue::U64(v) => PropValue::UInt(*v),
        ZValue::F64(v) => PropValue::Double(*v),
        ZValue::Str(v) => PropValue::String(v.to_string()),
        ZValue::Signature(v) => PropValue::String(v.to_string()),
        ZValue::ObjectPath(v) => PropValue::String(v.to_string()),
        ZValue::Value(inner) => from_value(inner),
        ZValue::Array(array) => {
            let element_sig = array.element_signature().to_string();
            if element_sig == "y" {
                let mut bytes = Vec::with_capacity(array.len());
                for item in array.inner() {
                    match from_value(item) {
                        PropValue::UInt(v) => bytes.push(v as u8),
                        PropValue::Int(v) => bytes.push(v as u8),
                        _ => {}
                    }
                }
                return PropValue::Bytes(bytes);
            }
            if element_sig == "s" || element_sig == "o" {
                let mut strings = Vec::with_capacity(array.len());
                for item in array.inner() {
                    if let PropValue::String(s) = from_value(item) {
                        strings.push(s);
                    }
                }
                return PropValue::StrList(strings);
            }
            PropValue::List(array.inner().iter().map(from_value).collect())
        }
        ZValue::Dict(dict) => {
            let mut map = BTreeMap::new();
            for (key, value) in dict.iter() {
                let key = match from_value(key) {
                    PropValue::String(s) => s,
                    PropValue::UInt(v) => v.to_string(),
                    PropValue::Int(v) => v.to_string(),
                    other => format!("{other:?}"),
                };
                map.insert(key, from_value(value));
            }
            PropValue::Map(map)
        }
        ZValue::Structure(structure) => {
            PropValue::Structure(structure.fields().iter().map(from_value).collect())
        }
        #[cfg(unix)]
        ZValue::Fd(_) => PropValue::Other("fd".into()),
        #[allow(unreachable_patterns)]
        other => PropValue::Other(other.to_string()),
    }
}

/// Converts an `OwnedValue` into the owned representation.
pub fn from_owned(value: &OwnedValue) -> PropValue {
    from_value(value)
}

/// Converts a [`PropValue`] back into a `zvariant::Value` for method calls.
///
/// Containers whose shape cannot be reconstructed (e.g. exotic types carried
/// in [`PropValue::Other`]) return `None`.
pub fn to_value(value: &PropValue) -> Option<ZValue<'static>> {
    match value {
        PropValue::String(v) => Some(ZValue::from(v.clone())),
        PropValue::Bool(v) => Some(ZValue::from(*v)),
        PropValue::Int(v) => Some(ZValue::from(*v)),
        PropValue::UInt(v) => Some(ZValue::from(*v)),
        PropValue::Double(v) => Some(ZValue::from(*v)),
        PropValue::Bytes(v) => {
            let mut array = zvariant::Array::new(&zvariant::Signature::from_bytes(b"y").ok()?);
            for byte in v {
                array.append(ZValue::from(*byte)).ok()?;
            }
            Some(ZValue::Array(array))
        }
        PropValue::StrList(items) => {
            let mut array = zvariant::Array::new(&zvariant::Signature::from_bytes(b"s").ok()?);
            for item in items {
                array.append(ZValue::from(item.clone())).ok()?;
            }
            Some(ZValue::Array(array))
        }
        PropValue::List(items) => {
            let mut array = zvariant::Array::new(&zvariant::Signature::from_bytes(b"v").ok()?);
            for item in items {
                array.append(ZValue::Value(Box::new(to_value(item)?))).ok()?;
            }
            Some(ZValue::Array(array))
        }
        PropValue::Map(map) => {
            let mut dict = zvariant::Dict::new(
                &zvariant::Signature::from_bytes(b"s").ok()?,
                &zvariant::Signature::from_bytes(b"v").ok()?,
            );
            for (key, value) in map {
                dict.append(
                    ZValue::from(key.clone()),
                    ZValue::Value(Box::new(to_value(value)?)),
                )
                .ok()?;
            }
            Some(ZValue::Dict(dict))
        }
        PropValue::Structure(fields) => {
            let mut builder = zvariant::StructureBuilder::new();
            for field in fields {
                builder.push_value(to_value(field)?);
            }
            Some(ZValue::Structure(builder.build().ok()?))
        }
        PropValue::Other(_) => None,
    }
}

/// Converts a `GetAll` reply (`HashMap<String, OwnedValue>` or `a{sv}` map).
pub fn prop_map_from_owned<'a>(
    values: impl IntoIterator<Item = (&'a String, &'a OwnedValue)>,
) -> PropMap {
    values.into_iter().map(|(k, v)| (k.clone(), from_owned(v))).collect()
}

/// Converts a `HashMap<String, OwnedValue>` into a [`PropMap`].
pub fn prop_map_from_hash_map(values: HashMap<String, OwnedValue>) -> PropMap {
    values.into_iter().map(|(k, v)| (k, from_owned(&v))).collect()
}

/// Looks up a key in a [`PropMap`].
pub fn get<'a>(map: &'a PropMap, key: &str) -> Option<&'a PropValue> {
    map.get(key)
}

pub fn get_str<'a>(map: &'a PropMap, key: &str) -> Option<&'a str> {
    map.get(key).and_then(PropValue::as_str)
}

pub fn get_string(map: &PropMap, key: &str) -> Option<String> {
    get_str(map, key).map(str::to_string)
}

pub fn get_bool(map: &PropMap, key: &str) -> Option<bool> {
    map.get(key).and_then(PropValue::as_bool)
}

pub fn get_u32(map: &PropMap, key: &str) -> Option<u32> {
    map.get(key).and_then(PropValue::as_u32)
}

pub fn get_u64(map: &PropMap, key: &str) -> Option<u64> {
    map.get(key).and_then(PropValue::as_u64)
}

pub fn get_i32(map: &PropMap, key: &str) -> Option<i32> {
    map.get(key).and_then(PropValue::as_i32)
}

pub fn get_i64(map: &PropMap, key: &str) -> Option<i64> {
    map.get(key).and_then(PropValue::as_i64)
}

pub fn get_f64(map: &PropMap, key: &str) -> Option<f64> {
    map.get(key).and_then(PropValue::as_f64)
}

pub fn get_bytes<'a>(map: &'a PropMap, key: &str) -> Option<&'a [u8]> {
    map.get(key).and_then(PropValue::as_bytes)
}

pub fn get_str_list(map: &PropMap, key: &str) -> Option<Vec<String>> {
    map.get(key).and_then(PropValue::as_str_list)
}

pub fn get_map<'a>(map: &'a PropMap, key: &str) -> Option<&'a PropMap> {
    map.get(key).and_then(PropValue::as_map)
}

pub fn get_structure<'a>(map: &'a PropMap, key: &str) -> Option<&'a [PropValue]> {
    map.get(key).and_then(PropValue::as_structure)
}

/// Merges `changed` properties into `target` (used for `PropertiesChanged`).
pub fn merge_props(target: &mut PropMap, changed: &PropMap) {
    for (key, value) in changed {
        target.insert(key.clone(), value.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_basic_and_nested_zvariant_values() {
        assert_eq!(from_value(&ZValue::from("hello")), PropValue::String("hello".into()));
        assert_eq!(from_value(&ZValue::from(true)), PropValue::Bool(true));
        assert_eq!(from_value(&ZValue::from(42u32)), PropValue::UInt(42));
        assert_eq!(from_value(&ZValue::from(-7i32)), PropValue::Int(-7));
        assert_eq!(from_value(&ZValue::from(1.5f64)), PropValue::Double(1.5));

        let bytes = from_value(&ZValue::from(vec![1u8, 2, 3]));
        assert_eq!(bytes, PropValue::Bytes(vec![1, 2, 3]));
        assert_eq!(bytes.as_bytes(), Some(&[1u8, 2, 3][..]));

        let strs = from_value(&ZValue::from(vec!["a".to_string(), "b".to_string()]));
        assert_eq!(strs, PropValue::StrList(vec!["a".into(), "b".into()]));
        assert_eq!(strs.as_str_list(), Some(vec!["a".to_string(), "b".to_string()]));

        // a{sv}
        let mut dict = zvariant::Dict::new(
            &zvariant::Signature::from_bytes(b"s").unwrap(),
            &zvariant::Signature::from_bytes(b"v").unwrap(),
        );
        dict.append(ZValue::from("Title"), ZValue::Value(Box::new(ZValue::from("App"))))
            .unwrap();
        dict.append(ZValue::from("Visible"), ZValue::Value(Box::new(ZValue::from(true))))
            .unwrap();
        let value = from_value(&ZValue::Dict(dict));
        let map = value.as_map().unwrap();
        assert_eq!(get_string(map, "Title").as_deref(), Some("App"));
        assert_eq!(get_bool(map, "Visible"), Some(true));
    }

    #[test]
    fn structures_and_unwrapped_variants() {
        let mut builder = zvariant::StructureBuilder::new();
        builder.push_field(7i32);
        builder.push_field("label");
        let structure = from_value(&ZValue::Structure(builder.build().unwrap()));
        assert_eq!(structure.as_structure().unwrap().len(), 2);
        assert_eq!(structure.as_structure().unwrap()[1].as_str(), Some("label"));

        let wrapped = ZValue::Value(Box::new(ZValue::from("inner")));
        assert_eq!(from_value(&wrapped), PropValue::String("inner".into()));
    }

    #[test]
    fn numeric_accessors_and_prop_map_helpers() {
        let mut map = PropMap::new();
        map.insert("n".into(), PropValue::UInt(9));
        map.insert("neg".into(), PropValue::Int(-1));
        map.insert("f".into(), PropValue::Double(2.5));
        map.insert("s".into(), PropValue::String("x".into()));
        map.insert("list".into(), PropValue::StrList(vec!["a".into()]));
        assert_eq!(get_u32(&map, "n"), Some(9));
        assert_eq!(get_i64(&map, "neg"), Some(-1));
        assert_eq!(get_f64(&map, "f"), Some(2.5));
        assert_eq!(get_str(&map, "s"), Some("x"));
        assert_eq!(get_str_list(&map, "list"), Some(vec!["a".into()]));
        assert_eq!(get_str(&map, "missing"), None);

        let mut changed = PropMap::new();
        changed.insert("s".into(), PropValue::String("y".into()));
        merge_props(&mut map, &changed);
        assert_eq!(get_str(&map, "s"), Some("y"));
    }
}
