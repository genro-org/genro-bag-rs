//! Python `BagSerializer` (bag/_serialize.py): to_tytx, to_tytxl and to_json.
//!
//! The registry is the first argument: Python reads the module-level
//! genro_tytx registry.
use super::*;
use crate::resolver_wire::{encode_attrs, encode_resolver};
use crate::subtype_wire::{get_cls_marker, get_inherited_class, get_subtype_name, CLS_ATTRIBUTE};
use crate::tytxl_wire::{encode_tytxl_line, META_KEY, TOTALROWS_KEY};
use genro_tytx::{
    to_tytx as tytx_encode, to_tytx_iter, Encoded, Registry, Transport, Value as TytxValue,
};
use std::collections::HashMap;
use std::fmt::Write;

type Result<T> = std::result::Result<T, String>;

/// One row of `node_flattener`: (parent, label, tag, value, attr).
type FlatRow = (Value, String, Option<String>, Value, Attrs);

impl Value {
    /// The genro-tytx value of this value, ready for `genro_tytx::to_tytx`.
    ///
    /// Python needs no conversion: a node value is a Python value already.
    /// A Bag becomes a genro-tytx custom value of the type registered for its
    /// suffix (Python finds it through the class ancestors). Its object is a
    /// copy of the Bag. A resolver inside a container cannot be encoded, as
    /// in Python.
    pub fn tytx_value(&self, registry: &Registry) -> Result<TytxValue> {
        Ok(match self {
            Value::Scalar(value) => value.clone(),
            Value::Bag(bag) => {
                let cls = get_inherited_class(registry, None, bag.wire_class().suffix())?;
                TytxValue::Custom(cls.cls(), Arc::new(bag.clone()))
            }
            Value::List(items) => TytxValue::List(
                items
                    .iter()
                    .map(|item| item.tytx_value(registry))
                    .collect::<Result<_>>()?,
            ),
            Value::Object(attrs) => TytxValue::Dict(
                attrs
                    .iter()
                    .map(|(k, v)| Ok((k.clone(), v.tytx_value(registry)?)))
                    .collect::<Result<_>>()?,
            ),
            Value::Resolver(_) => return Err("Type is not JSON serializable: Resolver".into()),
        })
    }
}

impl Bag {
    // ==================== to_tytx ====================

    /// Serialize a Bag to TYTX format.
    ///
    /// Converts the entire Bag hierarchy into a flat list of row tuples,
    /// then encodes it using TYTX which preserves the value types (Decimal,
    /// date, datetime, time) in the wire format.
    ///
    /// Resolvers travel as `::RSLV:` marked strings, in the value slot
    /// for a node's own resolver, in place of the attribute value for one
    /// held in an attribute.
    ///
    /// transport: Transport::Json gives a str (.bag.json), Transport::Msgpack
    /// gives bytes (.bag.mp). Parent paths are arrays of literal label
    /// segments.
    ///
    /// Python also takes filename, sign_key and expires_in. Rust has no
    /// counterpart for them.
    pub fn to_tytx(&self, registry: &Registry, transport: Transport) -> Result<Encoded> {
        let payload = self.to_tytx_payload(registry)?;
        let suffix = self.wire_class().suffix();
        match transport {
            Transport::Json => Ok(Encoded::Str(format!("{payload}::{suffix}"))),
            Transport::Msgpack => Ok(Encoded::Bytes(packb_ext_type(
                4,
                format!("{suffix}:{payload}").as_bytes(),
            )?)),
            Transport::Xml => Err("Unsupported transport: xml".into()),
        }
    }

    /// Registry hook: Bag rows without the outer type marker.
    pub fn to_tytx_payload(&self, registry: &Registry) -> Result<String> {
        let mut data = Attrs::from([("rows".to_owned(), Value::List(self.tytx_rows(registry)?))]);
        let root_class = self.wire_class();
        let marker = get_cls_marker(
            registry,
            root_class,
            &get_inherited_class(registry, None, root_class.suffix())?,
        )?;
        if let Some(marker) = marker {
            data.insert(CLS_ATTRIBUTE.to_owned(), Value::from(marker));
        }
        tytx_encode(
            registry,
            &Value::Object(data).tytx_value(registry)?,
            None,
            false,
            false,
            false,
        )
        .map(Encoded::cast_str)
        .map_err(|e| e.to_string())
    }

    /// Return the rows of to_tytx and to_tytxl.
    ///
    /// The flattener quotes value and attr. Here wire_value quotes the
    /// parent path, the label and the tag. The caller does the one TYTX
    /// encoding of the row.
    ///
    /// Python yields the rows as tuples. Rust returns them in a Vec, each row
    /// a list of five values.
    fn tytx_rows(&self, registry: &Registry) -> Result<Vec<Value>> {
        Ok(self
            .node_flattener(registry)?
            .into_iter()
            .map(|(parent, label, tag, value, attr)| {
                Value::List(vec![
                    Self::wire_value(&parent),
                    Self::wire_value(&Value::from(label)),
                    Self::wire_value(&tag.map_or_else(Value::default, Value::from)),
                    value,
                    Value::Object(attr),
                ])
            })
            .collect())
    }

    /// Quote literal suffix-like strings before the TYTX JSON hydration pass.
    fn wire_value(value: &Value) -> Value {
        match value {
            Value::Scalar(TytxValue::Str(s)) => {
                if s.contains("::") {
                    Value::from(format!("{s}::T"))
                } else {
                    value.clone()
                }
            }
            Value::Object(attrs) => Value::Object(
                attrs
                    .iter()
                    .map(|(k, v)| (k.clone(), Self::wire_value(v)))
                    .collect(),
            ),
            Value::List(items) => Value::List(items.iter().map(Self::wire_value).collect()),
            other => other.clone(),
        }
    }

    /// Expand each node into (parent, label, tag, value, attr) tuples.
    ///
    /// Traverses static structural nodes and emits a flat tuple suitable
    /// for TYTX serialization. Values are raw values - TYTX encoding
    /// is done later by the serializer.
    ///
    /// Special value markers:
    ///     - "::<suffix>" for registered Bag branches ("::X" for ordinary Bags)
    ///     - "::NN" for None values
    ///     - "::RSLV:<payload>" for a node's own resolver
    ///
    /// The parent is a label-segment list, [] at the root.
    ///
    /// Python yields the tuples. Rust returns them in a Vec.
    fn node_flattener(&self, registry: &Registry) -> Result<Vec<FlatRow>> {
        fn nodes<'a>(bag: &'a Bag, prefix: &[String], out: &mut Vec<(Vec<String>, &'a BagNode)>) {
            for node in bag.nodes.iter() {
                let mut path = prefix.to_vec();
                path.push(node.label.clone());
                out.push((path.clone(), node));
                if node.resolver.is_none() {
                    if let Value::Bag(value) = &node.value {
                        nodes(value, &path, out);
                    }
                }
            }
        }

        let mut flat = Vec::new();
        nodes(self, &[], &mut flat);
        let mut path_to_class = HashMap::from([(Vec::<String>::new(), self.wire_class().clone())]);
        let mut rows = Vec::with_capacity(flat.len());
        for (path, node) in flat {
            let parent_path = &path[..path.len() - 1];
            let where_ = format!("node {path:?}");

            let node_value = &node.value;
            let mut branch_cls = None;

            // The resolver wins: with one in place the static value is None,
            // which would otherwise be written as "::NN" and lose it.
            let value = if let Some(resolver) = &node.resolver {
                Value::from(encode_resolver(resolver, &where_)?)
            } else if let Value::Bag(branch) = node_value {
                let branch_class = branch.wire_class();
                let value = Value::from(format!("::{}", branch_class.suffix()));
                path_to_class.insert(path.clone(), branch_class.clone());
                branch_cls = get_cls_marker(
                    registry,
                    branch_class,
                    &get_inherited_class(
                        registry,
                        Some(&path_to_class[parent_path]),
                        branch_class.suffix(),
                    )?,
                )?;
                value
            } else if node_value.is_null() {
                Value::from("::NN")
            } else {
                Self::wire_value(node_value)
            };

            if node.attrs.contains_key(CLS_ATTRIBUTE) {
                return Err(format!(
                    "{where_}: {CLS_ATTRIBUTE:?} is reserved for the Bag class name"
                ));
            }
            let Value::Object(wire_attrs) = Self::wire_value(&Value::Object(node.attrs.clone()))
            else {
                unreachable!("wire_value keeps a dict a dict")
            };
            let mut attr = encode_attrs(&wire_attrs, &where_)?;
            if let Some(branch_cls) = branch_cls {
                attr.insert(CLS_ATTRIBUTE.to_owned(), Value::from(branch_cls));
            }

            let parent = Value::List(
                parent_path
                    .iter()
                    .map(|s| Value::from(s.as_str()))
                    .collect(),
            );
            rows.push((
                parent,
                node.label.clone(),
                node.node_tag.clone(),
                value,
                attr,
            ));
        }
        Ok(rows)
    }

    // ==================== to_tytxl ====================

    /// Serialize the Bag as one `.tytxl` block, one line at a time.
    ///
    /// The block is a header `{"__cls":...}`, one row per node (the rows
    /// of to_tytx), and a closing `{"__totalrows":N}`. Each line is
    /// canonical JSON and ends with LF. See genro-bag `docs/bag/tytxl.md`.
    ///
    /// meta: Metadata for the header, written as `__meta` only when
    /// given. Values are TYTX-typed.
    ///
    /// Errors: the root class has a TYTX suffix other than "X", or is not in
    /// the subtype dictionary of "X". Also the resolver cases of to_tytx.
    ///
    /// Python yields the lines. Rust returns them in a Vec. Python also takes
    /// sign_key and expires_in: Rust has no signing.
    pub fn to_tytxl(&self, registry: &Registry, meta: Option<&Value>) -> Result<Vec<String>> {
        let root_class = self.wire_class();
        if root_class.suffix() != "X" {
            return Err(format!(
                "{} has TYTX suffix {}: only a root of suffix 'X' can be written as a .tytxl block",
                root_class.name(),
                TytxValue::Str(root_class.suffix().to_owned()).repr()
            ));
        }
        let mut header = Attrs::from([(
            CLS_ATTRIBUTE.to_owned(),
            Value::from(get_subtype_name(registry, root_class)?),
        )]);
        if let Some(meta) = meta {
            header.insert(META_KEY.to_owned(), meta.clone());
        }
        let mut lines = Vec::new();
        for record in to_tytx_iter(registry, [Value::Object(header).tytx_value(registry)?]) {
            lines.push(encode_tytxl_line(&record.map_err(|e| e.to_string())?)?);
        }
        let rows = self
            .tytx_rows(registry)?
            .iter()
            .map(|row| row.tytx_value(registry))
            .collect::<Result<Vec<_>>>()?;
        let mut totalrows = 0;
        for row in to_tytx_iter(registry, rows) {
            lines.push(encode_tytxl_line(&row.map_err(|e| e.to_string())?)?);
            totalrows += 1;
        }
        lines.push(encode_tytxl_line(&TytxValue::Dict(
            [(TOTALROWS_KEY.to_owned(), TytxValue::Int(totalrows))].into(),
        ))?);
        Ok(lines)
    }

    // ==================== to_json ====================

    /// Serialize Bag to JSON string.
    ///
    /// Each node becomes {"label": ..., "value": ..., "attr": {...}}.
    /// Nested Bags have value as a list of child nodes. A node's own
    /// resolver goes in a "resolver" key; one held in an attribute
    /// replaces that attribute's value. Both as `::RSLV:` strings.
    ///
    /// typed: true encodes the types of date/datetime/Decimal (TYTX).
    ///
    /// Python also takes sign_key, expires_in and the legacy options.
    pub fn to_json(&self, registry: &Registry, typed: bool) -> Result<String> {
        let result = Value::List(
            self.nodes
                .iter()
                .map(Self::node_to_json_dict)
                .collect::<Result<_>>()?,
        );

        if typed {
            return tytx_encode(
                registry,
                &result.tytx_value(registry)?,
                None,
                false,
                false,
                false,
            )
            .map(Encoded::cast_str)
            .map_err(|e| e.to_string());
        }
        json_dumps(&result.tytx_value(registry)?, true, (", ", ": "))
    }

    /// Convert a BagNode to a JSON-serializable dict.
    ///
    /// Python also passes `typed` to this method, which does not use it.
    fn node_to_json_dict(node: &BagNode) -> Result<Value> {
        let where_ = format!("node {:?}", node.label);
        let value = match &node.value {
            Value::Bag(value) => Value::List(
                value
                    .nodes
                    .iter()
                    .map(Self::node_to_json_dict)
                    .collect::<Result<_>>()?,
            ),
            value => value.clone(),
        };
        let mut result = Attrs::from([
            ("label".to_owned(), Value::from(node.label.as_str())),
            ("value".to_owned(), value),
            (
                "attr".to_owned(),
                Value::Object(encode_attrs(&node.attrs, &where_)?),
            ),
        ]);
        if let Some(resolver) = &node.resolver {
            result.insert(
                "resolver".to_owned(),
                Value::from(encode_resolver(resolver, &where_)?),
            );
        }
        if let Some(tag) = &node.node_tag {
            result.insert("tag".to_owned(), Value::from(tag.as_str()));
        }
        Ok(Value::Object(result))
    }
}

/// Python `msgpack.packb(msgpack.ExtType(code, data))`.
fn packb_ext_type(code: i8, data: &[u8]) -> Result<Vec<u8>> {
    let size = u32::try_from(data.len()).map_err(|_| "TYTX envelope exceeds 4 GiB")?;
    let mut out = Vec::with_capacity(data.len() + 6);
    rmp::encode::write_ext_meta(&mut out, size, code).map_err(|e| e.to_string())?;
    out.extend_from_slice(data);
    Ok(out)
}

/// Python `json.dumps(value, ensure_ascii=..., separators=...)` of the
/// standard library. ensure_ascii true escapes the non-ASCII characters as
/// `\uXXXX`; false writes them as UTF-8. separators is (item separator,
/// key separator). A value that is not JSON data is a TypeError.
pub(crate) fn json_dumps(
    value: &TytxValue,
    ensure_ascii: bool,
    separators: (&str, &str),
) -> Result<String> {
    fn write(
        value: &TytxValue,
        ensure_ascii: bool,
        separators: (&str, &str),
        out: &mut String,
    ) -> Result<()> {
        let (item_separator, key_separator) = separators;
        match value {
            TytxValue::Null => out.push_str("null"),
            TytxValue::Bool(true) => out.push_str("true"),
            TytxValue::Bool(false) => out.push_str("false"),
            TytxValue::Int(i) => write!(out, "{i}").unwrap(),
            TytxValue::Float(f) if f.is_nan() => out.push_str("NaN"),
            TytxValue::Float(f) if f.is_infinite() => {
                out.push_str(if *f > 0.0 { "Infinity" } else { "-Infinity" })
            }
            TytxValue::Float(f) => out.push_str(&genro_tytx::pystd::float_repr(*f)),
            TytxValue::Str(s) => {
                for c in serde_json::Value::String(s.clone()).to_string().chars() {
                    if c.is_ascii() || !ensure_ascii {
                        out.push(c);
                    } else {
                        for unit in c.encode_utf16(&mut [0; 2]) {
                            write!(out, "\\u{unit:04x}").unwrap();
                        }
                    }
                }
            }
            TytxValue::List(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push_str(item_separator);
                    }
                    write(item, ensure_ascii, separators, out)?;
                }
                out.push(']');
            }
            TytxValue::Dict(fields) => {
                out.push('{');
                for (index, (k, v)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push_str(item_separator);
                    }
                    write(&TytxValue::Str(k.clone()), ensure_ascii, separators, out)?;
                    out.push_str(key_separator);
                    write(v, ensure_ascii, separators, out)?;
                }
                out.push('}');
            }
            other => {
                return Err(format!(
                    "Object of type {} is not JSON serializable",
                    other.type_name()
                ))
            }
        }
        Ok(())
    }
    let mut out = String::new();
    write(value, ensure_ascii, separators, &mut out)?;
    Ok(out)
}
