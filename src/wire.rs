//! TYTX Bag transport. The registered X extension carries an ordered table of
//! nodes; parent paths are arrays of literal labels even when a label has dots.
mod classes;
mod json;
use crate::resolver::Resolver;
use crate::{Attrs, Bag, BagNode, Value};
pub use classes::{BagClass, BagTypes};
use indexmap::IndexMap;
use serde_json::{json, Map, Value as Json};
use std::collections::HashMap;

type Result<T> = std::result::Result<T, String>;

fn quote_text(s: &str) -> String {
    if s.contains("::") {
        format!("{s}::T")
    } else {
        s.to_owned()
    }
}
fn text(s: &Json) -> Result<String> {
    let s = s.as_str().ok_or("expected a TYTX text field")?;
    Ok(s.strip_suffix("::T").unwrap_or(s).to_owned())
}

struct Encoder {
    rows: Vec<Json>,
    paths: Option<Map<String, Json>>,
    typed: bool,
    quote_literals: bool,
}
impl Encoder {
    fn scalar_json(v: &Json) -> Json {
        match v {
            Json::Array(a) => Json::Array(a.iter().map(Self::scalar_json).collect()),
            Json::Object(m) => Json::Object(
                m.iter()
                    .map(|(k, v)| (k.clone(), Self::scalar_json(v)))
                    .collect(),
            ),
            Json::String(s) => Json::String(quote_text(s)),
            other => other.clone(),
        }
    }
    fn value(&mut self, v: &Value) -> Result<Json> {
        Ok(match v {
            Value::Scalar(v) if self.quote_literals => Self::scalar_json(v),
            Value::Scalar(v) => v.clone(),
            Value::List(items) => {
                Json::Array(items.iter().map(|v| self.value(v)).collect::<Result<_>>()?)
            }
            Value::Object(attrs) => self.attrs(attrs)?,
            Value::Bag(b) => {
                self.typed = true;
                Json::String(b.to_tytx()?)
            }
            Value::Typed { text, dtype } => {
                if !matches!(
                    dtype.as_str(),
                    "N" | "D" | "DH" | "DHZ" | "H" | "L" | "R" | "B" | "QS" | "RAW"
                ) {
                    return Err(format!("unsupported TYTX scalar type {dtype}"));
                }
                self.typed = true;
                Json::String(format!("{text}::{dtype}"))
            }
            Value::Resolver(r) => Json::String(r.to_wire_string()?),
        })
    }
    fn attrs(&mut self, attrs: &Attrs) -> Result<Json> {
        let items = attrs.iter().map(|(k, v)| Ok((k.clone(), self.value(v)?)));
        Ok(Json::Object(items.collect::<Result<_>>()?))
    }
    fn visit(
        &mut self,
        bag: &Bag,
        path: &mut Vec<String>,
        parent_ref: Option<usize>,
    ) -> Result<()> {
        if path.len() > 128 {
            return Err("TYTX Bag nesting exceeds 128".into());
        }
        for node in &bag.nodes {
            if node.attrs.contains_key("__cls") {
                return Err("reserved Bag attribute __cls".into());
            }
            let parent = if self.paths.is_some() {
                json!(parent_ref)
            } else {
                json!(path)
            };
            let mut attrs = self.attrs(&node.attrs)?;
            let branch = node.value.as_bag().filter(|_| node.resolver.is_none());
            let value = match (&node.resolver, &node.value) {
                (Some(resolver), _) => Json::String(resolver.to_wire_string()?),
                (None, Value::Bag(b)) => {
                    if let Some(name) = b.wire_class.marker(Some(&bag.wire_class)) {
                        attrs["__cls"] = json!(name);
                    }
                    json!(format!("::{}", b.wire_class.suffix()))
                }
                (None, Value::Scalar(Json::Null)) => json!("::NN"),
                (None, value) => self.value(value)?,
            };
            let label = quote_text(&node.label);
            let tag = node.node_tag.as_deref().map(quote_text);
            self.rows.push(json!([parent, label, tag, value, attrs]));
            if let Some(branch) = branch {
                path.push(label);
                let code = self.paths.as_mut().map(|paths| {
                    let code = paths.len();
                    paths.insert(code.to_string(), json!(path));
                    code
                });
                self.visit(branch, path, code)?;
                path.pop();
            }
        }
        Ok(())
    }
}

impl Value {
    /// Encode one field of a TYTX JSON envelope using the Bag wire codec.
    pub fn to_wire_value(&self) -> Result<Json> {
        Encoder {
            rows: Vec::new(),
            paths: None,
            typed: false,
            quote_literals: true,
        }
        .value(self)
    }

    /// Decode one field from a parsed TYTX JSON envelope.
    pub fn from_wire_value(value: &Json) -> Result<Self> {
        decode_value(value, 0, false, &BagTypes::default())
    }
}

pub(crate) fn decode_scalar(s: &str) -> Result<Value> {
    decode_value(&Json::String(s.to_owned()), 0, false, &BagTypes::default())
}
fn decode_value(v: &Json, depth: usize, resolver_slot: bool, types: &BagTypes) -> Result<Value> {
    if depth > 128 {
        return Err("TYTX value nesting exceeds 128".into());
    }
    Ok(match v {
        Json::String(s) if resolver_slot && s.starts_with("::RSLV:") => {
            Value::Resolver(Resolver::from_wire_string(s)?)
        }
        Json::String(s) => match s.rsplit_once("::") {
            Some((s, "T")) => Value::Scalar(json!(s)),
            Some((_, "NN")) => Value::Scalar(Json::Null),
            Some((s, "B")) => Value::Scalar(json!(s.eq_ignore_ascii_case("true"))),
            Some((s, "L")) => {
                if let Ok(n) = s.parse::<i64>() {
                    Value::Scalar(json!(n))
                } else if let Ok(n) = s.parse::<u64>() {
                    Value::Scalar(json!(n))
                } else if s
                    .trim_start_matches(['+', '-'])
                    .chars()
                    .all(|c| c.is_ascii_digit())
                    && s.chars().any(|c| c.is_ascii_digit())
                {
                    Value::Typed {
                        text: s.into(),
                        dtype: "L".into(),
                    }
                } else {
                    return Err("invalid integer".into());
                }
            }
            Some((s, "R")) => Value::Scalar(Json::Number(
                serde_json::Number::from_f64(s.parse::<f64>().map_err(|_| "invalid real number")?)
                    .ok_or("nonfinite real number")?,
            )),
            Some((_, suffix)) if types.contains(suffix) => {
                Value::Bag(decode_bag(s, depth + 1, types)?)
            }
            Some((text, dtype @ ("N" | "D" | "DH" | "DHZ" | "H" | "QS" | "RAW"))) => Value::Typed {
                text: text.into(),
                dtype: dtype.into(),
            },
            _ => Value::Scalar(json!(s)),
        },
        Json::Array(a) => Value::List(
            a.iter()
                .map(|v| decode_value(v, depth + 1, false, types))
                .collect::<Result<_>>()?,
        ),
        Json::Object(m) => Value::Object(decode_attrs(m, depth + 1, false, types)?),
        other => Value::Scalar(other.clone()),
    })
}

fn decode_attrs(
    map: &Map<String, Json>,
    depth: usize,
    resolver_slot: bool,
    types: &BagTypes,
) -> Result<Attrs> {
    map.iter()
        .map(|(k, v)| Ok((k.clone(), decode_value(v, depth, resolver_slot, types)?)))
        .collect()
}

fn path(v: &Json) -> Result<Vec<String>> {
    match v {
        Json::Null => Ok(Vec::new()),
        Json::String(s) if s.is_empty() => Ok(Vec::new()),
        Json::String(_) => Ok(text(v)?.split('.').map(str::to_owned).collect()),
        Json::Array(a) => a.iter().map(text).collect(),
        _ => Err("expected a TYTX parent path".into()),
    }
}

fn decode_bag(input: &str, depth: usize, types: &BagTypes) -> Result<Bag> {
    if depth > 128 {
        return Err("TYTX Bag nesting exceeds 128".into());
    }
    let (payload, suffix) = input
        .rsplit_once("::")
        .ok_or("expected a TYTX Bag suffix")?;
    if payload.is_empty() {
        return types.bag(suffix, None);
    }
    let parsed: Json = serde_json::from_str(payload.strip_suffix("::JS").unwrap_or(payload))
        .map_err(|e| e.to_string())?;
    fn cls(marker: Option<&Json>) -> Result<Option<&str>> {
        marker
            .map(|m| m.as_str().ok_or_else(|| "expected a Bag class name".into()))
            .transpose()
    }
    let root_class = types.class(suffix, cls(parsed.get("__cls"))?, None)?;
    let rows = parsed["rows"].as_array().ok_or("expected Bag rows")?;
    let paths = parsed
        .get("paths")
        .map(|p| p.as_object().ok_or("invalid TYTX path registry"))
        .transpose()?;
    // Python retains the last node at the first occurrence's position. Parent
    // paths reference branch identities, including branches detached by a later
    // replacement. Assemble the surviving tree after all rows have arrived.
    let mut branch_ids = HashMap::from([(Vec::<String>::new(), 0usize)]);
    let mut slots = vec![IndexMap::<String, (BagNode, Option<usize>)>::new()];
    let mut classes = vec![root_class];
    for row in rows {
        let [parent, label, tag, raw, attrs] =
            row.as_array().ok_or("expected a TYTX row")?.as_slice()
        else {
            return Err("expected five fields in TYTX row".into());
        };
        let mut labels = match paths {
            Some(registry) if !parent.is_null() => {
                let code = parent
                    .as_u64()
                    .ok_or("invalid compact parent reference")?
                    .to_string();
                path(registry.get(&code).ok_or("unknown compact parent")?)?
            }
            _ => path(parent)?,
        };
        if labels.len() + depth > 128 {
            return Err("TYTX parent path exceeds depth limit".into());
        }
        let parent_id = *branch_ids
            .get(&labels)
            .ok_or("missing TYTX parent branch")?;
        let label = text(label)?;
        let attrs = attrs.as_object().ok_or("expected a TYTX attribute map")?;
        let value = decode_value(raw, depth + 1, true, types)?;
        let mut node = BagNode::new(label.clone(), value);
        node.attrs = attrs
            .iter()
            .filter(|(k, _)| k.as_str() != "__cls")
            .map(|(k, v)| Ok((k.clone(), decode_value(v, depth + 1, true, types)?)))
            .collect::<Result<Attrs>>()?;
        node.node_tag = if tag.is_null() {
            None
        } else {
            Some(text(tag)?)
        };
        let child_id = if let Value::Bag(child) = &node.value {
            let class = types.class(
                child.wire_class.suffix(),
                cls(attrs.get("__cls"))?,
                Some(&classes[parent_id]),
            )?;
            classes.push(class);
            let id = slots.len();
            labels.push(label.clone());
            branch_ids.insert(labels, id);
            slots.push(IndexMap::new());
            Some(id)
        } else {
            if attrs.contains_key("__cls") {
                return Err("reserved Bag class on a scalar".into());
            }
            None
        };
        slots[parent_id].insert(label, (node, child_id));
    }
    let mut bags: Vec<Bag> = classes
        .into_iter()
        .map(|wire_class| Bag {
            wire_class,
            ..Bag::default()
        })
        .collect();
    for (id, nodes) in slots.into_iter().enumerate().rev() {
        for (mut node, child) in nodes.into_values() {
            if let Some(child) = child {
                node.value = Value::Bag(std::mem::take(&mut bags[child]));
            }
            bags[id].nodes.push(node);
        }
    }
    Ok(std::mem::take(&mut bags[0]))
}

impl Bag {
    pub fn wire_class(&self) -> &BagClass {
        &self.wire_class
    }
    pub fn to_tytx(&self) -> Result<String> {
        self.encode_tytx(false)
    }
    pub fn to_tytx_compact(&self) -> Result<String> {
        self.encode_tytx(true)
    }
    fn encode_tytx(&self, compact: bool) -> Result<String> {
        let mut encoder = Encoder {
            rows: vec![],
            paths: compact.then(Map::new),
            typed: false,
            quote_literals: true,
        };
        encoder.visit(self, &mut vec![], None)?;
        let mut payload = json!({"rows":encoder.rows});
        if let Some(paths) = encoder.paths {
            payload["paths"] = Json::Object(paths);
        }
        if let Some(marker) = self.wire_class.marker(None) {
            payload["__cls"] = json!(marker);
        }
        Ok(format!(
            "{payload}{}::{}",
            if encoder.typed { "::JS" } else { "" },
            self.wire_class.suffix()
        ))
    }
    pub fn from_tytx(text: &str) -> Result<Self> {
        Self::from_tytx_with_options(text, true)
    }
    /// The recursion option applies only to a generic dictionary or list. A
    /// registered Bag payload already distinguishes branches from plain values.
    pub fn from_tytx_with_options(text: &str, recursive: bool) -> Result<Self> {
        BagTypes::default().from_tytx(text, recursive)
    }

    /// TYTX's MessagePack transport encodes a Bag as extension type 4. The
    /// extension body is UTF-8 "X:" followed by the same registered payload.
    pub fn to_tytx_msgpack(&self, compact: bool) -> Result<Vec<u8>> {
        let json = self.encode_tytx(compact)?;
        let (payload, suffix) = json.rsplit_once("::").unwrap();
        let size = u32::try_from(payload.len() + 1 + suffix.len())
            .map_err(|_| "TYTX envelope exceeds 4 GiB")?;
        let mut bytes = match size {
            1 => vec![0xd4],
            2 => vec![0xd5],
            4 => vec![0xd6],
            8 => vec![0xd7],
            16 => vec![0xd8],
            n if n <= 255 => vec![0xc7, n as u8],
            n if n <= 65535 => {
                let mut v = vec![0xc8];
                v.extend((n as u16).to_be_bytes());
                v
            }
            n => {
                let mut v = vec![0xc9];
                v.extend(n.to_be_bytes());
                v
            }
        };
        bytes.push(4);
        bytes.extend(suffix.bytes());
        bytes.push(b':');
        bytes.extend(payload.bytes());
        Ok(bytes)
    }
    pub fn from_tytx_msgpack(bytes: &[u8]) -> Result<Self> {
        BagTypes::default().from_tytx_msgpack(bytes)
    }
}
impl BagTypes {
    pub fn from_tytx(&self, text: &str, recursive: bool) -> Result<Bag> {
        if text
            .rsplit_once("::")
            .is_some_and(|(_, s)| self.contains(s))
        {
            return decode_bag(text, 0, self);
        }
        let data: Json = serde_json::from_str(text.strip_suffix("::JS").unwrap_or(text))
            .map_err(|e| e.to_string())?;
        if !data.is_object() && !data.is_array() {
            return Err("expected a dictionary, list or registered Bag".into());
        }
        Bag::from_value(decode_value(&data, 0, false, self)?, recursive).map_err(|e| e.to_string())
    }

    pub fn from_tytx_msgpack(&self, bytes: &[u8]) -> Result<Bag> {
        let (&marker, rest) = bytes.split_first().ok_or("empty MessagePack input")?;
        let (size, body) = match marker {
            0xd4..=0xd8 => (1usize << (marker - 0xd4), rest),
            0xc7..=0xc9 => {
                let width = 1usize << (marker - 0xc7);
                let (header, body) = rest
                    .split_at_checked(width)
                    .ok_or("truncated MessagePack header")?;
                let size = header.iter().fold(0usize, |n, b| (n << 8) + *b as usize);
                (size, body)
            }
            _ => return Err("expected a MessagePack extension".into()),
        };
        let (&tag, payload) = body
            .split_first()
            .ok_or("missing MessagePack extension type")?;
        if tag != 4 || size != payload.len() {
            return Err("invalid MessagePack Bag extension".into());
        }
        let text = std::str::from_utf8(payload).map_err(|e| e.to_string())?;
        let (suffix, payload) = text.split_once(':').ok_or("expected a TYTX Bag payload")?;
        decode_bag(&format!("{payload}::{suffix}"), 0, self)
    }
}
