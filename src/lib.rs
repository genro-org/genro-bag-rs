#![doc = include_str!("../README.md")]
mod bag;
pub mod events;
pub mod resolver;
pub mod resolver_wire;
pub mod subtype_wire;
pub use bag::{Attrs, Bag, BagError, BagNode, QueryCell, QueryOptions, Value, WriteOptions};
pub use subtype_wire::BagClass;
pub mod xml;
/// The genro-tytx crate that this crate uses for TYTX.
pub use genro_tytx;

use std::sync::Arc;

use genro_tytx::{
    get_subtype_dict, register_type, set_subtype_dict, Error, Registry, Serializer, TypeKey,
    Value as TytxValue,
};

// Bag is a TYTX custom type under suffix "X", its historical GenroPy datatype.
// This makes a Bag carried inside a plain dict or list value survive to_tytx /
// from_tytx round-trips, and it is what turns the "::X" branch-node marker into
// a real Bag when Bag::from_tytx reads back its own rows.
//
// Python registers the type in the module-level genro_tytx registry when
// genro_bag is imported. Rust has no global state: `register_bag` registers
// the type in the `Registry` that the caller owns.

/// Python `_decode_bag_payload(data)`: the deserializer of the "X" type.
///
/// Python reads the class of the caller of `from_tytx` from a context
/// variable (`_decode_bag_class`). That class changes the result only for a
/// class of a "replacement." module. Rust has no Bag subclasses, so the class
/// is always Bag.
pub fn decode_bag_payload(registry: &Registry, data: &str) -> genro_tytx::Result<TytxValue> {
    let bag =
        Bag::from_tytx_payload(registry, &BagClass::default(), data).map_err(Error::ValueError)?;
    Ok(TytxValue::Custom(bag.wire_class().cls(), Arc::new(bag)))
}

/// Python `lambda bag: bag._to_tytx_payload()`: the serializer of a Bag type.
///
/// A genro-tytx serializer gets no registry and cannot fail. Python
/// `_to_tytx_payload` needs the registry and can raise. So `Value::tytx_value`
/// calls `Bag::to_tytx_payload` with the registry before the TYTX encoding.
/// It hands over the payload as the object of the custom value, and this
/// serializer returns it.
fn bag_payload_serializer() -> Serializer {
    Arc::new(|bag: &TytxValue| match bag {
        TytxValue::Custom(_, payload) => payload
            .downcast_ref::<String>()
            .expect("a Bag reaches genro-tytx as the payload from Value::tytx_value")
            .clone(),
        other => panic!("the Bag serializer received a {} value", other.type_name()),
    })
}

/// Register Bag as the TYTX type "X" and add "Bag" to its subtype dictionary.
///
/// Python runs these two statements in `genro_bag/__init__.py` when the
/// module is imported. They have no name there.
pub fn register_bag(registry: &mut Registry) -> genro_tytx::Result<()> {
    register_type(
        registry,
        TypeKey::of::<Bag>(),
        "X",
        bag_payload_serializer(),
        Arc::new(decode_bag_payload),
        false,
    )?;
    // Bag is the base class of the "X" type: its name must be in the subtype
    // dictionary like every subclass that travels as "::X" with a __cls name.
    let suffix = BagClass::default().suffix().to_owned();
    let mut subtypes = get_subtype_dict(registry, &suffix);
    subtypes.insert("Bag".to_owned(), TypeKey::of::<Bag>());
    set_subtype_dict(registry, &suffix, subtypes);
    Ok(())
}

/// Register a Bag class with a suffix of its own.
///
/// Python test helper `register_bag_type(cls)` in tests/test_typed_branches.py:
/// `register_type(cls, cls.__tytx_suffix__, lambda bag: bag._to_tytx_payload(),
/// cls._from_tytx_payload)`.
pub fn register_bag_type(registry: &mut Registry, cls: &BagClass) -> genro_tytx::Result<()> {
    let decoder_class = cls.clone();
    register_type(
        registry,
        cls.cls(),
        cls.suffix(),
        bag_payload_serializer(),
        Arc::new(move |registry: &Registry, data: &str| {
            let bag = Bag::from_tytx_payload(registry, &decoder_class, data)
                .map_err(Error::ValueError)?;
            Ok(TytxValue::Custom(bag.wire_class().cls(), Arc::new(bag)))
        }),
        false,
    )
}

/// A registry with Bag registered, for the functions that read TYTX text
/// without a registry argument: from_xml, the query string of a read, the
/// inline Bag of a resolver and EnvResolver.
///
/// Python reads the module-level registry in these places. Rust builds the
/// registry that Python has after `import genro_bag`. A class added by the
/// application is not in it.
pub(crate) fn bag_registry() -> Registry {
    let mut registry = Registry::default();
    register_bag(&mut registry).expect("the default registry has no X type");
    registry
}

/// Python `from_tytx(text)` with the module-level registry, for the functions
/// that use `bag_registry`.
pub(crate) fn tytx_decode_text(text: &str) -> Result<Value, String> {
    genro_tytx::from_tytx(
        &bag_registry(),
        Some(&genro_tytx::Encoded::Str(text.to_owned())),
        None,
    )
    .map(Value::from)
    .map_err(|e| e.to_string())
}
