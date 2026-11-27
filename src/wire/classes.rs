//! Explicit wire type registration for named Bag subclasses. Rust carries the
//! symbolic class identity as data; no wire name is imported or executed.
use super::Result;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use crate::Bag;

#[derive(Clone, Debug, PartialEq, Eq)]
struct NamedClass {
    suffix: String,
    name: String,
    base: String,
}

/// A Bag's TYTX wire class. The default class is Bag with suffix X.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BagClass(Option<Arc<NamedClass>>);
impl BagClass {
    pub fn suffix(&self) -> &str {
        self.0.as_ref().map_or("X", |c| &c.suffix)
    }
    pub fn name(&self) -> &str {
        self.0.as_ref().map_or("Bag", |c| &c.name)
    }
    fn base(&self) -> &str {
        self.0.as_ref().map_or("Bag", |c| &c.base)
    }
    pub(super) fn marker(&self, parent: Option<&Self>) -> Option<&str> {
        let inherited = parent
            .filter(|p| p.suffix() == self.suffix())
            .map_or(self.base(), Self::name);
        (self.name() != inherited).then(|| self.name())
    }
}

#[derive(Clone, Debug)]
struct Type {
    base: String,
    subtypes: HashSet<String>,
}

#[derive(Clone, Debug)]
pub struct BagTypes {
    types: HashMap<String, Type>,
}
impl Default for BagTypes {
    fn default() -> Self {
        Self {
            types: HashMap::from([(
                "X".into(),
                Type {
                    base: "Bag".into(),
                    subtypes: HashSet::from(["Bag".into()]),
                },
            )]),
        }
    }
}
impl BagTypes {
    pub fn register_type(&mut self, suffix: &str, base: &str) -> Result<()> {
        if suffix.is_empty() || !suffix.bytes().all(|c| c.is_ascii_uppercase()) || base.is_empty() {
            return Err(
                "a TYTX Bag type requires an uppercase suffix and a nonempty base name".into(),
            );
        }
        if self.types.contains_key(suffix)
            || matches!(
                suffix,
                "N" | "D" | "DH" | "DHZ" | "H" | "L" | "R" | "T" | "B" | "NN" | "QS" | "RAW" | "JS"
            )
        {
            return Err(format!("TYTX suffix {suffix} is already registered"));
        }
        self.types.insert(
            suffix.into(),
            Type {
                base: base.into(),
                subtypes: HashSet::from([base.into()]),
            },
        );
        Ok(())
    }
    pub fn register_subtype(&mut self, suffix: &str, name: &str) -> Result<()> {
        let kind = self.types.get_mut(suffix).ok_or("unknown TYTX suffix")?;
        if name.is_empty() || !kind.subtypes.insert(name.into()) {
            return Err("empty or already registered subtype name".into());
        }
        Ok(())
    }
    pub(super) fn contains(&self, suffix: &str) -> bool {
        self.types.contains_key(suffix)
    }
    pub(super) fn class(
        &self,
        suffix: &str,
        marker: Option<&str>,
        parent: Option<&BagClass>,
    ) -> Result<BagClass> {
        let kind = self.types.get(suffix).ok_or("unknown Bag type suffix")?;
        let inherited = parent.filter(|p| p.suffix() == suffix);
        if marker.is_none() {
            if let Some(inherited) = inherited {
                return Ok(inherited.clone());
            }
        }
        let name = marker.unwrap_or(&kind.base);
        if !kind.subtypes.contains(name) {
            return Err(format!("unregistered Bag class {name} for type {suffix}"));
        }
        if suffix == "X" && name == "Bag" {
            return Ok(BagClass::default());
        }
        Ok(BagClass(Some(Arc::new(NamedClass {
            suffix: suffix.into(),
            name: name.into(),
            base: kind.base.clone(),
        }))))
    }
    pub fn bag(&self, suffix: &str, class: Option<&str>) -> Result<Bag> {
        Ok(Bag {
            wire_class: self.class(suffix, class, None)?,
            ..Bag::default()
        })
    }
}
