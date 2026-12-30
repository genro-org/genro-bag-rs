//! Passive lazy values. A resolver runs only on an explicit read.
//! The node's static value and its resolver are separate, including for null values.
use crate::{Attrs, Bag, BagNode, Value};
use genro_tytx::Registry;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use thiserror::Error;
mod builtins;
pub use builtins::UuidVersion;
mod registry;
mod retry;
pub use registry::ResolverRegistry;
pub use retry::{RetryClass, RetryPolicy};

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ResolverError {
    #[error("{0}")]
    Load(String),
    #[error("{message}")]
    Classified { class: RetryClass, message: String },
    #[error("opaque resolver cannot be executed locally")]
    Opaque,
    #[error("invalid resolver query: {0}")]
    Query(String),
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum CachePolicy {
    /// Zero cache duration. Every explicit read calls the loader.
    #[default]
    Never,
    /// Any negative cache duration. Reload on reset or a declared parameter change.
    Forever,
    Ttl(Duration),
}

impl CachePolicy {
    pub fn from_seconds(seconds: f64) -> Result<Self, ResolverError> {
        if !seconds.is_finite() {
            return Err(ResolverError::Load("cache duration must be finite".into()));
        }
        if seconds < 0.0 {
            return Ok(Self::Forever);
        }
        if seconds == 0.0 {
            return Ok(Self::Never);
        }
        Duration::try_from_secs_f64(seconds)
            .map(Self::Ttl)
            .map_err(|_| ResolverError::Load("cache duration is out of range".into()))
    }
}

/// Callback resolvers are writable by default in both reference ports.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResolverOptions {
    pub cache: CachePolicy,
    pub read_only: bool,
    pub parameters: Attrs,
}

type ResultValue = Result<Value, ResolverError>;
type Loader = dyn Fn(&Attrs) -> ResultValue + Send + Sync;
#[derive(Clone)]
enum Source {
    Callback(Arc<Loader>),
    Opaque(String),
}

pub struct Resolver(Box<ResolverData>);
struct ResolverData {
    source: Source,
    options: ResolverOptions,
    wire: Option<(String, Attrs)>,
    retry: Option<RetryPolicy>,
    as_bag: bool,
    last_load: Option<(Instant, Attrs)>,
    cached: Option<Box<Value>>,
}

// Python deepcopy rebuilds resolvers from their constructor/parameter state.
// The callback implementation may be shared; the loaded result never is.
impl Clone for Resolver {
    fn clone(&self) -> Self {
        Self(Box::new(ResolverData {
            source: self.0.source.clone(),
            options: self.0.options.clone(),
            wire: self.0.wire.clone(),
            retry: self.0.retry.clone(),
            as_bag: self.0.as_bag,
            last_load: None,
            cached: None,
        }))
    }
}

impl fmt::Debug for Resolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match &self.0.source {
            Source::Callback(_) => "callback",
            Source::Opaque(_) => "opaque",
        };
        f.debug_struct("Resolver")
            .field("kind", &kind)
            .field("options", &self.0.options)
            .finish()
    }
}

impl PartialEq for Resolver {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_bag == other.0.as_bag
            && self.0.options == other.0.options
            && self.0.retry == other.0.retry
            && self.0.wire == other.0.wire
            && match (&self.0.source, &other.0.source) {
                (Source::Callback(l), Source::Callback(r)) => Arc::ptr_eq(l, r),
                (Source::Opaque(l), Source::Opaque(r)) => l == r,
                _ => false,
            }
    }
}

impl Resolver {
    fn new(source: Source, options: ResolverOptions) -> Self {
        Self(Box::new(ResolverData {
            source,
            options,
            wire: None,
            retry: None,
            as_bag: false,
            last_load: None,
            cached: None,
        }))
    }

    pub fn callback<F>(options: ResolverOptions, callback: F) -> Self
    where
        F: Fn(&Attrs) -> ResultValue + Send + Sync + 'static,
    {
        Self::new(Source::Callback(Arc::new(callback)), options)
    }

    /// Construct a base resolver with Python's default storage policy. Explicit
    /// read-only settings win; a getter without cache defaults to read-only.
    pub fn from_loader<F>(
        cache: CachePolicy,
        read_only: Option<bool>,
        parameters: Attrs,
        load: F,
    ) -> Self
    where
        F: Fn(&Attrs) -> ResultValue + Send + Sync + 'static,
    {
        let read_only = read_only
            .unwrap_or(cache == CachePolicy::Never || cache == CachePolicy::Ttl(Duration::ZERO));
        Self::callback(
            ResolverOptions {
                cache,
                read_only,
                parameters,
            },
            load,
        )
        .with_as_bag(!read_only)
    }

    /// Attempt the Python inline Bag conversion when this resolver is attached.
    /// Nonconvertible or empty results remain their original type.
    pub fn with_as_bag(mut self, as_bag: bool) -> Self {
        self.0.wire = None;
        self.0.as_bag = as_bag;
        self
    }

    pub fn with_retry(mut self, policy: RetryPolicy) -> Self {
        self.0.wire = None;
        self.0.retry = Some(policy);
        self
    }

    pub fn options(&self) -> &ResolverOptions {
        &self.0.options
    }

    /// Invalidating a cache never evaluates the callback or changes the last static value.
    pub fn reset(&mut self) {
        self.0.last_load = None;
    }

    fn expired_at(&self, now: Instant) -> bool {
        let Some((then, _)) = &self.0.last_load else {
            return true;
        };
        match self.0.options.cache {
            CachePolicy::Never => true,
            CachePolicy::Forever => false,
            CachePolicy::Ttl(ttl) => now.saturating_duration_since(*then) > ttl,
        }
    }

    pub fn expired(&self) -> bool {
        self.expired_at(Instant::now())
    }

    fn effective(&self, attributes: &Attrs, overrides: &Attrs) -> Attrs {
        let mut result = self.0.options.parameters.clone();
        for (key, value) in &mut result {
            if let Some(current) = attributes.get(key) {
                *value = current.clone();
            }
        }
        result.extend(overrides.clone());
        result
    }

    fn hit(&self, params: &Attrs, stored: Option<&Value>) -> Option<Value> {
        if self.expired()
            || self
                .0
                .last_load
                .as_ref()
                .is_none_or(|(_, previous)| previous != params)
        {
            return None;
        }
        if !self.0.options.read_only && stored.is_some() {
            stored.cloned()
        } else {
            self.0.cached.as_deref().cloned()
        }
    }

    fn finalize(&mut self, params: Attrs, value: &Value, stored: Option<&mut Value>) {
        self.0.last_load = Some((Instant::now(), params));
        if !self.0.options.read_only {
            if let Some(slot) = stored {
                *slot = value.clone();
                return;
            }
        }
        if !self.0.options.read_only || self.0.options.cache != CachePolicy::Never {
            self.0.cached = Some(Box::new(value.clone()));
        }
    }

    fn load(&self, params: &Attrs) -> ResultValue {
        match &self.0.source {
            Source::Callback(callback) => match &self.0.retry {
                Some(policy) => policy.run(|| callback(params)),
                None => callback(params),
            },
            Source::Opaque(_) => Err(ResolverError::Opaque),
        }
    }

    /// registry: Python reads the module-level genro_tytx registry to convert
    /// a loaded text into a Bag. A node read passes it; `resolve` has no
    /// stored value and converts nothing.
    fn read(
        &mut self,
        registry: Option<&Registry>,
        attributes: &Attrs,
        overrides: &Attrs,
        stored: Option<&mut Value>,
    ) -> ResultValue {
        let params = self.effective(attributes, overrides);
        if overrides.is_empty() {
            if let Some(value) = self.hit(&params, stored.as_deref()) {
                return Ok(value);
            }
        }
        if overrides.is_empty() {
            // Python persists declared parameters from normal reads. Removing
            // a node override subsequently keeps the last effective input.
            self.0.options.parameters = params.clone();
        }
        let mut value = self.load(&params)?;
        if let Some(registry) = registry.filter(|_| self.0.as_bag && stored.is_some()) {
            if let Some(bag) = convert_inline(registry, &value).filter(|b| !b.is_empty()) {
                value = Value::Bag(bag);
            }
        }
        if overrides.is_empty() {
            self.finalize(params, &value, stored);
        }
        Ok(value)
    }

    pub fn resolve(&mut self, overrides: &Attrs) -> ResultValue {
        self.read(None, &Attrs::new(), overrides, None)
    }

    /// This is the resolver's own cache. Writable attached results live on their node.
    pub fn private_cached_value(&self) -> Option<&Value> {
        self.0.cached.as_deref()
    }

    fn change_attachment(&mut self) {
        if !self.0.options.read_only {
            self.reset();
            self.0.cached = None;
        }
    }

    /// Retain a valid foreign description verbatim. Signed data is never authenticated
    /// or executed here. Unregistered descriptions remain transportable values.
    pub fn from_wire_string(wire: &str) -> Result<Self, String> {
        let payload = wire
            .strip_prefix("::RSLV:")
            .ok_or("missing resolver marker")?;
        let b64url = |s: &str| {
            s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        };
        let mut parts = payload.split('.');
        let signed = matches!((parts.next(),parts.next(),parts.next(),parts.next()), (Some(head), Some(body), Some(sig),None) if !head.is_empty() && !sig.is_empty()
                              && b64url(head) && b64url(body) && b64url(sig));
        if !signed {
            let data: serde_json::Value =
                serde_json::from_str(payload).map_err(|e| e.to_string())?;
            if !(data["resolver_module"].is_string()
                && data["resolver_class"].is_string()
                && data["kwargs"].is_object()
                && (data["args"].is_null() || data["args"].is_array()))
            {
                return Err("invalid resolver description".into());
            }
        }
        Ok(Self::new(
            Source::Opaque(wire.into()),
            ResolverOptions::default(),
        ))
    }

    fn attach_description(&mut self, wire: String) {
        self.0.wire = Some((wire, self.0.options.parameters.clone()));
    }

    pub fn to_wire_string(&self) -> Result<String, String> {
        if let Some((wire, initial)) = &self.0.wire {
            let mut desc: serde_json::Value =
                serde_json::from_str(&wire["::RSLV:".len()..]).map_err(|e| e.to_string())?;
            let mut changed = false;
            let kwargs = desc["kwargs"]
                .as_object_mut()
                .ok_or("missing resolver kwargs")?;
            for (name, input) in &self.0.options.parameters {
                if initial.get(name) != Some(input) {
                    kwargs.insert(name.clone(), json_parameter(input)?);
                    changed = true;
                }
            }
            return if changed {
                Ok(format!("::RSLV:{desc}"))
            } else {
                Ok(wire.clone())
            };
        }
        match &self.0.source {
            Source::Opaque(s) => Ok(s.clone()),
            _ => Err("unregistered callback cannot be serialized".into()),
        }
    }
}

fn json_parameter(input: &Value) -> Result<serde_json::Value, String> {
    use serde_json::Value as Json;
    match input {
        Value::Scalar(value) => match value {
            genro_tytx::Value::Null => Ok(Json::Null),
            genro_tytx::Value::Bool(b) => Ok(Json::Bool(*b)),
            genro_tytx::Value::Int(i) => Ok(Json::from(*i)),
            genro_tytx::Value::Float(f) => serde_json::Number::from_f64(*f)
                .map(Json::Number)
                .ok_or_else(|| "resolver parameters must be JSON data".into()),
            genro_tytx::Value::Str(s) => Ok(Json::String(s.clone())),
            _ => Err("resolver parameters must be JSON data".into()),
        },
        Value::List(items) => items
            .iter()
            .map(json_parameter)
            .collect::<Result<Vec<_>, _>>()
            .map(Json::Array),
        Value::Object(attrs) => attrs
            .iter()
            .map(|(k, v)| Ok((k.clone(), json_parameter(v)?)))
            .collect::<Result<_, String>>()
            .map(Json::Object),
        _ => Err("resolver parameters must be JSON data".into()),
    }
}

fn convert_inline(registry: &Registry, source: &Value) -> Option<Bag> {
    fn add(registry: &Registry, target: &mut Bag, key: &str, v: &Value) -> Option<()> {
        let value = match v {
            Value::Object(_) => Value::Bag(convert_inline(registry, v)?),
            v => v.clone(),
        };
        target.set_item(key, value).ok()
    }
    let mut bag = Bag::new();
    match source {
        Value::Object(map) => {
            for (k, v) in map {
                add(registry, &mut bag, k, v)?;
            }
        }
        Value::List(items) => {
            for (i, v) in items.iter().enumerate() {
                add(registry, &mut bag, &i.to_string(), v)?;
            }
        }
        Value::Scalar(genro_tytx::Value::Str(s)) => {
            let s = s.trim();
            if s.starts_with('<') {
                return Bag::from_xml(registry, s).ok();
            }
            if s.starts_with('{') || s.starts_with('[') {
                return Bag::from_tytx(
                    registry,
                    &genro_tytx::Encoded::Str(s.to_owned()),
                    genro_tytx::Transport::Json,
                    true,
                )
                .ok();
            }
            return None;
        }
        _ => return None,
    }
    Some(bag)
}

impl BagNode {
    /// Replace the resolver independently of the node's static value.
    pub fn set_resolver(&mut self, mut resolver: Option<Resolver>) -> Option<Resolver> {
        if let Some(r) = &mut resolver {
            r.change_attachment();
        }
        let mut old = std::mem::replace(&mut self.resolver, resolver);
        if let Some(r) = &mut old {
            r.change_attachment();
        }
        old
    }

    pub fn resolver(&self) -> Option<&Resolver> {
        self.resolver.as_ref()
    }
    pub fn resolver_mut(&mut self) -> Option<&mut Resolver> {
        self.resolver.as_mut()
    }

    pub fn resolve_value(&mut self, registry: &Registry, overrides: &Attrs) -> ResultValue {
        match &mut self.resolver {
            Some(r) => r.read(
                Some(registry),
                &self.attrs,
                overrides,
                Some(&mut self.value),
            ),
            None => Ok(self.value.clone()),
        }
    }
}

#[cfg(test)]
mod tests;

impl BagNode {
    pub(crate) fn with_resolved_value<T>(
        &mut self,
        registry: &Registry,
        read: impl FnOnce(&mut Value) -> Result<T, ResolverError>,
    ) -> Result<T, ResolverError> {
        let mut temporary;
        let v = if let Some(resolver) = self.resolver.as_mut() {
            temporary = resolver.read(
                Some(registry),
                &self.attrs,
                &Attrs::new(),
                Some(&mut self.value),
            )?;
            if !resolver.0.options.read_only {
                &mut self.value
            } else {
                resolver.0.cached.as_deref_mut().unwrap_or(&mut temporary)
            }
        } else {
            &mut self.value
        };
        read(v)
    }

    /// The list branch of Python `get_value(_query_string=...)`: `?a`, `?a&b`
    /// or a bare `?` (empty list: all attributes).
    fn read_attributes(&mut self, parsed_qs: &[Value]) -> ResultValue {
        fn get(attrs: &mut Attrs, name: &Value) -> ResultValue {
            // Python looks up the decoded item: an item that is not a str
            // matches no attribute.
            match name.as_str().and_then(|name| attrs.get_mut(name)) {
                Some(Value::Resolver(r)) => r.resolve(&Attrs::new()),
                Some(v) => Ok(v.clone()),
                None => Ok(Value::default()),
            }
        }
        let keys: Vec<Value> = if parsed_qs.is_empty() {
            self.attrs.keys().map(|k| Value::from(k.as_str())).collect()
        } else {
            parsed_qs.to_vec()
        };
        let mut resolved = Vec::with_capacity(keys.len());
        for k in &keys {
            resolved.push(get(&mut self.attrs, k)?);
        }
        if parsed_qs.is_empty() {
            // bare '?' -> dict
            return Ok(Value::Object(
                keys.iter()
                    .map(|k| k.as_str().unwrap_or_default().to_owned())
                    .zip(resolved)
                    .collect(),
            ));
        }
        if keys.len() == 1 {
            // ?a -> scalar
            return Ok(resolved.remove(0));
        }
        // ?a&b -> tuple
        Ok(Value::List(resolved))
    }

    fn read_query(
        &mut self,
        registry: &Registry,
        query: Option<&str>,
        overrides: &Attrs,
    ) -> ResultValue {
        let Some(query) = query else {
            return self.resolve_value(registry, overrides);
        };
        let parsed_qs = crate::tytx_decode_text(registry, &format!("{query}::QS"))
            .map_err(ResolverError::Query)?;
        match parsed_qs {
            Value::List(parsed_qs) => self.read_attributes(&parsed_qs),
            Value::Object(parsed_qs) => {
                // Dict -> kwargs for resolver
                if self.resolver.is_none() {
                    return Err(ResolverError::Query(
                        "cannot use kwargs syntax without resolver".into(),
                    ));
                }
                let mut params = overrides.clone();
                params.extend(parsed_qs);
                self.resolve_value(registry, &params)
            }
            _ => unreachable!("from_qs gives a list or a dict"),
        }
    }
}

impl Bag {
    /// Read a path, loading intermediate branch resolvers and attribute resolvers.
    /// The final resolver receives overrides only for this read.
    pub fn resolve_item_with(
        &mut self,
        registry: &Registry,
        path: &str,
        overrides: &Attrs,
    ) -> Result<Option<Value>, ResolverError> {
        if path.is_empty() {
            return Ok(Some(Value::Bag(self.clone())));
        }
        let (path, query) = path
            .split_once('?')
            .map_or((path, None), |(p, q)| (p, Some(q)));
        self.resolve_segments(registry, &crate::bag::split_path(path), query, overrides)
    }

    pub fn resolve_item(
        &mut self,
        registry: &Registry,
        path: &str,
    ) -> Result<Option<Value>, ResolverError> {
        self.resolve_item_with(registry, path, &Attrs::new())
    }

    fn resolve_segments(
        &mut self,
        registry: &Registry,
        segments: &[String],
        query: Option<&str>,
        overrides: &Attrs,
    ) -> Result<Option<Value>, ResolverError> {
        let Some((first, rest)) = segments.split_first() else {
            return Ok(None);
        };
        let Some(index) = self.node_index(first) else {
            return Ok(None);
        };
        let node = self.nodes.content_mut(index);
        if rest.is_empty() {
            return node.read_query(registry, query, overrides).map(Some);
        }
        node.with_resolved_value(registry, |v| match v {
            Value::Bag(branch) => branch.resolve_segments(registry, rest, query, overrides),
            _ => Ok(None),
        })
    }
}
