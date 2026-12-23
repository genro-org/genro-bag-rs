# Compatibility target and evidence

The target is full compatibility with Python Genro Bag. Compare JavaScript on the same public operation, and record any difference. This was the owner's explicit choice on 2026-11-27, “Seguire Python nei casi divergenti e documentare le differenze con JS”. The local starting references for the live tests were `genro-bag` fc127ef, `genro-bag-js` 57e5a4d and `genro-tytx` db3ff4e. These identify tested revisions, not dependency pins.

| Area | Evidence in the Rust repository | Open contracts to check against upstream |
| --- | --- | --- |
| Nodes and paths | Ordered nodes, selector and attribute reads, mutations, nested values and removal. See `tests/core.rs`. | Parent and root navigation, borrowed node identity after detachment, subtrees shared by multiple parents, and the remaining construction and ingestion cases. |
| Queries | Coverage in `tests/core.rs` for inspection, lookup, static and dynamic leaves, stable multi-key ordering and sums over integers and finite decimals. | Qualify every query, traversal, projection and update option against the Python query and population suites, including dynamic resolver reads and Python-only options. |
| Events | Event kinds and path lists, before/after data, attribute differences, subscription replacement, fired writes, child-first delivery and nested transaction notifications. See `tests/events.rs` and `tests/core.rs`. | Upstream BagNode-level subscribers, in-place mutation through node handles, reentrant callback ordering and all async/reactive contracts. |
| Resolvers | Callback cache modes, declared inputs, one-off reads, retry policies, readonly storage, class registry, opaque wire descriptors, UUID and environment resolvers. See `src/resolver` and `tests/resolver.rs`. | File, directory, URL and OpenAPI resolvers, signed descriptor verification, specialized loading and invalidation, and the full Python resolver specifications. |
| TYTX | The `genro-tytx` crate encodes and decodes every TYTX value. Cross-runtime producers and consumers for JSON and MessagePack, path-based rows, typed values, nested data, resolver descriptors and named Bag subtypes. See `tests/wire.rs`. | Exhaustively check malformed input and limits, scalar precision and temporal operations, generic MessagePack input, and runtime behavior of registered Bag subclasses. |
| XML and other formats | Document root and legacy GenRoBag envelope, typed legacy values, repeated tag labels, ordinary XML fragments, pretty indentation, explicit closing tags, entity escaping and structured JSON read/write semantics. See `tests/xml.rs` and `tests/wire.rs`. | Python's complete XML options, namespace and legacy-format matrices, mixed content, subtype codecs and host-specific imports/exports. |

## Measured runtime differences

- Repeated logical labels in TYTX rows: Python updates the original position; JavaScript can retain both rows. Rust follows Python. Repeated *XML* element names are a distinct case and receive unique Bag labels.
- Ordinary XML document: Python retains the outer element; JavaScript starts at its children. Rust retains the outer element; the `GenRoBag` envelope is unwrapped.
- The base resolver's default readonly policy differs. The zero-cache Python base loader leaves the stored node value untouched after reading; the JavaScript base loader writes the result there. Rust follows the Python base rule. Callback resolver defaults are tested separately.
- UUID generation: Rust and Python honor the requested UUID version (1 or 4). The tested JS resolver always returns version 4.
- Escaped dots in a path and typed values in attribute selectors differ between the Python and JavaScript checkouts. The Rust core tests distinguish escaped path parsing from literal-key ingestion.

## TYTX through genro-tytx

The crate depends on the `genro-tytx` crate, as Python `genro-bag` depends on Python `genro-tytx`. The Python reference for this structure is `genro-bag` fc127ef and `genro-tytx` db3ff4e. The crate needs a genro-tytx crate whose `Serializer` gets the registry and returns a Result (`Fn(&Registry, &Value) -> Result<String>`).

| Python | Rust |
| --- | --- |
| `genro_bag/__init__.py`: `_register_type(Bag, "X", ...)` and `_set_subtype_dict` | `register_bag` |
| `_decode_bag_payload` | `decode_bag_payload` |
| test helper `register_bag_type(cls)` | `register_bag_type` |
| `bag/_serialize.py`: `to_tytx`, `_to_tytx_payload`, `_tytx_rows`, `_wire_value`, `_node_flattener`, `to_tytxl` | `src/bag/serialize.rs`: `Bag::to_tytx`, `Bag::to_tytx_payload`, `Bag::tytx_rows`, `Bag::wire_value`, `Bag::node_flattener`, `Bag::to_tytxl` |
| `bag/_serialize.py`: `to_json`, `_node_to_json_dict` | `Bag::to_json`, `Bag::node_to_json_dict` |
| `bag/_parse.py`: `from_tytx`, `_from_tytx_payload`, `from_tytxl`, `read_tytxl_blocks`, `from_json` | `src/bag/parse.rs`: `Bag::from_tytx`, `Bag::from_tytx_payload`, `Bag::from_tytxl`, `Bag::read_tytxl_blocks`, `Bag::from_json` |
| `bag/_parse.py`: `_TytxRowLoader`, `_TytxlBlockReader`, `_read_tytxl_block`, `_read_tytxl_blocks` | `src/bag/parse.rs`: `TytxRowLoader`, `TytxlBlockReader`, `read_tytxl_block`, `read_tytxl_blocks` |
| `_tytxl_wire.py` | `src/tytxl_wire.rs` |
| `bag/_populate.py`: `_append_literal` | `append_literal` |
| `_subtype_wire.py` | `src/subtype_wire.rs` |
| `_resolver_wire.py`: `encode_resolver`, `decode_resolver`, `encode_attrs`, `decode_attrs` | `src/resolver_wire.rs` |
| `bagnode.py`: `from_tytx(f"{_query_string}::QS")` | `BagNode::read_query` |
| `resolvers/env_resolver.py`: `tytx_decode(f"{value}::{dtype}")` | `Resolver::environment` |

These rules apply:

- A Bag value holds the native values of genro-tytx. `Value::Scalar` holds a `genro_tytx::Value`. It never holds a list, a dict or a Bag. `Value::Bag`, `Value::List` and `Value::Object` hold these, so that a nested Bag stays owned and mutable.
- The registry is an instance. Python uses one module-level registry. Every Rust function that reads TYTX text or writes it takes the registry as its first argument: the TYTX and JSON functions, `from_xml`, the reads that decode a query string or convert a resolver result into a Bag (`get_item`, `resolve_item`, `resolve_item_with`, `resolve_value`, `get_leaves`, `sort`), and `Resolver::environment`.
- The "X" serializer calls `Bag::to_tytx_payload` with the registry that genro-tytx gives it, as the Python lambda calls `_to_tytx_payload`. Its error goes up through `genro_tytx::to_tytx`.
- A Bag class is a `BagClass`: a genro-tytx `TypeKey` and a TYTX suffix. Rust has no Bag subclasses.

## Differences that come from genro-tytx

The `genro-tytx` crate lists its differences from Python in its README. These differences have an effect on Bag values:

- An int is an i64. A larger int on the wire is an error. A sum above the i64 range is an error. Python gives a larger int.
- A Decimal is a rust_decimal with at most 28 digits. A Decimal with more digits or with a large exponent is an error. A sum that has no rust_decimal value is an error.
- A decoded datetime is in UTC. Its original UTC offset is not kept.
- `From<serde_json::Value>`, `From<u64>` and `From<usize>` give a float for an integer above the i64 range.

## Differences that come from the Rust structure

- An EnvResolver keeps a copy of the registry that it gets at construction. Python `load()` reads the module-level registry at each read. A type registered after the construction is not in the copy.
- Python `from_tytx` reads the class of its caller from a context variable. That class changes the result only for a class of a "replacement." module. Rust always reads with the Bag class.
- Python takes `sign_key` and `expires_in` in the TYTX and `.tytxl` functions. Rust does not sign resolver payloads. A signed token stays opaque.
- Python `to_tytxl` yields the lines. Rust returns them in a `Vec`. Python `from_tytxl` and `read_tytxl_blocks` also take async iterables. Rust has no async readers.
- Rust `json_dumps` is Python `json.dumps` with `ensure_ascii` and `separators`. The `.tytxl` lines use it, not the JSON engine of genro-tytx: Python writes them with `json.dumps`, and the engine writes the float `1e16` where Python writes `1e+16`.
- Rust refuses a parent path with more than 128 labels. A deeper tree overflows the stack of the recursive Bag functions.
- The old Rust envelope codec (`Value::to_wire_value`, `Value::from_wire_value`) is removed. Python has no counterpart. To put a Bag value in a TYTX envelope, use `Value::tytx_value` and `genro_tytx::to_tytx`. A literal string with "::" in an envelope is not quoted, as in Python. Only the Bag rows quote it.

## Behaviour that changed to follow Python

- An XML attribute value goes through `genro_tytx::from_tytx`. A JSON-like text gives its JSON value: "123" gives an int and "true" gives a bool.
- The query string of a read goes through `genro_tytx::from_tytx` as one `::QS` value. A value such as `true` or `5` gives a bool or an int.
- `to_xml` writes Python `str(value)` of a typed value. A datetime gives `2025-01-01 10:00:00+00:00`, not the wire text.

## Full-parity acceptance

Use the upstream Python `tests/spec` and subtype tests and the JavaScript contract and cross-language suites as the inventory. For each applicable public case, record either a passing Rust behavioral comparison or an explicit runtime divergence with the Python result verified. Portability of a wire descriptor does not by itself demonstrate the behavior of the corresponding executable class. Passing the current Rust suite establishes only the cases it exercises.

### GenRoBag documents

`Bag::to_legacy_xml()` emits one GenRoBag root and Python legacy type markers.
The ordinary `to_xml()` method still emits fragments. The cross-runtime test
passes Python documents through Rust and compares typed Python values and
the fragments read by JavaScript. JS 0.15.0 reads the wrapper and emits
fragments with type attributes. It does not emit the enclosing document.
Binary, compound scalar and custom values are outside this XML writer.
