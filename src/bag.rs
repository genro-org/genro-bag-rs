//! The ordered Bag data model. Paths address nodes, or named attributes of nodes.
use crate::events::Listeners;
use crate::resolver::Resolver;
use indexmap::IndexMap;
use serde_json::Value as Json;

pub type Attrs = IndexMap<String, Value>;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Scalar(Json),
    Bag(Bag),
    List(Vec<Value>),
    Object(Attrs),
    Typed { text: String, dtype: String },
    Resolver(Resolver),
}
impl Default for Value {
    fn default() -> Self {
        Self::Scalar(Json::Null)
    }
}
impl From<Json> for Value {
    fn from(value: Json) -> Self {
        match value {
            Json::Array(items) => Self::List(items.into_iter().map(Self::from).collect()),
            Json::Object(map) => {
                Self::Object(map.into_iter().map(|(k, v)| (k, v.into())).collect())
            }
            scalar => Self::Scalar(scalar),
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
        fn from(value: $ty) -> Self { Self::Scalar(Json::from(value)) }
    })+ };
}
from_scalar!(&str, String, bool, i8, u8, i16, u16, i32, u32, i64, u64, isize, usize);
// serde_json maps nonfinite floats to null. Preserve their distinct type even
// when an operation (such as finite decimal aggregation) cannot consume it.
impl From<f64> for Value {
    fn from(value: f64) -> Self {
        match serde_json::Number::from_f64(value) {
            Some(number) => Value::Scalar(Json::Number(number)),
            None => Value::Typed {
                text: value.to_string(),
                dtype: "R".into(),
            },
        }
    }
}
impl From<f32> for Value {
    fn from(value: f32) -> Self {
        Value::from(f64::from(value))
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
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Scalar(Json::Null))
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
    pub(crate) nodes: Vec<BagNode>,
    pub(crate) listeners: Listeners,
    pub(crate) wire_class: crate::wire::BagClass,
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
    pub fn from_nodes(nodes: Vec<BagNode>) -> Self {
        let mut ordered = IndexMap::with_capacity(nodes.len());
        for node in nodes {
            ordered.insert(node.label.clone(), node);
        }
        Self {
            nodes: ordered.into_values().collect(),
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
        if let Some(pos) = self.nodes.iter().position(|n| n.label == key) {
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
            bag = bag.nodes[i].value.as_bag_mut()?;
        }
        let i = bag.node_index(label)?;
        bag.nodes.get_mut(i)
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
    pub fn get_item(
        &mut self,
        path: &str,
    ) -> Result<Option<Value>, crate::resolver::ResolverError> {
        self.resolve_item(path)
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
            b.nodes[i].value.as_bag_mut().expect("resolved Bag path")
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
                    parent.nodes[index].value = Value::Bag(child);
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
            self.nodes.iter().position(|n| n.label == reference)
        }
        .ok_or_else(|| BagError::InvalidPosition(position.into()))?;
        Ok(index.saturating_add(usize::from(after)).min(self.len()))
    }

    /// Insert a literal node or replace the existing node at its original ordinal.
    pub fn append_node(&mut self, node: BagNode) {
        if let Some(index) = self.nodes.iter().position(|n| n.label == node.label) {
            let old = std::mem::replace(&mut self.nodes[index], node);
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
        let node = &mut parent.nodes[index];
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
            self.at_mut(branch).nodes[index].value = Value::default();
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

mod query;
pub use query::{QueryCell, QueryOptions};

mod numeric;
