//! Static inspection of ordered Bags. No resolver is run while visiting a node.
use super::*;

#[derive(Debug, Clone, Copy)]
pub struct QueryOptions {
    pub deep: bool,
    pub leaf: bool,
    pub branch: bool,
    pub limit: Option<usize>,
}

impl Default for QueryOptions {
    fn default() -> Self {
        Self {
            deep: false,
            leaf: true,
            branch: true,
            limit: None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum QueryCell<'a> {
    Value(Box<Value>),
    Node(&'a BagNode),
}

impl QueryCell<'_> {
    pub fn owned(value: impl Into<Value>) -> Self {
        Self::Value(Box::new(value.into()))
    }
}

impl Bag {
    /// Ingest native maps/arrays into Bags, treating dictionary keys as literal labels.
    pub fn from_value(value: Value, recursive: bool) -> Result<Self, BagError> {
        let entries: Attrs = match value {
            Value::Object(entries) => entries,
            Value::List(entries) => {
                let width = entries.len().to_string().len() + 1;
                entries
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| (format!("r_{i:0width$}"), v))
                    .collect()
            }
            v if v.is_null() => return Ok(Self::new()),
            _ => return Err(BagError::InvalidSource),
        };
        let mut nodes = Vec::with_capacity(entries.len());
        for (label, v) in entries {
            let value = if recursive && matches!(v, Value::Object(_) | Value::List(_)) {
                Self::from_value(v, true)?.into()
            } else {
                v
            };
            nodes.push(BagNode::new(label, value));
        }
        Ok(Self::from_nodes(nodes))
    }

    /// Prepare the replacement before changing the current Bag. Root subscribers survive.
    pub fn fill_from(&mut self, value: Value, recursive: bool) -> Result<(), BagError> {
        let next = Self::from_value(value, recursive)?;
        self.nodes = next.nodes;
        Ok(())
    }

    pub fn as_dict(&self, recursive: bool, exclude_null: bool) -> Attrs {
        self.nodes
            .iter()
            .filter(|n| !(exclude_null && n.value.is_null()))
            .map(|n| {
                let value = match &n.value {
                    Value::Bag(child) if recursive => {
                        Value::Object(child.as_dict(true, exclude_null))
                    }
                    other => other.clone(),
                };
                (n.label.clone(), value)
            })
            .collect()
    }

    pub fn get_node_by_value(&self, key: &str, value: &Value) -> Option<&BagNode> {
        self.nodes.iter().find(|n| match &n.value {
            Value::Bag(b) => b.get_item_static(key).as_ref() == Some(value),
            Value::Object(map) => map.get(key) == Some(value),
            _ => false,
        })
    }

    pub fn get_node_by_attr(
        &self,
        key: &str,
        value: Option<&Value>,
        case_insensitive: bool,
        deep_first: bool,
    ) -> Option<&BagNode> {
        for node in self.nodes.iter() {
            if let Some(attr) = node.attrs.get(key) {
                let matches = match (value, attr) {
                    (None, _) => true,
                    (
                        Some(Value::Scalar(genro_tytx::Value::Str(expected))),
                        Value::Scalar(genro_tytx::Value::Str(actual)),
                    ) if case_insensitive => actual.to_lowercase() == expected.to_lowercase(),
                    (Some(expected), actual) => expected == actual,
                };
                if matches {
                    return Some(node);
                }
            }
            if deep_first {
                if let Some(found) = node
                    .value
                    .as_bag()
                    .and_then(|b| b.get_node_by_attr(key, value, case_insensitive, true))
                {
                    return Some(found);
                }
            }
        }
        if !deep_first {
            return self
                .nodes
                .iter()
                .filter_map(|n| n.value.as_bag())
                .find_map(|b| b.get_node_by_attr(key, value, case_insensitive, false));
        }
        None
    }

    pub fn get_leaves_static(&self) -> Vec<(String, &Value)> {
        let mut out = Vec::new();
        self.visit(
            "",
            &mut |path, node| {
                if node.value.as_bag().is_none() {
                    out.push((path.to_owned(), &node.value))
                }
                true
            },
            true,
        );
        out
    }

    /// Read each visited node once, including uncached branch/leaf resolvers.
    /// Read-only and writable resolvers retain their respective cache ownership.
    pub fn get_leaves(
        &mut self,
        registry: &genro_tytx::Registry,
    ) -> Result<Vec<(String, Value)>, crate::resolver::ResolverError> {
        fn collect(
            registry: &genro_tytx::Registry,
            bag: &mut Bag,
            prefix: &str,
            output: &mut Vec<(String, Value)>,
        ) -> Result<(), crate::resolver::ResolverError> {
            for node in bag.nodes.iter_mut() {
                let path = if prefix.is_empty() {
                    node.label.clone()
                } else {
                    format!("{prefix}.{}", node.label)
                };
                node.with_resolved_value(registry, |value| {
                    if let Value::Bag(child) = value {
                        collect(registry, child, &path, output)
                    } else {
                        output.push((path, value.clone()));
                        Ok(())
                    }
                })?;
            }
            Ok(())
        }
        let mut result = Vec::new();
        collect(registry, self, "", &mut result)?;
        Ok(result)
    }

    /// Depth-first preorder iterator over static nodes. No resolver is run and
    /// the traversal stack only grows when an iterator item is requested.
    pub fn traverse(&self) -> impl Iterator<Item = &BagNode> {
        let mut stack = vec![self.nodes.iter()];
        std::iter::from_fn(move || loop {
            let iter = stack.last_mut()?;
            if let Some(node) = iter.next() {
                if let Some(child) = node.value.as_bag() {
                    stack.push(child.nodes.iter())
                }
                return Some(node);
            }
            stack.pop();
        })
    }

    fn visit<'a>(
        &'a self,
        prefix: &str,
        visit: &mut impl FnMut(&str, &'a BagNode) -> bool,
        deep: bool,
    ) -> bool {
        for node in self.nodes.iter() {
            let path = if prefix.is_empty() {
                node.label.clone()
            } else {
                format!("{prefix}.{}", node.label)
            };
            if !visit(&path, node) {
                return false;
            }
            if deep {
                if let Some(child) = node.value.as_bag() {
                    if !child.visit(&path, visit, true) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// One row per visited node, even for a single column. #n borrows the live
    /// node; other columns are snapshots. A leading branch:path scopes the query.
    pub fn query(&self, what: &str, options: QueryOptions) -> Vec<Vec<QueryCell<'_>>> {
        self.query_where(what, options, |_| true)
    }
    pub fn query_where(
        &self,
        what: &str,
        options: QueryOptions,
        condition: impl Fn(&BagNode) -> bool,
    ) -> Vec<Vec<QueryCell<'_>>> {
        let (bag, expression) = if let Some((branch, expression)) = what.split_once(':') {
            let Some(child) = self.get_node(branch).and_then(|n| n.value.as_bag()) else {
                return Vec::new();
            };
            (child, expression)
        } else {
            (self, what)
        };
        let expression = if expression.is_empty() {
            "#k,#v,#a"
        } else {
            expression
        };
        let criteria = expression.split(',').map(str::trim).collect::<Vec<_>>();
        let mut rows = Vec::new();
        if options.limit == Some(0) {
            return rows;
        }
        bag.visit(
            "",
            &mut |path, n| {
                let branch = n.value.as_bag().is_some();
                if !(if branch { options.branch } else { options.leaf }) || !condition(n) {
                    return true;
                }
                let row = criteria
                    .iter()
                    .map(|criterion| {
                        let v = match *criterion {
                            "#n" => return QueryCell::Node(n),
                            "#k" => n.label.as_str().into(),
                            "#p" => path.into(),
                            "#v" if options.deep && branch => Value::default(),
                            "#v" | "#__v" => n.value.clone(),
                            "#a" => Value::Object(n.attrs.clone()),
                            attr if attr.starts_with("#a.") => {
                                n.attrs.get(&attr[3..]).cloned().unwrap_or_default()
                            }
                            field => n
                                .value
                                .as_bag()
                                .and_then(|b| {
                                    b.get_item_static(field.strip_prefix("#v.").unwrap_or(field))
                                })
                                .unwrap_or_default(),
                        };
                        QueryCell::owned(v)
                    })
                    .collect();
                rows.push(row);
                options.limit.is_none_or(|limit| rows.len() < limit)
            },
            options.deep,
        );
        rows
    }
}
