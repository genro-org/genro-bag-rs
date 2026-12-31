//! Explicit adapters for resolver module/class wire identities. Registration
//! performs no class discovery. Only an application-supplied factory can run.
use super::{Resolver, Source};
use crate::{Bag, Value};
use serde_json::{Map, Value as Json};
use std::{collections::HashMap, sync::Arc};

type Factory = dyn Fn(&[Json], &Map<String, Json>) -> Result<Resolver, String> + Send + Sync;

#[derive(Default, Clone)]
pub struct ResolverRegistry {
    classes: HashMap<(String, String), Arc<Factory>>,
}

impl ResolverRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// The factory must construct an inert resolver; I/O belongs in its loader.
    pub fn register<F>(&mut self, module: &str, class: &str, create: F) -> Result<(), String>
    where
        F: Fn(&[Json], &Map<String, Json>) -> Result<Resolver, String> + Send + Sync + 'static,
    {
        if module.is_empty() || class.is_empty() {
            return Err("empty resolver identity".into());
        }
        let entry = self.classes.entry((module.to_owned(), class.to_owned()));
        match entry {
            std::collections::hash_map::Entry::Occupied(_) => {
                Err(format!("resolver {module}.{class} already registered"))
            }
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(Arc::new(create));
                Ok(())
            }
        }
    }

    pub fn decode(&self, wire: &str) -> Result<Resolver, String> {
        let opaque = Resolver::from_wire_string(wire)?;
        self.bind(opaque)
    }

    fn bind(&self, opaque: Resolver) -> Result<Resolver, String> {
        let Source::Opaque(wire) = &opaque.0.source else {
            return Ok(opaque);
        };
        // from_wire_string already validated the description or token syntax.
        let Ok(data) = serde_json::from_str::<Json>(&wire["::RSLV:".len()..]) else {
            return Ok(opaque);
        };
        let key = (
            data["resolver_module"].as_str().unwrap().to_owned(),
            data["resolver_class"].as_str().unwrap().to_owned(),
        );
        let Some(factory) = self.classes.get(&key) else {
            return Ok(opaque);
        };
        let args = data["args"].as_array().map_or(&[][..], Vec::as_slice);
        let mut resolver = factory(args, data["kwargs"].as_object().unwrap())?;
        resolver.attach_description(wire.clone());
        Ok(resolver)
    }

    /// Construct a locally registered resolver and keep its portable constructor arguments.
    pub fn create(
        &self,
        module: &str,
        class: &str,
        args: Vec<Json>,
        kwargs: Map<String, Json>,
    ) -> Result<Resolver, String> {
        if !self.classes.contains_key(&(module.into(), class.into())) {
            return Err(format!("unregistered resolver {module}.{class}"));
        }
        let desc = serde_json::json!({"resolver_module":module,"resolver_class":class,"args":args,"kwargs":kwargs});
        self.decode(&format!("::RSLV:{desc}"))
    }

    /// Explicitly bind inert descriptors in an entire decoded document. If a
    /// factory rejects its parameters, the input Bag is left untouched.
    pub fn bind_bag(&self, bag: &mut Bag) -> Result<(), String> {
        fn walk_bag(
            b: &mut Bag,
            visit: &mut impl FnMut(&mut Resolver) -> Result<(), String>,
        ) -> Result<(), String> {
            for n in b.nodes.iter_mut() {
                if let Some(r) = &mut n.resolver {
                    if matches!(r.0.source, Source::Opaque(_)) {
                        visit(r)?;
                    }
                }
                walk_value(&mut n.value, visit)?;
                for value in n.attrs.values_mut() {
                    walk_value(value, visit)?;
                }
            }
            Ok(())
        }
        fn walk_value(
            v: &mut Value,
            visit: &mut impl FnMut(&mut Resolver) -> Result<(), String>,
        ) -> Result<(), String> {
            match v {
                Value::Resolver(r) if matches!(r.0.source, Source::Opaque(_)) => visit(r)?,
                Value::List(l) => {
                    for v in l {
                        walk_value(v, visit)?
                    }
                }
                Value::Object(m) => {
                    for v in m.values_mut() {
                        walk_value(v, visit)?
                    }
                }
                Value::Bag(b) => walk_bag(b, visit)?,
                _ => {}
            }
            Ok(())
        }
        let mut replacements = Vec::new();
        walk_bag(bag, &mut |r| {
            replacements.push(self.bind(r.clone())?);
            Ok(())
        })?;
        let mut replacements = replacements.into_iter();
        walk_bag(bag, &mut |r| {
            *r = replacements.next().expect("unchanged descriptor order");
            Ok(())
        })
    }
}
