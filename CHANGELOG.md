# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.2] - 2026-12-30

### Changed

- Index literal labels when a Bag grows beyond eight nodes. Reads preserve
  node order, duplicate handling and the priority of labels over selectors.
- Allocate resolver state only for resolver values. Allocate callback maps
  on subscription and release them when the last subscriber is removed.
- Check label lookups, event payloads and serialized Bags against Python and
  JavaScript in CI. See COMPATIBILITY.md for runtime differences.

## [0.2.1] - 2026-12-23

### Added

- `Bag::to_legacy_xml()` writes a complete GenRoBag document with typed
  values, nested Bags and the original labels of XML elements. The existing
  `to_xml()` fragment writer is unchanged.
- Cross-runtime checks cover Python document round trips and JavaScript reads.

## [0.2.0] - 2026-12-13

### Changed

- **Breaking:** `Bag::to_tytx` and `Bag::to_tytx_payload` take no `compact` argument.
  Remove it from the calls. `from_tytx` does not read the `paths` registry of compact rows.
  Parent paths are arrays of labels. To make the text smaller, use compression (gzip).
- `genro-tytx` comes from crates.io (0.1.1).

### Added

- The `.tytxl` format, a port of genro-bag 0.32.0: a Bag as JSON lines.
  A block is a header `{"__cls": ...}`, one row per node, and the end line `{"__totalrows": N}`.
- `Bag::to_tytxl` writes one block. `Bag::from_tytxl` reads one block and
  `Bag::read_tytxl_blocks` reads the blocks of a document. Errors give the line number.
- The `.tytxl` parity fixtures of genro-bag, copied byte for byte.

## 0.1.0 - 2026-11-30

First release.

[Unreleased]: https://github.com/genro-org/genro-bag-rs/compare/v0.2.2...HEAD
[0.2.2]: https://github.com/genro-org/genro-bag-rs/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/genro-org/genro-bag-rs/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/genro-org/genro-bag-rs/compare/v0.1.0...v0.2.0
