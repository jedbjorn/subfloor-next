//! serde_json::Value normally keeps the last value when a key is repeated.
//! Reject ambiguity at every level before projecting any GitHub facts.
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::fmt;

pub(crate) fn parse(bytes: &[u8], keys: Option<&mut Vec<String>>) -> serde_json::Result<Value> {
    let mut input = serde_json::Deserializer::from_slice(bytes);
    let value = Json { depth: 0, keys }.deserialize(&mut input)?;
    input.end()?;
    Ok(value)
}

struct Json<'a> {
    depth: u8,
    // Preserve key order in npm files. In particular, changing the order
    // of conditional exports can change which code is executed.
    keys: Option<&'a mut Vec<String>>,
}

impl<'de> DeserializeSeed<'de> for Json<'_> {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, input: D) -> Result<Value, D::Error> {
        if self.depth > 48 {
            return Err(D::Error::custom("JSON nesting limit exceeded"));
        }
        input.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Json<'_> {
    type Value = Value;
    fn expecting(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt.write_str("unambiguous JSON")
    }
    fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<Value, A::Error> {
        let mut result = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if result.contains_key(&key) {
                return Err(A::Error::custom("Duplicate JSON key"));
            }
            if let Some(keys) = self.keys.as_mut() {
                keys.push(key.clone());
            }
            let value = map.next_value_seed(Json {
                depth: self.depth + 1,
                keys: self.keys.as_deref_mut(),
            })?;
            result.insert(key, value);
        }
        Ok(Value::Object(result))
    }
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = seq.next_element_seed(Json {
            depth: self.depth + 1,
            keys: self.keys.as_deref_mut(),
        })? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }
    fn visit_str<E: Error>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_bool<E: Error>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_i64<E: Error>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_u64<E: Error>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_f64<E: Error>(self, value: f64) -> Result<Value, E> {
        if self.keys.is_some() {
            return Err(E::custom("Only integer metadata is supported"));
        }
        Ok(value.into())
    }
}
