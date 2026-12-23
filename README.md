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
let payload = cart.to_tytx(&registry, Transport::Json)?;
let mut restored = Bag::from_tytx(&registry, &payload, Transport::Json, true)?;
assert_eq!(restored.get_item(&registry, "order.quantity")?, Some(Value::from(3)));
# Ok::<(), Box<dyn std::error::Error>>(())
```

## GenRoBag XML

Use `bag.to_legacy_xml()?` to save a typed document for Python's
`Bag.from_xml(..., legacy_mode=True)`. Read it with `Bag::from_xml(&registry, &xml)?`.
For ordinary XML fragments, use `bag.to_xml()?`.

## TYTX through genro-tytx

This crate uses the `genro-tytx` crate for TYTX, as Python `genro-bag` uses Python `genro-tytx`. The crate re-exports it as `genro_bag::genro_tytx`.

- A Bag value holds the native values of genro-tytx: Decimal, date, datetime, time, bytes, int, float, bool, str and None. `Value::Scalar` holds a `genro_tytx::Value`.
- `register_bag` registers Bag as the TYTX type "X" in a `genro_tytx::Registry` and adds "Bag" to the subtype dictionary of "X". Python does the same when `genro_bag` is imported.
- The functions that encode or decode TYTX take the registry as their first argument: `Bag::to_tytx`, `Bag::to_tytx_payload`, `Bag::from_tytx`, `Bag::from_tytx_payload`, `Bag::to_json`, `Bag::from_json` and `Bag::from_xml`. The reads that decode a query string or convert a resolver result take it too: `Bag::get_item`, `Bag::resolve_item`, `Bag::resolve_item_with`, `BagNode::resolve_value`, `Bag::get_leaves` and `Bag::sort`. There is no global registry.
- `Resolver::environment` and `ResolverRegistry::register_environment` take the registry and keep a copy of it.
- A Bag subclass is a `BagClass`: a genro-tytx `TypeKey` and a TYTX suffix. `BagClass::subclass("Source", "X")` stands for `class Source(Bag)`. Add it to the subtype dictionary with `genro_tytx::register_subtype`. Register a class with a suffix of its own with `register_bag_type`.
- `Bag::to_tytx` writes parent paths as arrays of labels. It has no compact mode. It keeps the MessagePack transport.
- `Value::tytx_value` gives the genro-tytx value of a Bag value. Use it to put a Bag value in a TYTX envelope with `genro_tytx::to_tytx`. `Value::from(genro_tytx::Value)` reads the decoded value back.

## `.tytxl`: Bag blocks as TYTX Lines

`.tytxl` writes a Bag as JSON Lines: a header `{"__cls":"<name>"}`, one row per node, and a closing `{"__totalrows":N}`. The format is the same in genro-bag, genro-bag-js and genro-bag-rs. The specification is genro-bag `docs/bag/tytxl.md`.

| Python | Rust | Result |
|---|---|---|
| `bag.to_tytxl(meta=None)` | `bag.to_tytxl(&registry, meta)` | the lines of one block, each line ends with LF |
| `Bag.from_tytxl(lines, start_line=1)` | `Bag::from_tytxl(&registry, lines, start_line)` | reads ONE block, returns `(meta, bag)` |
| `Bag.read_tytxl_blocks(lines, count=None, start_line=1)` | `Bag::read_tytxl_blocks(&registry, lines, count, start_line)` | iterator of `Result<(meta, bag)>` |

- `meta` is an `Option<Value>`. It is written as `__meta` only when given. Its values are TYTX-typed.
- `lines` is an iterator of text lines. Split a text on LF only, for example with `text.split_inclusive('\n')` or `BufRead::lines`. Do not split on U+2028 or U+0085: a string value can hold them.
- `from_tytxl` reads the lines up to and including `__totalrows`, and nothing more. Pass `lines.by_ref()` to read the lines that follow.
- `read_tytxl_blocks` with `Some(count)` reads exactly `count` blocks and stops. With `None`, it reads blocks until the end of the input. The iterator ends after an error.
- `start_line` is the number of the first line of `lines` in the document. Error messages start with `line N:`.
- A root of a TYTX suffix other than "X" cannot be written as a block.
- Rust has no signing: a signed resolver token stays opaque. Rust has no async readers. `to_tytxl` returns a `Vec` of lines.

```rust
use genro_bag::genro_tytx::Registry;
use genro_bag::{register_bag, Bag, Value};

let mut registry = Registry::default();
register_bag(&mut registry)?;

let mut bag = Bag::new();
bag.set_item("name", "Alice")?;
let text = bag.to_tytxl(&registry, None)?.concat();
let (meta, restored) = Bag::from_tytxl(&registry, text.split_inclusive('\n'), 1)?;
assert_eq!(meta, None);
assert_eq!(restored.get_item_static("name"), Some(Value::from("Alice")));
# Ok::<(), Box<dyn std::error::Error>>(())
```

The parity fixtures are in `tests/fixtures/tytxl/`, a byte copy of the genro-bag folder. `tests/tytxl_fixtures.rs` checks the folder hash, the byte-parity group, the decode-parity group and the error group.

## Verification

Run `cargo test` for Rust tests. For the three-language suite, use the sibling Python checkout with its dependencies installed and the JavaScript checkout with its npm dependencies installed. From this directory:

```sh
export GENRO_BAG_PYTHON="$(cd ../genro-bag && pwd)/.venv/bin/python"  # needs msgpack
export GENRO_BAG_JS="$(cd ../genro-bag-js && pwd)"
export PYTHONPATH="$(cd ../genro-bag/src && pwd):$(cd ../genro-tytx/src && pwd)"
cargo test -- --include-ignored
```

The interoperability tests run the actual sibling implementations. They compare logical outcomes as well as data exchanged across runtimes. The crate runs independently of Gramlot and its HTTP, PageStore and WebSocket adapters.
