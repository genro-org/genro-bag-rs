# genro-bag-rs

A native Rust implementation of Genro Bag, developed alongside `genro-bag` and `genro-bag-js`. The compatibility target includes data structure, addressing, mutation events, resolvers and serialization. Python is the reference whenever the two existing implementations disagree. The Rust API uses ownership and explicit errors. See [compatibility status](COMPATIBILITY.md) for the current evidence and outstanding contracts.

```rust
use genro_bag::{Bag, Value};

let mut cart = Bag::new();
cart.set_item("order.quantity", 3)?;
let payload = cart.to_tytx()?;
let mut restored = Bag::from_tytx(&payload)?;
assert_eq!(restored.get_item("order.quantity")?, Some(Value::from(3)));
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Verification

Run `cargo test` for Rust tests. For the three-language suite, use the sibling Python checkout with its dependencies installed and the JavaScript checkout with its npm dependencies installed. From this directory:

```sh
export GENRO_BAG_PYTHON="$(cd ../genro-bag && pwd)/.venv/bin/python"
export GENRO_BAG_JS="$(cd ../genro-bag-js && pwd)"
export PYTHONPATH="$(cd ../genro-bag/src && pwd):$(cd ../genro-tytx/src && pwd)"
cargo test -- --include-ignored
```

The interoperability tests run the actual sibling implementations. They compare logical outcomes as well as data exchanged across runtimes. The crate runs independently of Gramlot and its HTTP, PageStore and WebSocket adapters.
