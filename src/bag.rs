//! The ordered Bag data model. Paths address nodes, or named attributes of nodes.
use self::container::BagNodeContainer;
use crate::events::Listeners;
use crate::resolver::Resolver;
use indexmap::IndexMap;
use serde_json::Value as Json;
use std::sync::Arc;

pub type Attrs = IndexMap<String, Value>;

/// A node value or an attribute value.
///
/// Python stores any object. Rust splits that object in five variants:
///
/// - `Scalar` holds every value that genro-tytx knows and that is not a
///   container: None, bool, int, float, str, Decimal, date, datetime, time,
///   bytes and the other registered types. A `Scalar` never holds a list, a
///   dict or a Bag.
/// - `Bag`, `List` and `Object` are the containers. They hold Bag values
///   directly, so that a nested Bag stays owned and mutable.
/// - `Resolver` carries a resolver to `set_item` and to an attribute.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Scalar(genro_tytx::Value),
    Bag(Bag),
    List(Vec<Value>),
    Object(Attrs),
    Resolver(Resolver),
}
impl Default for Value {
    fn default() -> Self {
        Self::Scalar(genro_tytx::Value::Null)
    }
}
/// Python needs no conversion: genro_tytx gives Python values. A decoded Bag
/// arrives as a genro-tytx custom value and becomes `Value::Bag`.
impl From<genro_tytx::Value> for Value {
    fn from(value: genro_tytx::Value) -> Self {
        match value {
            genro_tytx::Value::List(items) => {
                Self::List(items.into_iter().map(Self::from).collect())
            }
            genro_tytx::Value::Dict(map) => {
                Self::Object(map.into_iter().map(|(k, v)| (k, v.into())).collect())
            }
            genro_tytx::Value::Custom(key, object) => match object.downcast::<Bag>() {
                Ok(bag) => Self::Bag(Arc::unwrap_or_clone(bag)),
                Err(object) => Self::Scalar(genro_tytx::Value::Custom(key, object)),
            },
            scalar => Self::Scalar(scalar),
        }
    }
}
/// A JSON value as Bag data. A JSON integer above the i64 range becomes a
/// float: genro-tytx holds an int in an i64.
impl From<Json> for Value {
    fn from(value: Json) -> Self {
        match value {
            Json::Null => Self::default(),
            Json::Bool(b) => b.into(),
            Json::Number(n) => match n.as_i64() {
                Some(i) => i.into(),
                None => n
                    .as_f64()
                    .expect("a JSON number is an i64, u64 or f64")
                    .into(),
            },
            Json::String(s) => s.into(),
            Json::Array(items) => Self::List(items.into_iter().map(Self::from).collect()),
            Json::Object(map) => {
                Self::Object(map.into_iter().map(|(k, v)| (k, v.into())).collect())
            }
        }
    }
}
impl From<Bag> for Value {
    fn from(bag: Bag) -> Self {
        Self::Bag(bag)
    }
}
impl From<Attrs> for Value {
    fn from(attrs: Attrs) -> Self {
        Self::Object(attrs)
    }
}
impl From<Vec<Value>> for Value {
    fn from(items: Vec<Value>) -> Self {
        Self::List(items)
    }
}
macro_rules! from_scalar {
    ($($ty:ty),+) => { $(impl From<$ty> for Value {
        fn from(value: $ty) -> Self { Self::Scalar(genro_tytx::Value::from(value)) }
    })+ };
}
from_scalar!(&str, String, bool, i64, f64);
macro_rules! from_int {
    ($($ty:ty),+) => { $(impl From<$ty> for Value {
        fn from(value: $ty) -> Self { Self::from(i64::from(value)) }
    })+ };
}
from_int!(i8, u8, i16, u16, i32, u32);
// An integer above the i64 range becomes a float, as in From<Json>.
macro_rules! from_wide_int {
    ($($ty:ty),+) => { $(impl From<$ty> for Value {
        fn from(value: $ty) -> Self {
            match i64::try_from(value) {
                Ok(i) => Self::from(i),
                Err(_) => Self::from(value as f64),
            }
        }
    })+ };
}
from_wide_int!(u64, isize, usize);
impl From<f32> for Value {
    fn from(value: f32) -> Self {
        Value::from(f64::from(value))
    }
}
impl From<Vec<u8>> for Value {
    fn from(value: Vec<u8>) -> Self {
        Self::Scalar(genro_tytx::Value::Bytes(value))
    }
}
impl Value {
    pub fn as_bag(&self) -> Option<&Bag> {
        if let Self::Bag(b) = self {
            Some(b)
        } else {
            None
        }
    }
    pub fn as_bag_mut(&mut self) -> Option<&mut Bag> {
        if let Self::Bag(b) = self {
            Some(b)
        } else {
            None
        }
    }
    /// The text of a str value.
    pub fn as_str(&self) -> Option<&str> {
        if let Self::Scalar(genro_tytx::Value::Str(s)) = self {
            Some(s)
        } else {
            None
        }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Scalar(genro_tytx::Value::Null))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BagNode {
    pub label: String,
    pub value: Value,
    pub attrs: Attrs,
    pub node_tag: Option<String>,
    pub xml_tag: Option<String>,
    pub(crate) resolver: Option<Resolver>,
}

impl BagNode {
    pub fn new(label: impl Into<String>, value: impl Into<Value>) -> Self {
        let (value, resolver) = match value.into() {
            Value::Resolver(r) => (Value::default(), Some(r)),
            v => (v, None),
        };
        Self {
            label: label.into(),
            value,
            attrs: Attrs::new(),
            node_tag: None,
            xml_tag: None,
            resolver,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Bag {
    pub(crate) nodes: BagNodeContainer,
    pub(crate) listeners: Listeners,
    pub(crate) wire_class: crate::subtype_wire::BagClass,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BagError {
    #[error("a non-empty path is required")]
    EmptyPath,
    #[error("cannot create a node with selector {0}")]
    InvalidSelector(String),
    #[error("invalid attribute assignment")]
    InvalidAttributeAssignment,
    #[error("invalid insertion position {0}")]
    InvalidPosition(String),
    #[error("node {0} has a resolver; remove or replace it explicitly")]
    ExistingResolver(String),
    #[error("expected an object, array, or null as Bag source")]
    InvalidSource,
    #[error("{0}")]
    Query(String),
}

pub(crate) fn split_path(path: &str) -> Vec<String> {
    // Python's fast path preserves whitespace on single labels. Its escaped
    // delimiter is part of the label and remains escaped in keys()/wire rows.
    if !path.contains('.') {
        return if path.is_empty() {
            vec![]
        } else {
            vec![path.to_owned()]
        };
    }
    let mut result = Vec::new();
    let mut segment = String::new();
    let mut chars = path.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'.') {
            chars.next();
            segment.push_str(r"\.");
        } else if c == '.' {
            if !segment.trim().is_empty() {
                result.push(segment.trim().to_owned());
            }
            segment.clear();
        } else {
            segment.push(c);
        }
    }
    if !segment.trim().is_empty() {
        result.push(segment.trim().to_owned());
    }
    result
}

/// Options shared by ordinary and fired writes. An omitted attribute map preserves
/// existing attributes. An explicit map replaces them unless merge_attrs is set.
#[derive(Debug, Clone)]
pub struct WriteOptions<'a> {
    pub attrs: Option<Attrs>,
    pub merge_attrs: bool,
    pub remove_null_attrs: bool,
    pub position: &'a str,
    pub reason: Option<&'a str>,
    pub fired: bool,
    pub trigger: bool,
}
impl Default for WriteOptions<'_> {
    fn default() -> Self {
        Self {
            attrs: None,
            merge_attrs: false,
            remove_null_attrs: true,
            position: ">",
            reason: None,
            fired: false,
            trigger: true,
        }
    }
}

impl Bag {
    pub fn new() -> Self {
        Self::default()
    }
    /// Python `type(bag)`: the class of this Bag on the TYTX wire.
    pub fn wire_class(&self) -> &crate::subtype_wire::BagClass {
        &self.wire_class
    }
    pub fn from_nodes(nodes: Vec<BagNode>) -> Self {
        let mut ordered = BagNodeContainer::with_capacity(nodes.len());
        for node in nodes {
            match ordered.label_position(&node.label) {
                Some(index) => *ordered.content_mut(index) = node,
                None => ordered.push(node),
            }
        }
        Self {
            nodes: ordered,
            ..Default::default()
        }
    }
    pub fn nodes(&self) -> &[BagNode] {
        &self.nodes
    }
    pub fn len(&self) -> usize {
        self.nodes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().map(|n| n.label.as_str())
    }
    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.nodes.iter().map(|n| &n.value)
    }
    pub fn items(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.nodes.iter().map(|n| (n.label.as_str(), &n.value))
    }

    pub(crate) fn node_index(&self, key: &str) -> Option<usize> {
        if let Some(pos) = self.nodes.label_position(key) {
            return Some(pos);
        }
        let selector = key.strip_prefix('#')?;
        if selector.bytes().all(|c| c.is_ascii_digit()) {
            return selector.parse::<usize>().ok().filter(|i| *i < self.len());
        }
        let (attr, encoded) = selector.split_once('=')?;
        // Python treats selector literals as text, even with a TYTX-looking suffix.
        let needle = Value::from(encoded);
        self.nodes.iter().position(|n| {
            if attr.is_empty() {
                n.value == needle
            } else {
                n.attrs.get(attr) == Some(&needle)
            }
        })
    }
    pub fn get_node(&self, path: &str) -> Option<&BagNode> {
        self.get_node_segments(&split_path(path))
    }
    pub fn get_node_segments<S: AsRef<str>>(&self, segments: &[S]) -> Option<&BagNode> {
        let (label, parents) = segments.split_last()?;
        let mut bag = self;
        for segment in parents {
            bag = bag.nodes[bag.node_index(segment.as_ref())?]
                .value
                .as_bag()?;
        }
        bag.nodes.get(bag.node_index(label.as_ref())?)
    }
    pub fn get_node_mut(&mut self, path: &str) -> Option<&mut BagNode> {
        let segments = split_path(path);
        let (label, parents) = segments.split_last()?;
        let mut bag = self;
        for segment in parents {
            let i = bag.node_index(segment)?;
            bag = bag.nodes.content_mut(i).value.as_bag_mut()?;
        }
        let i = bag.node_index(label)?;
        Some(bag.nodes.expose(i))
    }

    /// Static owned snapshot. Use resolve_item to run a resolver on a dynamic read.
    pub fn get_item_static(&self, path: &str) -> Option<Value> {
        if path.is_empty() {
            return Some(Value::Bag(self.clone()));
        }
        let (path, attrs) = path
            .split_once('?')
            .map_or((path, None), |(p, a)| (p, Some(a)));
        let node = self.get_node(path)?;
        match attrs {
            None => Some(node.value.clone()),
            Some("") => Some(Value::Object(node.attrs.clone())),
            Some(names) if names.contains('&') => Some(Value::List(
                names
                    .split('&')
                    .map(|n| node.attrs.get(n).cloned().unwrap_or_default())
                    .collect(),
            )),
            Some(name) => Some(node.attrs.get(name).cloned().unwrap_or_default()),
        }
    }
    /// Read through branch, node and attribute resolvers. A static snapshot can be
    /// obtained explicitly with get_item_static without issuing any resolver I/O.
    ///
    /// Python reads the module-level genro_tytx registry for the query string
    /// of the path and for a resolver result that becomes a Bag.
    pub fn get_item(
        &mut self,
        registry: &genro_tytx::Registry,
        path: &str,
    ) -> Result<Option<Value>, crate::resolver::ResolverError> {
        self.resolve_item(registry, path)
    }

    pub fn contains(&self, path: &str) -> bool {
        match path.split_once('?') {
            Some((p, attrs)) => self
                .get_node(p)
                .is_some_and(|n| attrs.split('&').all(|a| n.attrs.contains_key(a))),
            None => self.get_node(path).is_some(),
        }
    }

    fn at(&self, branch: &[usize]) -> &Bag {
        branch.iter().fold(self, |b, &i| {
            b.nodes[i].value.as_bag().expect("resolved Bag path")
        })
    }
    fn at_mut(&mut self, branch: &[usize]) -> &mut Bag {
        branch.iter().fold(self, |b, &i| {
            b.nodes
                .content_mut(i)
                .value
                .as_bag_mut()
                .expect("resolved Bag path")
        })
    }
    fn observed(&self, branch: &[usize]) -> bool {
        let mut b = self;
        for &i in branch {
            if !b.listeners.is_empty() {
                return true;
            }
            b = b.nodes[i].value.as_bag().expect("resolved Bag path");
        }
        !b.listeners.is_empty()
    }

    fn emit(
        &self,
        branch: &[usize],
        index: usize,
        before: Option<BagNode>,
        after: Option<BagNode>,
        reason: Option<&str>,
        fired: bool,
    ) {
        let mut scopes = vec![self];
        let mut labels = Vec::with_capacity(branch.len() + 1);
        let mut b = self;
        for &i in branch {
            let n = &b.nodes[i];
            labels.push(n.label.clone());
            b = n.value.as_bag().expect("resolved Bag path");
            scopes.push(b);
        }
        labels.push(
            after
                .as_ref()
                .or(before.as_ref())
                .expect("changed node")
                .label
                .clone(),
        );
        for (depth, scope) in scopes.into_iter().enumerate().rev() {
            if !scope.listeners.is_empty()
                && !scope.notify_change(
                    &labels[depth..],
                    index,
                    before.clone(),
                    after.clone(),
                    reason,
                    fired,
                )
            {
                break;
            }
        }
    }

    fn ensure_branch(
        &mut self,
        segments: &[String],
        trigger: bool,
    ) -> Result<Vec<usize>, BagError> {
        let mut branch = Vec::new();
        for label in segments {
            let parent = self.at(&branch);
            let found = parent.node_index(label);
            let index = found.unwrap_or(parent.len());
            if found.is_none() && label.starts_with('#') {
                return Err(BagError::InvalidSelector(label.clone()));
            }
            if found.is_none() || parent.nodes[index].value.as_bag().is_none() {
                let notify = trigger && self.observed(&branch);
                let before = if notify {
                    found.map(|i| parent.nodes[i].clone())
                } else {
                    None
                };
                let parent = self.at_mut(&branch);
                let child = Bag {
                    wire_class: parent.wire_class.clone(),
                    ..Bag::default()
                };
                if found.is_some() {
                    if parent.nodes[index].resolver.is_some() {
                        return Err(BagError::ExistingResolver(label.clone()));
                    }
                    parent.nodes.content_mut(index).value = Value::Bag(child);
                } else {
                    parent.nodes.push(BagNode::new(label, child));
                }
                if notify {
                    let after = self.at(&branch).nodes[index].clone();
                    self.emit(
                        &branch,
                        index,
                        before,
                        Some(after),
                        Some("autocreate"),
                        false,
                    );
                }
            }
            branch.push(index);
        }
        Ok(branch)
    }

    fn insertion_index(&self, position: &str) -> Result<usize, BagError> {
        if position == ">" {
            return Ok(self.len());
        }
        if position == "<" {
            return Ok(0);
        }
        let (reference, after) = if let Some(s) = position.strip_prefix('<') {
            (s, false)
        } else if let Some(s) = position.strip_prefix('>') {
            (s, true)
        } else if position.starts_with('#') {
            (position, false)
        } else {
            return Err(BagError::InvalidPosition(position.into()));
        };
        let index = if let Some(s) = reference.strip_prefix('#') {
            s.parse::<usize>().ok()
        } else {
            self.nodes.label_position(reference)
        }
        .ok_or_else(|| BagError::InvalidPosition(position.into()))?;
        Ok(index.saturating_add(usize::from(after)).min(self.len()))
    }

    /// Insert a literal node or replace the existing node at its original ordinal.
    pub fn append_node(&mut self, node: BagNode) {
        if let Some(index) = self.nodes.label_position(&node.label) {
            let old = std::mem::replace(self.nodes.content_mut(index), node);
            if !self.listeners.is_empty() {
                self.emit(
                    &[],
                    index,
                    Some(old),
                    Some(self.nodes[index].clone()),
                    None,
                    false,
                );
            }
        } else {
            let index = self.len();
            self.nodes.push(node);
            if !self.listeners.is_empty() {
                self.emit(
                    &[],
                    index,
                    None,
                    Some(self.nodes[index].clone()),
                    None,
                    false,
                );
            }
        }
    }
    pub fn set_item(&mut self, path: &str, value: impl Into<Value>) -> Result<(), BagError> {
        self.set_item_with(path, value, WriteOptions::default())
    }
    pub fn set_item_with(
        &mut self,
        path: &str,
        value: impl Into<Value>,
        mut options: WriteOptions<'_>,
    ) -> Result<(), BagError> {
        let (path, query) = path.split_once('?').map_or((path, ""), |(p, q)| (p, q));
        let segments = split_path(path);
        let (label, parents) = segments.split_last().ok_or(BagError::EmptyPath)?;
        if label.starts_with('#') {
            return Err(BagError::InvalidSelector(label.clone()));
        }
        let mut value = value.into();
        let attr_write = !query.is_empty();
        if attr_write {
            let mut attrs = Attrs::new();
            if query.contains('&') {
                let names = query.split('&');
                let Value::List(list) = value else {
                    return Err(BagError::InvalidAttributeAssignment);
                };
                if names.clone().count() != list.len() {
                    return Err(BagError::InvalidAttributeAssignment);
                }
                attrs.extend(names.map(str::to_owned).zip(list));
            } else {
                attrs.insert(query.into(), value);
            }
            value = Value::default();
            options.attrs = Some(attrs);
            options.merge_attrs = true;
        }
        let branch = self.ensure_branch(parents, options.trigger)?;
        self.write_leaf(&branch, label, value, attr_write, options)
    }

    fn write_leaf(
        &mut self,
        branch: &[usize],
        label: &str,
        value: Value,
        attr_only: bool,
        options: WriteOptions<'_>,
    ) -> Result<(), BagError> {
        let notify = options.trigger && self.observed(branch);
        let parent = self.at_mut(branch);
        let found = parent.node_index(label);
        let index = match found {
            Some(i) => i,
            None => parent.insertion_index(options.position)?,
        };
        let before = if notify {
            found.map(|i| parent.nodes[i].clone())
        } else {
            None
        };
        if found.is_none() {
            parent
                .nodes
                .insert(index, BagNode::new(label, Value::default()));
        }
        let node = parent.nodes.content_mut(index);
        if !attr_only {
            if let Value::Resolver(r) = value {
                node.resolver = Some(r);
                node.value = Value::default();
            } else {
                if node.resolver.is_some() {
                    return Err(BagError::ExistingResolver(label.into()));
                }
                node.value = value;
            }
        }
        if let Some(attrs) = options.attrs {
            if !options.merge_attrs {
                node.attrs.clear();
            }
            for (k, v) in attrs {
                if options.remove_null_attrs && v.is_null() {
                    node.attrs.shift_remove(&k);
                } else {
                    node.attrs.insert(k, v);
                }
            }
        }
        if notify {
            let after = node.clone();
            self.emit(
                branch,
                index,
                before,
                Some(after),
                options.reason,
                options.fired,
            );
        }
        if options.fired {
            self.at_mut(branch).nodes.content_mut(index).value = Value::default();
        }
        Ok(())
    }
    pub fn set_attrs(&mut self, path: &str, attrs: Attrs) -> Result<(), BagError> {
        self.set_attrs_with_reason(path, attrs, None)
    }
    pub fn set_attrs_with_reason(
        &mut self,
        path: &str,
        attrs: Attrs,
        reason: Option<&str>,
    ) -> Result<(), BagError> {
        let segments = split_path(path);
        let (label, parents) = segments.split_last().ok_or(BagError::EmptyPath)?;
        let branch = self.ensure_branch(parents, true)?;
        if label.starts_with('#') && self.at(&branch).node_index(label).is_none() {
            return Err(BagError::InvalidSelector(label.clone()));
        }
        let options = WriteOptions {
            attrs: Some(attrs),
            merge_attrs: true,
            reason,
            ..Default::default()
        };
        self.write_leaf(&branch, label, Value::default(), true, options)
    }
    pub fn pop_node(&mut self, path: &str) -> Option<BagNode> {
        self.pop_node_with_reason(path, None)
    }
    pub fn pop_node_with_reason(&mut self, path: &str, reason: Option<&str>) -> Option<BagNode> {
        let segments = split_path(path);
        let (label, parents) = segments.split_last()?;
        let mut b = &*self;
        let mut branch = Vec::with_capacity(parents.len());
        for label in parents {
            let i = b.node_index(label)?;
            b = b.nodes[i].value.as_bag()?;
            branch.push(i);
        }
        let index = b.node_index(label)?;
        let node = self.at_mut(&branch).nodes.remove(index);
        if self.observed(&branch) {
            self.emit(&branch, index, Some(node.clone()), None, reason, false);
        }
        Some(node)
    }
    pub fn pop(&mut self, path: &str) -> Option<Value> {
        self.pop_node(path).map(|n| n.value)
    }
}

mod container;
mod query;
pub use query::{QueryCell, QueryOptions};

mod numeric;
mod parse;
mod serialize;
pub(crate) use serialize::json_dumps;
