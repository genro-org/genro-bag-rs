# Compatibility target and evidence

The target is full compatibility with Python Genro Bag. Compare JavaScript on the same public operation, and record any difference. This was the owner's explicit choice on 2026-11-27, “Seguire Python nei casi divergenti e documentare le differenze con JS”. The local starting references for the live tests were `genro-bag` fc127ef, `genro-bag-js` 57e5a4d and `genro-tytx` db3ff4e. These identify tested revisions, not dependency pins.

| Area | Evidence in the Rust repository | Open contracts to check against upstream |
| --- | --- | --- |
| Nodes and paths | Ordered nodes, selector and attribute reads, mutations, nested values and removal. See `tests/core.rs`. | Parent and root navigation, borrowed node identity after detachment, subtrees shared by multiple parents, and the remaining construction and ingestion cases. |
| Queries | Coverage in `tests/core.rs` for inspection, lookup, static and dynamic leaves, stable multi-key ordering and sums over integers and finite decimals. | Qualify every query, traversal, projection and update option against the Python query and population suites, including dynamic resolver reads and Python-only options. |
| Events | Event kinds and path lists, before/after data, attribute differences, subscription replacement, fired writes, child-first delivery and nested transaction notifications. See `tests/events.rs` and `tests/core.rs`. | Upstream BagNode-level subscribers, in-place mutation through node handles, reentrant callback ordering and all async/reactive contracts. |
| Resolvers | Callback cache modes, declared inputs, one-off reads, retry policies, readonly storage, class registry, opaque wire descriptors, UUID and environment resolvers. See `src/resolver` and `tests/resolver.rs`. | File, directory, URL and OpenAPI resolvers, signed descriptor verification, specialized loading and invalidation, and the full Python resolver specifications. |
| TYTX | Cross-runtime producers and consumers for JSON and MessagePack, compact and path-based rows, typed values, nested data, resolver descriptors and named Bag subtypes. See `tests/wire.rs`. | Exhaustively check malformed input and limits, scalar precision and temporal operations, generic MessagePack input, and runtime behavior of registered Bag subclasses. |
| XML and other formats | Document root and legacy GenRoBag envelope, typed legacy values, repeated tag labels, ordinary XML fragments, pretty indentation, explicit closing tags, entity escaping and structured JSON read/write semantics. See `tests/xml.rs` and `tests/wire.rs`. | Python's complete XML options, namespace and legacy-format matrices, mixed content, subtype codecs and host-specific imports/exports. |

## Measured runtime differences

- Repeated logical labels in TYTX rows: Python updates the original position; JavaScript can retain both rows. Rust follows Python. Repeated *XML* element names are a distinct case and receive unique Bag labels.
- Ordinary XML document: Python retains the outer element; JavaScript starts at its children. Rust retains the outer element; the `GenRoBag` envelope is unwrapped.
- The base resolver's default readonly policy differs. The zero-cache Python base loader leaves the stored node value untouched after reading; the JavaScript base loader writes the result there. Rust follows the Python base rule. Callback resolver defaults are tested separately.
- UUID generation: Rust and Python honor the requested UUID version (1 or 4). The tested JS resolver always returns version 4.
- Escaped dots in a path and typed values in attribute selectors differ between the Python and JavaScript checkouts. The Rust core tests distinguish escaped path parsing from literal-key ingestion.

## Full-parity acceptance

Use the upstream Python `tests/spec` and subtype tests and the JavaScript contract and cross-language suites as the inventory. For each applicable public case, record either a passing Rust behavioral comparison or an explicit runtime divergence with the Python result verified. Portability of a wire descriptor does not by itself demonstrate the behavior of the corresponding executable class. Passing the current Rust suite establishes only the cases it exercises.
