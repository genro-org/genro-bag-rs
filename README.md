# genro-bag-rs

A native Rust implementation of Genro Bag, developed alongside `genro-bag` and `genro-bag-js`. The compatibility target includes data structure, addressing, mutation events, resolvers and serialization. Python is the reference whenever the two existing implementations disagree. The Rust API uses ownership and explicit errors. See [compatibility status](COMPATIBILITY.md) for the current evidence and outstanding contracts.

```rust
use genro_bag::genro_tytx::{Registry, Transport};
use genro_bag::{register_bag, Bag, Value};

// The registry that Python has after `import genro_bag`.
let mut registry = Registry::default();
register_bag(&mut registry)?;

let mut cart = Bag::new();
cart.set_item("order.quantity", 3)?;
let payload = cart.to_tytx(&registry, Transport::Json, false)?;
let mut restored = Bag::from_tytx(&registry, &payload, Transport::Json, true)?;
assert_eq!(restored.get_item(&registry, "order.quantity")?, Some(Value::from(3)));
# Ok::<(), Box<dyn std::error::Error>>(())
```

## TYTX through genro-tytx

This crate uses the `genro-tytx` crate for TYTX, as Python `genro-bag` uses Python `genro-tytx`. The crate re-exports it as `genro_bag::genro_tytx`.

- A Bag value holds the native values of genro-tytx: Decimal, date, datetime, time, bytes, int, float, bool, str and None. `Value::Scalar` holds a `genro_tytx::Value`.
- `register_bag` registers Bag as the TYTX type "X" in a `genro_tytx::Registry` and adds "Bag" to the subtype dictionary of "X". Python does the same when `genro_bag` is imported.
- The functions that encode or decode TYTX take the registry as their first argument: `Bag::to_tytx`, `Bag::to_tytx_payload`, `Bag::from_tytx`, `Bag::from_tytx_payload`, `Bag::to_json`, `Bag::from_json` and `Bag::from_xml`. The reads that decode a query string or convert a resolver result take it too: `Bag::get_item`, `Bag::resolve_item`, `Bag::resolve_item_with`, `BagNode::resolve_value`, `Bag::get_leaves` and `Bag::sort`. There is no global registry.
- `Resolver::environment` and `ResolverRegistry::register_environment` take the registry and keep a copy of it.
- A Bag subclass is a `BagClass`: a genro-tytx `TypeKey` and a TYTX suffix. `BagClass::subclass("Source", "X")` stands for `class Source(Bag)`. Add it to the subtype dictionary with `genro_tytx::register_subtype`. Register a class with a suffix of its own with `register_bag_type`.
- `Value::tytx_value` gives the genro-tytx value of a Bag value. Use it to put a Bag value in a TYTX envelope with `genro_tytx::to_tytx`. `Value::from(genro_tytx::Value)` reads the decoded value back.

## Verification

Run `cargo test` for Rust tests. For the three-language suite, use the sibling Python checkout with its dependencies installed and the JavaScript checkout with its npm dependencies installed. From this directory:

```sh
export GENRO_BAG_PYTHON="$(cd ../genro-bag && pwd)/.venv/bin/python"  # needs msgpack
export GENRO_BAG_JS="$(cd ../genro-bag-js && pwd)"
export PYTHONPATH="$(cd ../genro-bag/src && pwd):$(cd ../genro-tytx/src && pwd)"
cargo test -- --include-ignored
```

The interoperability tests run the actual sibling implementations. They compare logical outcomes as well as data exchanged across runtimes. The crate runs independently of Gramlot and its HTTP, PageStore and WebSocket adapters.
