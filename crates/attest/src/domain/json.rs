//! Helpers over `rusty_serde::Value`: building, canonical form, hashing and
//! a field reader that names the exact path of whatever it refuses.

use rusty_serde::Value;
use rusty_sha2::{Hash, Sha256};

use super::refusal::Refusal;
use super::time::{self, Timestamp};

/// Builds a JSON object with keys in the given order.
pub fn obj<const N: usize>(fields: [(&str, Value); N]) -> Value {
    Value::Map(
        fields
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

/// Serialises a value to compact JSON.
pub fn to_json(value: &Value) -> String {
    // Serialising a `Value` to a string cannot fail: every variant has a JSON
    // form and non-finite floats are written as null.
    rusty_serde::json::to_string(value).unwrap_or_default()
}

/// Sorts object keys recursively and turns integral floats into integers,
/// so equal values have equal bytes.
pub fn canonical(value: &Value) -> Value {
    match value {
        Value::Map(entries) => {
            let mut sorted: Vec<(String, Value)> = entries
                .iter()
                .map(|(k, v)| (k.clone(), canonical(v)))
                .collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            sorted.dedup_by(|a, b| a.0 == b.0);
            Value::Map(sorted)
        }
        Value::Seq(items) => Value::Seq(items.iter().map(canonical).collect()),
        Value::Float(f) => canonical_float(*f),
        Value::Int(i) if *i >= 0 => Value::UInt(*i as u64),
        other => other.clone(),
    }
}

fn canonical_float(f: f64) -> Value {
    // Bounds are exact powers of two: 2^64 and -2^63.
    if f.fract() != 0.0
        || !(-9_223_372_036_854_775_808.0..18_446_744_073_709_551_616.0).contains(&f)
    {
        return Value::Float(f);
    }
    if f >= 0.0 {
        Value::UInt(f as u64) // -0.0 lands here and becomes 0
    } else {
        Value::Int(f as i64)
    }
}

/// Lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of the canonical JSON of a value, as hex.
pub fn digest(value: &Value) -> String {
    hex(Sha256::digest(to_json(&canonical(value)).as_bytes()).as_ref())
}

/// Reads the fields of one JSON object, recording which were used so that
/// unknown fields can be refused.
pub struct Fields<'a> {
    path: String,
    entries: &'a [(String, Value)],
    used: Vec<&'static str>,
}

impl<'a> Fields<'a> {
    /// Fails unless `value` is an object.
    pub fn new(value: &'a Value, path: &str) -> Result<Self, Refusal> {
        match value {
            Value::Map(entries) => Ok(Fields {
                path: path.to_string(),
                entries,
                used: Vec::new(),
            }),
            _ => Err(Refusal::new("bad_type", path, "expected a JSON object")),
        }
    }

    /// Path of a field of this object.
    pub fn path(&self, name: &str) -> String {
        if self.path.is_empty() {
            name.to_string()
        } else {
            format!("{}.{name}", self.path)
        }
    }

    /// The field's value; null counts as absent.
    pub fn get(&mut self, name: &'static str) -> Option<&'a Value> {
        self.used.push(name);
        let entries: &'a [(String, Value)] = self.entries;
        entries
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
            .filter(|v| !v.is_null())
    }

    /// A required field of any type.
    pub fn need(&mut self, name: &'static str) -> Result<&'a Value, Refusal> {
        let path = self.path(name);
        self.get(name)
            .ok_or_else(|| Refusal::new("missing_field", path, format!("`{name}` is required")))
    }

    /// A required non-empty string.
    pub fn string(&mut self, name: &'static str) -> Result<String, Refusal> {
        let value = self.need(name)?;
        self.as_string(name, value)
    }

    /// An optional string.
    pub fn opt_string(&mut self, name: &'static str) -> Result<Option<String>, Refusal> {
        match self.get(name) {
            None => Ok(None),
            Some(value) => self.as_string(name, value).map(Some),
        }
    }

    fn as_string(&self, name: &str, value: &Value) -> Result<String, Refusal> {
        match value.as_str() {
            Some(s) if !s.is_empty() => Ok(s.to_string()),
            Some(_) => Err(Refusal::new(
                "bad_value",
                self.path(name),
                "must not be empty",
            )),
            None => Err(Refusal::new(
                "bad_type",
                self.path(name),
                "expected a string",
            )),
        }
    }

    /// An optional list of non-empty strings; absent means empty.
    pub fn strings(&mut self, name: &'static str) -> Result<Vec<String>, Refusal> {
        let Some(value) = self.get(name) else {
            return Ok(Vec::new());
        };
        let items = value.as_seq().ok_or_else(|| {
            Refusal::new("bad_type", self.path(name), "expected a list of strings")
        })?;
        items
            .iter()
            .enumerate()
            .map(|(i, item)| self.as_string(&format!("{name}[{i}]"), item))
            .collect()
    }

    /// An optional time; absent means none.
    pub fn opt_time(&mut self, name: &'static str) -> Result<Option<Timestamp>, Refusal> {
        let Some(value) = self.get(name) else {
            return Ok(None);
        };
        parse_time(value, &self.path(name)).map(Some)
    }

    /// An optional boolean; absent means false.
    pub fn flag(&mut self, name: &'static str) -> Result<bool, Refusal> {
        match self.get(name) {
            None => Ok(false),
            Some(value) => value
                .as_bool()
                .ok_or_else(|| Refusal::new("bad_type", self.path(name), "expected true or false")),
        }
    }

    /// An optional non-negative integer.
    pub fn opt_u64(&mut self, name: &'static str) -> Result<Option<u64>, Refusal> {
        match self.get(name) {
            None => Ok(None),
            Some(value) => value.as_u64().map(Some).ok_or_else(|| {
                Refusal::new(
                    "bad_type",
                    self.path(name),
                    "expected a non-negative integer",
                )
            }),
        }
    }

    /// An optional object, returned as its entries.
    pub fn opt_map(&mut self, name: &'static str) -> Result<Vec<(String, Value)>, Refusal> {
        match self.get(name) {
            None => Ok(Vec::new()),
            Some(Value::Map(entries)) => Ok(entries.clone()),
            Some(_) => Err(Refusal::new(
                "bad_type",
                self.path(name),
                "expected a JSON object",
            )),
        }
    }

    /// Refuses any field that was not read.
    pub fn finish(self) -> Result<(), Refusal> {
        let unknown = self
            .entries
            .iter()
            .find(|(k, _)| !self.used.contains(&k.as_str()));
        match unknown {
            None => Ok(()),
            Some((k, _)) => Err(Refusal::new(
                "unknown_field",
                self.path(k),
                format!(
                    "unknown field; known fields here are: {}",
                    self.used.join(", ")
                ),
            )),
        }
    }
}

/// Parses a time value, refusing with the accepted form.
pub fn parse_time(value: &Value, path: &str) -> Result<Timestamp, Refusal> {
    value.as_str().and_then(Timestamp::parse).ok_or_else(|| {
        Refusal::new(
            "bad_time",
            path,
            format!(
                "expected an RFC 3339 time with Z or an offset, such as \"{}\"",
                time::EXAMPLE
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Value {
        rusty_serde::json::from_str(text).unwrap()
    }

    #[test]
    fn canonical_sorts_keys_and_numbers() {
        let a = canonical(&parse(r#"{"b":2.0,"a":{"y":-1,"x":[3.5]}}"#));
        let b = canonical(&parse(r#"{"a":{"x":[3.5],"y":-1.0},"b":2}"#));
        assert_eq!(a, b);
        assert_eq!(to_json(&a), r#"{"a":{"x":[3.5],"y":-1},"b":2}"#);
        assert_eq!(digest(&a), digest(&b));
    }

    #[test]
    fn fields_name_the_path() {
        let v = parse(r#"{"a":"x","b":1,"c":""}"#);
        let mut f = Fields::new(&v, "batch[0]").unwrap();
        assert_eq!(f.string("a").unwrap(), "x");
        assert_eq!(f.string("b").unwrap_err().field, "batch[0].b");
        assert_eq!(f.string("c").unwrap_err().code, "bad_value");
        assert_eq!(f.string("d").unwrap_err().code, "missing_field");
        let v = parse(r#"{"a":"x","zz":1}"#);
        let mut f = Fields::new(&v, "").unwrap();
        f.string("a").unwrap();
        let err = f.finish().unwrap_err();
        assert_eq!((err.code, err.field.as_str()), ("unknown_field", "zz"));
    }
}
