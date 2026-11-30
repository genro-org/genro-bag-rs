//! Python `BagSerializer` (bag/_serialize.py): to_tytx and to_json.
//!
//! The registry is the first argument: Python reads the module-level
//! genro_tytx registry.
use super::*;
use crate::resolver_wire::{encode_attrs, encode_resolver};
use crate::subtype_wire::{get_cls_marker, get_inherited_class, CLS_ATTRIBUTE};
use genro_tytx::{to_tytx as tytx_encode, Encoded, Registry, Transport, Value as TytxValue};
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
    /// suffix (Python finds it through the class ancestors). Its object is
    /// the payload from `Bag::to_tytx_payload`: see `bag_payload_serializer`.
    /// A resolver inside a container cannot be encoded, as in Python.
    pub fn tytx_value(&self, registry: &Registry) -> Result<TytxValue> {
        Ok(match self {
            Value::Scalar(value) => value.clone(),
            Value::Bag(bag) => {
                let cls = get_inherited_class(registry, None, bag.wire_class().suffix())?;
                TytxValue::Custom(cls.cls(), Arc::new(bag.to_tytx_payload(registry, false)?))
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
    /// gives bytes (.bag.mp). compact: false writes parent paths as arrays of
    /// literal label segments, true writes numeric codes (0, 1, 2...).
    ///
    /// Python also takes filename, sign_key and expires_in. Rust has no
    /// counterpart for them.
    pub fn to_tytx(
        &self,
        registry: &Registry,
        transport: Transport,
        compact: bool,
    ) -> Result<Encoded> {
        let payload = self.to_tytx_payload(registry, compact)?;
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
    pub fn to_tytx_payload(&self, registry: &Registry, compact: bool) -> Result<String> {
        let mut paths = compact.then(IndexMap::new);
        let rows = self
            .node_flattener(registry, paths.as_mut())?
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
            .collect();
        let mut data = Attrs::from([("rows".to_owned(), Value::List(rows))]);
        if let Some(paths) = paths {
            let paths = paths
                .into_iter()
                .map(|(k, v): (usize, Vec<String>)| {
                    let v = Value::List(v.into_iter().map(Value::from).collect());
                    (k.to_string(), Self::wire_value(&v))
                })
                .collect();
            data.insert("paths".to_owned(), Value::Object(paths));
        }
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
    /// path_registry: None gives a label-segment list as parent (normal
    /// mode). A map gives a numeric code as parent (compact mode) and receives
    /// the {code: full_path} mappings for branches.
    ///
    /// Python yields the tuples. Rust returns them in a Vec.
    fn node_flattener(
        &self,
        registry: &Registry,
        mut path_registry: Option<&mut IndexMap<usize, Vec<String>>>,
    ) -> Result<Vec<FlatRow>> {
        let compact = path_registry.is_some();
        let mut path_to_code: HashMap<Vec<String>, usize> = HashMap::new();
        let mut code_counter = 0;

        fn nodes<'a>(bag: &'a Bag, prefix: &[String], out: &mut Vec<(Vec<String>, &'a BagNode)>) {
            for node in &bag.nodes {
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

            if compact {
                let path_registry = path_registry
                    .as_deref_mut()
                    .expect("compact mode has a path registry");
                let parent_ref = if parent_path.is_empty() {
                    Value::default()
                } else {
                    path_to_code
                        .get(parent_path)
                        .map_or_else(Value::default, |code| Value::from(*code))
                };
                rows.push((
                    parent_ref,
                    node.label.clone(),
                    node.node_tag.clone(),
                    value,
                    attr,
                ));

                if let Value::Bag(_) = node_value {
                    path_to_code.insert(path.clone(), code_counter);
                    path_registry.insert(code_counter, path.clone());
                    code_counter += 1;
                }
            } else {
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
        }
        Ok(rows)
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
        json_dumps(&result.tytx_value(registry)?)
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

/// Python `json.dumps(value)` of the standard library: ", " and ": "
/// separators, non-ASCII characters escaped. A value that is not JSON data
/// is a TypeError.
fn json_dumps(value: &TytxValue) -> Result<String> {
    fn write(value: &TytxValue, out: &mut String) -> Result<()> {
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
                    if c.is_ascii() {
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
                        out.push_str(", ");
                    }
                    write(item, out)?;
                }
                out.push(']');
            }
            TytxValue::Dict(fields) => {
                out.push('{');
                for (index, (k, v)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push_str(", ");
                    }
                    write(&TytxValue::Str(k.clone()), out)?;
                    out.push_str(": ");
                    write(v, out)?;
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
    write(value, &mut out)?;
    Ok(out)
}
