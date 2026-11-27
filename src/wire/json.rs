//! Node-record JSON export. In both references the current `from_json`
//! reads serialized dictionaries/lists as data, even if they have node-shaped
//! fields. TYTX is the bidirectional Bag encoding.
use super::{Encoder, Result};
use crate::{Bag, Value};
use serde_json::{json, Value as Json};
use std::fmt::Write;

fn records(bag: &Bag, encoder: &mut Encoder) -> Result<Json> {
    let mut rows = Vec::with_capacity(bag.len());
    for node in bag.nodes() {
        let value = match &node.value {
            Value::Bag(child) => records(child, encoder)?,
            other => encoder.value(other)?,
        };
        let mut row =
            json!({"label":node.label, "value":value, "attr":encoder.attrs(&node.attrs)?});
        if let Some(resolver) = &node.resolver {
            row["resolver"] = json!(resolver.to_wire_string()?);
        }
        if let Some(tag) = &node.node_tag {
            row["tag"] = json!(tag);
        }
        rows.push(row);
    }
    Ok(Json::Array(rows))
}

// Match the spaces and ASCII escaping of Python json.dumps for the untyped
// export. Delegate string quoting and scalar serialization to serde_json.
fn plain_json(value: &Json, output: &mut String) {
    match value {
        Json::Array(items) => {
            output.push('[');
            for (index, v) in items.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                plain_json(v, output);
            }
            output.push(']');
        }
        Json::Object(fields) => {
            output.push('{');
            for (index, (k, v)) in fields.iter().enumerate() {
                if index > 0 {
                    output.push_str(", ");
                }
                plain_json(&Json::String(k.clone()), output);
                output.push_str(": ");
                plain_json(v, output);
            }
            output.push('}');
        }
        _ => {
            for c in value.to_string().chars() {
                if c.is_ascii() {
                    output.push(c);
                } else {
                    for unit in c.encode_utf16(&mut [0; 2]) {
                        write!(output, "\\u{unit:04x}").unwrap();
                    }
                }
            }
        }
    }
}

impl Bag {
    /// Ordered JSON descriptions with typed leaves, like Python Bag.to_json().
    pub fn to_json(&self) -> Result<String> {
        self.node_records(true)
    }

    /// Python's plain JSON representation; rejects non-JSON native types.
    pub fn to_json_untyped(&self) -> Result<String> {
        self.node_records(false)
    }

    fn node_records(&self, typed: bool) -> Result<String> {
        let mut encoder = Encoder {
            rows: vec![],
            paths: None,
            typed: false,
            quote_literals: false,
        };
        let values = records(self, &mut encoder)?;
        if typed {
            return Ok(format!(
                "{values}{}",
                if encoder.typed { "::JS" } else { "" }
            ));
        }
        if encoder.typed {
            return Err("untyped JSON cannot represent this value".into());
        }
        let mut out = String::new();
        plain_json(&values, &mut out);
        Ok(out)
    }

    #[deprecated(
        note = "Use from_tytx for serialized input or from_value for native dictionaries/lists."
    )]
    pub fn from_json(text: &str) -> Result<Self> {
        Self::from_tytx(text)
    }
}
