//! Contract: the `.tytxl` parity fixtures of tests/fixtures/tytxl.
//!
//! Python `tests/spec/test_tytxl_fixtures.py` and the registrations of
//! `tests/tytxl_fixtures.py`. The README of the fixture folder describes each
//! group. Every Bag library runs the same three groups on its own copy of the
//! folder.
//!
//! Rust has no signing: a signed case is read without the key, and the
//! tokens stay unchanged (fixture README, "Decode parity").
use std::path::{Path, PathBuf};

use genro_bag::genro_tytx::{
    from_tytx_iter, register_subtype, Encoded, Registry, Transport, Value as TytxValue,
};
use genro_bag::{register_bag, register_bag_type, Bag, BagClass, Value};
use sha2::{Digest, Sha256};

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tytxl")
}

/// The registry of genro-bag with the fixture classes (Python
/// `fixture_registrations`).
fn registry() -> Registry {
    let mut registry = Registry::default();
    register_bag(&mut registry).unwrap();
    for name in ["FixtureSource", "FixturePage"] {
        register_subtype(
            &mut registry,
            "X",
            BagClass::subclass(name, "X").cls(),
            None,
        )
        .unwrap();
    }
    let typed = BagClass::subclass("FixtureTyped", "FIXTYPED");
    register_bag_type(&mut registry, &typed).unwrap();
    register_subtype(&mut registry, "FIXTYPED", typed.cls(), None).unwrap();
    let typed_page = BagClass::subclass("FixtureTypedPage", "FIXTYPED");
    register_subtype(&mut registry, "FIXTYPED", typed_page.cls(), None).unwrap();
    registry
}

fn cases() -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(fixture_dir().join("cases.json")).unwrap()).unwrap()
}

fn read_text(name: &str) -> String {
    String::from_utf8(std::fs::read(fixture_dir().join(name)).unwrap()).unwrap()
}

/// Python `io.StringIO(text)`: lines split on LF only, LF kept.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive('\n')
}

/// Python `folder_hash()`: the fixture README, "Folder hash".
fn folder_hash() -> String {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                let relative = path.strip_prefix(root).unwrap();
                let name = relative
                    .components()
                    .map(|c| c.as_os_str().to_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push((name, path));
            }
        }
    }
    let root = fixture_dir();
    let mut files = Vec::new();
    walk(&root, &root, &mut files);
    files.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut hasher = Sha256::new();
    for (name, path) in files {
        let data = std::fs::read(path).unwrap();
        hasher.update(name.as_bytes());
        hasher.update(b"\n");
        hasher.update(data.len().to_string().as_bytes());
        hasher.update(b"\n");
        hasher.update(&data);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Return (meta, bag) of each block of a case, read from its to_tytx inputs.
fn expected_blocks(registry: &Registry, case: &serde_json::Value) -> Vec<(Option<Value>, Bag)> {
    case["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| {
            let bag = Bag::from_tytx(
                registry,
                &Encoded::from(read_text(block["input"].as_str().unwrap()).as_str()),
                Transport::Json,
                true,
            )
            .unwrap();
            let meta = block.get("meta").map(|meta| {
                let raw = genro_bag::genro_tytx::json_loads(meta.to_string()).unwrap();
                Value::from(from_tytx_iter(registry, [raw]).next().unwrap().unwrap())
            });
            (meta, bag)
        })
        .collect()
}

fn read_blocks(registry: &Registry, text: &str) -> Vec<(Option<Value>, Bag)> {
    Bag::read_tytxl_blocks(registry, lines(text), None, 1)
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn folder_hash_matches() {
    let expected = read_text("../tytxl.sha256");
    assert_eq!(folder_hash(), expected.trim());
}

#[test]
fn byte_parity() {
    let registry = registry();
    let cases = cases();
    let byte = cases["byte"].as_array().unwrap();
    assert_eq!(byte.len(), 15);
    for case in byte {
        let name = case["name"].as_str().unwrap();
        assert!(
            !case["signed"].as_bool().unwrap(),
            "{name}: signed byte case"
        );
        let blocks = expected_blocks(&registry, case);
        let written: String = blocks
            .iter()
            .flat_map(|(meta, bag)| bag.to_tytxl(&registry, meta.as_ref()).unwrap())
            .collect();
        let expected =
            std::fs::read(fixture_dir().join(case["expected"].as_str().unwrap())).unwrap();
        assert_eq!(written.as_bytes(), expected, "{name}");
        let read = read_blocks(&registry, std::str::from_utf8(&expected).unwrap());
        assert_eq!(read, blocks, "{name}");
    }
}

#[test]
fn decode_parity() {
    let registry = registry();
    let cases = cases();
    let decode = cases["decode"].as_array().unwrap();
    assert_eq!(decode.len(), 10);
    for case in decode {
        let name = case["name"].as_str().unwrap();
        let blocks = expected_blocks(&registry, case);
        let read = read_blocks(&registry, &read_text(case["expected"].as_str().unwrap()));
        assert_eq!(read, blocks, "{name}");
    }
}

#[test]
fn errors() {
    let registry = registry();
    let cases = cases();
    let errors = cases["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 16);
    for case in errors {
        let name = case["name"].as_str().unwrap();
        let text = read_text(case["input"].as_str().unwrap());
        let error = if case["reader"] == "from_tytxl" {
            Bag::from_tytxl(&registry, lines(&text), 1).unwrap_err()
        } else {
            let count = case.get("count").map(|c| c.as_u64().unwrap() as usize);
            Bag::read_tytxl_blocks(&registry, lines(&text), count, 1)
                .collect::<Result<Vec<_>, _>>()
                .unwrap_err()
        };
        assert_eq!(error, case["message"].as_str().unwrap(), "{name}");
    }
}

#[test]
fn meta_is_the_typed_value_of_the_header() {
    let registry = registry();
    let (meta, _) = Bag::from_tytxl(&registry, lines(&read_text("byte/meta.tytxl")), 1).unwrap();
    let Some(Value::Object(meta)) = meta else {
        panic!("meta is an object")
    };
    assert!(matches!(meta["at"], Value::Scalar(TytxValue::Date(_))));
}
