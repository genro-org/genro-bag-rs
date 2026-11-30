//! Python `BagParser` (bag/_parse.py): from_tytx and from_json.
//!
//! The registry is the first argument: Python reads the module-level
//! genro_tytx registry.
use super::*;
use crate::resolver_wire::{decode_attrs, decode_resolver};
use crate::subtype_wire::{get_inherited_class, get_subtype_class, BagClass, CLS_ATTRIBUTE};
use genro_tytx::{from_tytx as tytx_decode, Encoded, Registry, Transport, Value as TytxValue};
use std::collections::HashMap;

type Result<T> = std::result::Result<T, String>;

/// Rust-only limit on the length of a parent path. A deeper tree overflows
/// the stack of the recursive Bag functions (drop, clone, comparison).
const MAX_PARENT_PATH: usize = 128;

/// The nodes of one Bag of `from_tytx_payload`, before the tree is built.
/// A branch node carries the index of its child Bag.
type Slot = IndexMap<String, (BagNode, Option<usize>)>;

impl Bag {
    /// Python `cls()`: a new empty Bag of a class.
    pub fn with_class(cls: BagClass) -> Self {
        Self {
            wire_class: cls,
            ..Self::default()
        }
    }

    // ==================== from_tytx ====================

    /// Read ordinary JSON or TYTX, restoring a marked Bag or converting data.
    ///
    /// Only dict/list roots and explicitly typed Bags are accepted. A marked
    /// Bag retains its original structure regardless of recursive.
    ///
    /// Python also takes sign_key.
    pub fn from_tytx(
        registry: &Registry,
        data: &Encoded,
        transport: Transport,
        recursive: bool,
    ) -> Result<Self> {
        if transport == Transport::Xml {
            return Err("Unsupported transport: xml".into());
        }
        let text;
        let data = match (transport, data) {
            (Transport::Json, Encoded::Bytes(bytes)) => {
                text = Encoded::Str(String::from_utf8(bytes.clone()).map_err(|e| e.to_string())?);
                &text
            }
            _ => data,
        };
        // Python `cls.__tytx_suffix__`: Rust reads with the Bag class.
        let cls = BagClass::default();
        let suffix = format!("::{}", cls.suffix());
        if let Encoded::Str(data) = data {
            if let Some(payload) = data.strip_suffix(&suffix) {
                return Self::from_tytx_payload(registry, &cls, payload);
            }
        }
        let decoded = tytx_decode(
            registry,
            Some(data),
            (transport != Transport::Json).then_some(transport),
        )
        .map_err(|e| e.to_string())?;
        let decoded = Value::from(decoded);
        if let Value::Bag(decoded) = decoded {
            return Ok(decoded);
        }
        if !matches!(decoded, Value::Object(_) | Value::List(_)) {
            return Err("from_tytx requires a dict, list or typed Bag root".into());
        }
        Self::from_value(decoded, recursive).map_err(|e| e.to_string())
    }

    /// Registry hook: decode only a payload explicitly identified as a Bag.
    ///
    /// cls is Python `cls`: the class whose hook reads the payload.
    pub fn from_tytx_payload(registry: &Registry, cls: &BagClass, data: &str) -> Result<Self> {
        let suffix = cls.suffix();
        let default_class = get_inherited_class(registry, None, suffix)?;
        if data.is_empty() {
            return Ok(Self::with_class(default_class));
        }
        let parsed = tytx_decode(registry, Some(&Encoded::Str(data.to_owned())), None)
            .map_err(|e| e.to_string())?;
        let TytxValue::Dict(mut parsed) = parsed else {
            return Err("Invalid TYTX Bag: expected rows".into());
        };
        let Some(TytxValue::List(rows)) = parsed.shift_remove("rows") else {
            return Err("Invalid TYTX Bag: expected rows".into());
        };
        let code_to_path: Option<HashMap<i64, TytxValue>> = match parsed.shift_remove("paths") {
            None => None,
            Some(TytxValue::Dict(paths_raw)) => Some(
                paths_raw
                    .into_iter()
                    .map(|(k, v)| {
                        let code = k.parse::<i64>().map_err(|_| {
                            format!("invalid literal for int() with base 10: {k:?}")
                        })?;
                        Ok((code, v))
                    })
                    .collect::<Result<_>>()?,
            ),
            Some(_) => return Err("Invalid TYTX path registry".into()),
        };

        let root_class = match parsed.get(CLS_ATTRIBUTE) {
            Some(TytxValue::Str(root_cls)) => get_subtype_class(registry, suffix, root_cls)?,
            Some(root_cls) => {
                return Err(format!(
                    "Unknown Bag class {} for TYTX type {suffix:?}",
                    root_cls.repr()
                ))
            }
            None => default_class,
        };
        // Python keeps `path_to_bag`: path -> Bag object. A Rust Bag owns its
        // children, so the Bags wait in `bags` and `path_to_bag` holds their
        // index. The tree is built after the last row.
        let mut bags: Vec<(BagClass, Slot)> = vec![(root_class, Slot::new())];
        let mut path_to_bag: HashMap<Vec<String>, usize> = HashMap::from([(Vec::new(), 0)]);

        for row in rows {
            let TytxValue::List(row) = row else {
                return Err("Invalid TYTX Bag row".into());
            };
            let Ok([parent_ref, label, tag, value, attr]) = <[TytxValue; 5]>::try_from(row) else {
                return Err("Invalid TYTX Bag row".into());
            };

            // Resolve parent path
            let parent_path = match &code_to_path {
                Some(code_to_path) => match &parent_ref {
                    TytxValue::Null => TytxValue::Str(String::new()),
                    TytxValue::Int(code) if code_to_path.contains_key(code) => {
                        code_to_path[code].clone()
                    }
                    other => {
                        return Err(format!("Unknown TYTX parent reference: {}", other.repr()))
                    }
                },
                None => match parent_ref {
                    TytxValue::Null => TytxValue::Str(String::new()),
                    parent_ref => parent_ref,
                },
            };

            let parent_path: Vec<String> = match parent_path {
                TytxValue::List(items) => items
                    .into_iter()
                    .map(|item| match item {
                        TytxValue::Str(s) => Ok(s),
                        _ => Err("Invalid TYTX parent path".to_owned()),
                    })
                    .collect::<Result<_>>()?,
                TytxValue::Str(s) if s.is_empty() => Vec::new(),
                TytxValue::Str(s) => s.split('.').map(str::to_owned).collect(),
                _ => return Err("Invalid TYTX parent path".into()),
            };
            if parent_path.len() > MAX_PARENT_PATH {
                return Err("TYTX parent path exceeds depth limit".into());
            }
            let Some(&parent_bag) = path_to_bag.get(&parent_path) else {
                return Err(format!(
                    "Missing or undecodable TYTX parent branch: {parent_path:?}"
                ));
            };
            let TytxValue::Str(label) = label else {
                return Err("Bag labels must be strings".into());
            };
            let tag = match tag {
                TytxValue::Null => None,
                TytxValue::Str(tag) => Some(tag),
                _ => return Err("Bag node tags must be strings".into()),
            };
            let mut full_path = parent_path;
            full_path.push(label.clone());
            let attr = match attr {
                TytxValue::Null => Attrs::new(),
                TytxValue::Dict(attr) => attr.into_iter().map(|(k, v)| (k, v.into())).collect(),
                _ => return Err("Invalid TYTX Bag attributes".into()),
            };
            let mut attr = decode_attrs(attr)?;

            let branch_cls = attr.shift_remove(CLS_ATTRIBUTE);
            let value = Value::from(value);
            if let Value::Bag(value) = &value {
                // Rows carry empty branches; descendants are populated below.
                let branch_suffix = value.wire_class().suffix();
                let child_class = match &branch_cls {
                    Some(Value::Scalar(TytxValue::Str(branch_cls))) => {
                        get_subtype_class(registry, branch_suffix, branch_cls)?
                    }
                    Some(branch_cls) => {
                        return Err(format!(
                            "Unknown Bag class {branch_cls:?} for TYTX type {branch_suffix:?}"
                        ))
                    }
                    None => {
                        get_inherited_class(registry, Some(&bags[parent_bag].0), branch_suffix)?
                    }
                };
                let child_bag = bags.len();
                bags.push((child_class, Slot::new()));
                append_literal(
                    &mut bags[parent_bag].1,
                    label,
                    Value::default(),
                    attr,
                    None,
                    tag,
                    Some(child_bag),
                );
                path_to_bag.insert(full_path, child_bag);
            } else if branch_cls.is_some() {
                return Err(format!(
                    "node {full_path:?}: reserved {CLS_ATTRIBUTE:?} on a scalar"
                ));
            } else {
                let resolver = decode_resolver(&value)?;
                if resolver.is_some() {
                    append_literal(
                        &mut bags[parent_bag].1,
                        label,
                        Value::default(),
                        attr,
                        resolver,
                        tag,
                        None,
                    );
                } else {
                    append_literal(&mut bags[parent_bag].1, label, value, attr, None, tag, None);
                }
            }
        }

        // Build the tree: a child Bag always has a higher index than its parent.
        let mut built: Vec<Option<Bag>> = Vec::with_capacity(bags.len());
        built.resize_with(bags.len(), || None);
        for (index, (class, slot)) in bags.into_iter().enumerate().rev() {
            let mut bag = Self::with_class(class);
            for (mut node, child) in slot.into_values() {
                if let Some(child) = child {
                    node.value = Value::Bag(built[child].take().expect("child Bag built"));
                }
                bag.nodes.push(node);
            }
            built[index] = Some(bag);
        }
        Ok(built[0].take().expect("root Bag built"))
    }

    // ==================== from_json ====================

    /// Deprecated modern reader alias.
    ///
    /// Python also takes sign_key and the legacy options.
    #[deprecated(note = "Use from_tytx.")]
    pub fn from_json(registry: &Registry, source: &str, recursive: bool) -> Result<Self> {
        Self::from_tytx(
            registry,
            &Encoded::Str(source.to_owned()),
            Transport::Json,
            recursive,
        )
    }
}

/// Python `Bag._append_literal(label, value, attr, resolver, node_tag)`:
/// append a node to an offline Bag without interpreting label syntax.
///
/// Python `self._nodes[label] = node` keeps the position of a label that is
/// already there and replaces its node. The IndexMap insert does the same.
/// child is the index of the child Bag of a branch node in `bags`.
fn append_literal(
    slot: &mut Slot,
    label: String,
    value: Value,
    attr: Attrs,
    resolver: Option<crate::resolver::Resolver>,
    node_tag: Option<String>,
    child: Option<usize>,
) {
    let mut node = BagNode::new(label.clone(), value);
    node.attrs = attr;
    node.node_tag = node_tag;
    node.resolver = resolver;
    slot.insert(label, (node, child));
}
