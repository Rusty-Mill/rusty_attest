//! Self-describing refusals: a code, the offending field and a fix.

use rusty_serde::Value;

use super::json::obj;

/// Why a request was not carried out. Nothing was written.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    /// Stable machine-readable code, such as `unknown_predicate`.
    pub code: &'static str,
    /// Path of the offending field, such as `batch[1].predicate`; empty when
    /// the error is not about a field.
    pub field: String,
    /// What is wrong and how to fix it.
    pub message: String,
    /// A complete valid request to copy from. Filled per operation when unset.
    pub example: Option<Value>,
    /// Existing names close to the one given.
    pub near_matches: Vec<String>,
}

impl Refusal {
    /// A refusal with no example or near matches yet.
    pub fn new(code: &'static str, field: impl Into<String>, message: impl Into<String>) -> Self {
        Refusal {
            code,
            field: field.into(),
            message: message.into(),
            example: None,
            near_matches: Vec::new(),
        }
    }

    /// Sets the example request.
    pub fn with_example(mut self, example: Value) -> Self {
        self.example = Some(example);
        self
    }

    /// Sets the near matches.
    pub fn with_near(mut self, near: Vec<String>) -> Self {
        self.near_matches = near;
        self
    }

    /// The `error` object of a refusal response.
    pub fn to_value(&self) -> Value {
        let mut out = obj([
            ("code", self.code.into()),
            (
                "field",
                if self.field.is_empty() {
                    Value::Null
                } else {
                    self.field.as_str().into()
                },
            ),
            ("message", self.message.as_str().into()),
            ("example", self.example.clone().into()),
        ]);
        if !self.near_matches.is_empty() {
            out.insert("near_matches", self.near_matches.clone());
        }
        out
    }
}
