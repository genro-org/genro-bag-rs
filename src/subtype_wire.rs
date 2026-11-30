//! Wire encoding of Bag subclasses: the `__cls` name, shared by to_tytx and from_tytx.
//!
//! A Bag branch travels as `"::<suffix>"` ("::X" for every Bag subclass that
//! does not register a suffix of its own). Which class of that type it is travels
//! as a symbolic name, looked up in the TYTX subtype dictionary of the suffix
//! (`genro_tytx::get_subtype_dict`): name -> class, the real class name.
//!
//! Where the name goes
//!     A branch carries it in the attributes of its row; a root (the payload of
//!     to_tytx, including a Bag held in an attribute or a plain container value)
//!     carries it at payload level, next to `rows`.
//!
//! When it is written
//!     Only when the class differs from the inherited one. A branch inherits the
//!     class of its parent Bag when both share the suffix, otherwise the class
//!     registered for the suffix; a root inherits the class registered for the
//!     suffix. A tree of plain Bags is therefore unchanged on the wire.
//!
//! Registration
//!     Every class that travels this way is in the subtype dictionary, the base
//!     class included (genro-bag adds `"Bag"`). Whoever adds a subclass reads the
//!     dictionary, adds its entry and sets it again. `__cls` is reserved: a user
//!     attribute with that name is an error.
//!
//! Python finds the class registry in the module-level genro_tytx registry.
//! Rust gets the `Registry` as the first argument.
use std::any::TypeId;

use genro_tytx::{get_subtype_dict, Registry, TypeKey};

use crate::Bag;

pub const CLS_ATTRIBUTE: &str = "__cls";

/// Rust stand-in for a Bag class, Python `type(bag)`.
///
/// Rust has no Bag subclasses. A Bag carries its class as data: the
/// genro-tytx `TypeKey` of the class (Python the class object) and the class
/// attribute `__tytx_suffix__`. The default class is Bag with suffix "X".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BagClass {
    cls: TypeKey,
    tytx_suffix: String,
}
impl Default for BagClass {
    fn default() -> Self {
        Self::new(TypeKey::of::<Bag>(), "X")
    }
}
impl BagClass {
    pub fn new(cls: TypeKey, tytx_suffix: &str) -> Self {
        Self {
            cls,
            tytx_suffix: tytx_suffix.to_owned(),
        }
    }
    /// Python `class <name>(Bag)` with `__tytx_suffix__ = tytx_suffix`. The
    /// class key is the Bag type with the class name.
    pub fn subclass(name: &'static str, tytx_suffix: &str) -> Self {
        Self::new(TypeKey::Custom(TypeId::of::<Bag>(), name), tytx_suffix)
    }
    /// Python the class object: the key of the class in the registry.
    pub fn cls(&self) -> TypeKey {
        self.cls
    }
    /// Python `cls.__name__`.
    pub fn name(&self) -> &'static str {
        self.cls.name()
    }
    /// Python `cls.__tytx_suffix__`.
    pub fn suffix(&self) -> &str {
        &self.tytx_suffix
    }
}

/// Return the class a branch (or, with parent_class None, a root) has without `__cls`.
pub fn get_inherited_class(
    registry: &Registry,
    parent_class: Option<&BagClass>,
    suffix: &str,
) -> Result<BagClass, String> {
    if let Some(parent_class) = parent_class.filter(|p| p.suffix() == suffix) {
        return Ok(parent_class.clone());
    }
    // Python SUFFIX_TO_TYPE[suffix][0]: a KeyError for an unknown suffix.
    let (cls, _) = registry
        .suffix_to_type
        .get(suffix)
        .ok_or_else(|| format!("Unknown TYTX type {suffix:?}"))?;
    Ok(BagClass::new(*cls, suffix))
}

/// Return the symbolic name of a Bag class in the subtype dictionary of its suffix.
pub fn get_subtype_name(registry: &Registry, cls: &BagClass) -> Result<String, String> {
    let suffix = cls.suffix();
    let mut names: Vec<String> = get_subtype_dict(registry, suffix)
        .into_iter()
        .filter(|(_, subtype)| *subtype == cls.cls())
        .map(|(name, _)| name)
        .collect();
    if names.is_empty() {
        return Err(format!(
            "{} is not in the TYTX subtype dictionary of {suffix:?}",
            cls.name()
        ));
    }
    if names.len() > 1 {
        names.sort();
        return Err(format!(
            "{} is in the TYTX subtype dictionary of {suffix:?} under several names: {names:?}",
            cls.name()
        ));
    }
    Ok(names.remove(0))
}

/// Return the Bag class registered under a symbolic name for a suffix.
pub fn get_subtype_class(
    registry: &Registry,
    suffix: &str,
    name: &str,
) -> Result<BagClass, String> {
    let subtypes = get_subtype_dict(registry, suffix);
    let Some(cls) = subtypes.get(name) else {
        return Err(format!(
            "Unknown Bag class {name:?} for TYTX type {suffix:?}"
        ));
    };
    Ok(BagClass::new(*cls, suffix))
}

/// Return the `__cls` value to write for cls, or None when it is the inherited class.
pub fn get_cls_marker(
    registry: &Registry,
    cls: &BagClass,
    inherited: &BagClass,
) -> Result<Option<String>, String> {
    if cls == inherited {
        return Ok(None);
    }
    get_subtype_name(registry, cls).map(Some)
}
