use genro_bag::{Bag, BagNode, Value};
use serde_json::json;
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

#[test]
fn typed_rows_literals_duplicate_branches_and_compact_references() {
    let source = r#"{"rows":[[[],"a.b::D::T","group","::X",{}],[["a.b::D::T"],"v",null,"::X::T",{}],[[],"a.b::D::T",null,"::X",{}],[["a.b::D::T"],"v",null,"12.00::N",{"literal":"::D::T","list":[true,2,{"v":"2024-01-20::D"}]}],[[],"nothing",null,"::NN",{}]]}::JS::X"#;
    let bag = Bag::from_tytx(source).unwrap();
    let expected = r#"{"rows":[[[],"a.b::D::T",null,"::X",{}],[["a.b::D::T"],"v",null,"12.00::N",{"literal":"::D::T","list":[true,2,{"v":"2024-01-20::D"}]}],[[],"nothing",null,"::NN",{}]]}::JS::X"#;
    assert_eq!(bag.to_tytx().unwrap(), expected);
    let compact = bag.to_tytx_compact().unwrap();
    assert!(compact.contains(r#""paths":{"0":["a.b::D::T"]}"#));
    assert_eq!(Bag::from_tytx(&compact).unwrap(), bag);
    for compact in [false, true] {
        assert_eq!(
            Bag::from_tytx_msgpack(&bag.to_tytx_msgpack(compact).unwrap()).unwrap(),
            bag
        );
    }
}

#[test]
fn envelope_fields_round_trip_through_the_bag_codec() {
    let mut record = Bag::new();
    record.set_item("literal", "3::L").unwrap();
    let bag = Value::Bag(record);
    let fields = json!({"amount":"37.50::N","values":[bag.to_wire_value().unwrap(), "3::L::T"]});
    let decoded = Value::from_wire_value(&fields).unwrap();
    assert_eq!(decoded.to_wire_value().unwrap(), fields);
    let Value::Object(attrs) = decoded else {
        panic!("expected named fields")
    };
    assert_eq!(attrs["values"], Value::List(vec![bag, Value::from("3::L")]));
    assert_eq!(
        attrs["amount"],
        Value::Typed {
            text: "37.50".into(),
            dtype: "N".into()
        }
    );
}

#[test]
fn rejects_unknown_parent_subtype_and_incorrect_envelope() {
    for input in [
        r#"{"rows":[[["absent"],"v",null,1,{}]]}::X"#,
        r#"{"rows":[[4,"v",null,1,{}]],"paths":{}}::X"#,
        r#"{"rows":[[[],"v",null,1]]}::X"#,
        r#"{"rows":[],"__cls":"Special"}::X"#,
    ] {
        assert!(Bag::from_tytx(input).is_err(), "{input}");
    }
    for bytes in [
        &[0xc7, 2, 4, b'X', b':', 0][..],
        &[0xc8, 0][..],
        &[0xd5, 5, b'X', b':'][..],
    ] {
        assert!(Bag::from_tytx_msgpack(bytes).is_err());
    }
}

fn run(mut command: Command, input: &[u8]) -> Vec<u8> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}

/// GENRO_BAG_PYTHON is the Python reference environment's interpreter.
/// GENRO_BAG_JS is the checked-out genro-bag-js project with npm dependencies.
#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn python_rust_javascript_rust_python() {
    let python = std::env::var("GENRO_BAG_PYTHON").expect("set GENRO_BAG_PYTHON");
    let js = std::env::var("GENRO_BAG_JS").expect("set GENRO_BAG_JS");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/interop");
    for transport in ["json", "msgpack"] {
        for compact in [false, true] {
            let flag = compact.to_string();
            let py = |action: &str| {
                let mut cmd = Command::new(&python);
                cmd.env("PYTHONDONTWRITEBYTECODE", "1")
                    .arg(scripts.join("tytx.py"))
                    .args([action, transport, &flag]);
                cmd
            };
            let read = |bytes: Vec<u8>| {
                if transport == "json" {
                    Bag::from_tytx(std::str::from_utf8(&bytes).unwrap())
                } else {
                    Bag::from_tytx_msgpack(&bytes)
                }
            };
            let write = |b: &Bag| {
                if transport == "msgpack" {
                    b.to_tytx_msgpack(compact)
                } else if compact {
                    b.to_tytx_compact().map(String::into_bytes)
                } else {
                    b.to_tytx().map(String::into_bytes)
                }
            };
            let mut bag = read(run(py("produce"), &[])).unwrap();
            bag.append_node(BagNode::new("rust", Value::Scalar(json!("from Rust::T"))));
            let mut node = Command::new("node");
            node.arg(scripts.join("tytx.mjs"))
                .args([&js, transport, &flag]);
            let back = read(run(node, &write(&bag).unwrap())).unwrap();
            run(py("check"), &write(&back).unwrap());
        }
    }
}

#[test]
fn generic_tytx_is_data_not_a_flattened_bag() {
    let data = r#"{"rows":[{"label":"person","value":"2024-01-01::D"}],"root":true}::JS"#;
    let recursive = Bag::from_tytx(data).unwrap();
    assert_eq!(
        recursive.get_item_static("rows.r_00.label"),
        Some(Value::Scalar(json!("person")))
    );
    let shallow = Bag::from_tytx_with_options(data, false).unwrap();
    assert!(matches!(
        shallow.get_item_static("rows"),
        Some(Value::List(_))
    ));
    for scalar in ["null", "0", "false", "42::N"] {
        assert!(Bag::from_tytx(scalar).is_err());
    }
}

#[test]
fn replaced_branch_ids_are_never_rebound_to_new_content() {
    let input = r#"{"rows":[[[],"a",null,"::X",{}],[["a"],"b",null,"::X",{}],[[],"a",null,"::X",{}],[["a","b"],"v",null,42,{}]]}::X"#;
    assert_eq!(
        Bag::from_tytx(input).unwrap().to_tytx().unwrap(),
        r#"{"rows":[[[],"a",null,"::X",{}]]}::X"#
    );
}

#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn duplicate_tytx_labels_follow_python() {
    let python = std::env::var("GENRO_BAG_PYTHON").expect("set GENRO_BAG_PYTHON");
    let js = std::env::var("GENRO_BAG_JS").expect("set GENRO_BAG_JS");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/interop");
    let raw = r#"{"rows":[[[],"dup",null,"first",{}],[[],"between",null,0,{}],[[],"dup",null,"last",{}]]}::X"#;
    let compact = r#"{"rows":[[null,"dup",null,"first",{}],[null,"between",null,0,{}],[null,"dup",null,"last",{}]],"paths":{}}::X"#;
    for input in [raw, compact] {
        let mut py = Command::new(&python);
        py.env("PYTHONDONTWRITEBYTECODE", "1")
            .arg(scripts.join("tytx.py"))
            .args(["duplicates", "json", "false"]);
        let python_result = run(py, input.as_bytes());
        let mut node = Command::new("node");
        node.arg(scripts.join("tytx.mjs"))
            .args([&js, "duplicates", "false"]);
        let js_result = run(node, input.as_bytes());
        assert_eq!(
            Bag::from_tytx(input).unwrap().to_tytx().unwrap().as_bytes(),
            python_result
        );
        assert_eq!(js_result, raw.as_bytes());
    }
}

#[test]
fn subclass_registry_multiple_suffixes_and_inherited_classes() {
    use genro_bag::wire::BagTypes;
    let mut types = BagTypes::default();
    types.register_subtype("X", "Page").unwrap();
    types.register_type("CUSTOM", "Source").unwrap();
    types.register_subtype("CUSTOM", "Extended").unwrap();
    let data = r#"{"rows":[[[],"branch",null,"::CUSTOM",{}],[["branch"],"base",null,"::CUSTOM",{"__cls":"Source"}],[[],"plain",null,"::X",{}],[[],"sibling",null,"::X",{"__cls":"Page"}]],"__cls":"Extended"}::CUSTOM"#;
    assert!(Bag::from_tytx(data).is_err());
    let bag = types.from_tytx(data, true).unwrap();
    assert_eq!(bag.wire_class().name(), "Extended");
    assert_eq!(bag.to_tytx().unwrap(), data);
    for compact in [true, false] {
        let packed = bag.to_tytx_msgpack(compact).unwrap();
        assert_eq!(types.from_tytx_msgpack(&packed).unwrap(), bag);
    }
    let bad = r#"{"rows":[[[],"v",null,1,{"__cls":"Page"}]]}::X"#;
    assert!(types.from_tytx(bad, true).is_err());
    assert!(types.register_type("D", "Date").is_err());
}

#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn subclass_round_trip_python_rust_js_rust_python() {
    use genro_bag::wire::BagTypes;
    let python = std::env::var("GENRO_BAG_PYTHON").expect("set GENRO_BAG_PYTHON");
    let js = std::env::var("GENRO_BAG_JS").expect("set GENRO_BAG_JS");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/interop");
    let mut types = BagTypes::default();
    types.register_subtype("X", "Source").unwrap();
    for transport in ["json", "msgpack"] {
        for compact in [true, false] {
            let flag = compact.to_string();
            let py = |action: &str| {
                let mut cmd = Command::new(&python);
                cmd.env("PYTHONDONTWRITEBYTECODE", "1")
                    .arg(scripts.join("tytx.py"))
                    .args([action, transport, &flag]);
                cmd
            };
            let convert = |bytes: &[u8]| {
                let bag = if transport == "json" {
                    types
                        .from_tytx(std::str::from_utf8(bytes).unwrap(), true)
                        .unwrap()
                } else {
                    types.from_tytx_msgpack(bytes).unwrap()
                };
                assert_eq!(bag.wire_class().name(), "Source");
                if transport == "json" {
                    if compact {
                        bag.to_tytx_compact()
                    } else {
                        bag.to_tytx()
                    }
                    .unwrap()
                    .into_bytes()
                } else {
                    bag.to_tytx_msgpack(compact).unwrap()
                }
            };
            let mut node = Command::new("node");
            node.arg(scripts.join("tytx.mjs"))
                .args([&js, &format!("class-{transport}"), &flag]);
            let back = run(node, &convert(&run(py("produce-class"), &[])));
            run(py("check-class"), &convert(&back));
        }
    }
}

#[test]
#[allow(deprecated)]
fn node_record_json_and_unmarked_input_follow_the_distinct_python_contracts() {
    let wire = r#"{"rows":[[[],"α",null,"::X",{}],[["α"],"dup","tag","word::N::T",{"a":"☀"}]]}::X"#;
    let plain = Bag::from_tytx(wire).unwrap();
    assert_eq!(
        plain.to_json_untyped().unwrap(),
        r#"[{"label": "\u03b1", "value": [{"label": "dup", "value": "word::N", "attr": {"a": "\u2600"}, "tag": "tag"}], "attr": {}}]"#
    );
    assert_eq!(
        plain.to_json().unwrap(),
        r#"[{"label":"α","value":[{"label":"dup","value":"word::N","attr":{"a":"☀"},"tag":"tag"}],"attr":{}}]"#
    );
    let typed = Bag::from_tytx(
        r#"{"rows":[[[],"price",null,"12.50::N",{"changed":"2025-05-21::D"}]]}::JS::X"#,
    )
    .unwrap();
    let output = typed.to_json().unwrap();
    assert_eq!(
        output,
        r#"[{"label":"price","value":"12.50::N","attr":{"changed":"2025-05-21::D"}}]::JS"#
    );
    assert!(typed.to_json_untyped().is_err());
    assert_eq!(
        Bag::from_json(&output)
            .unwrap()
            .get_item_static("r_00.label"),
        Some(Value::from("price"))
    );
}

#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn structured_json_matches_reference_exports() {
    let python = std::env::var("GENRO_BAG_PYTHON").expect("set GENRO_BAG_PYTHON");
    let js = std::env::var("GENRO_BAG_JS").expect("set GENRO_BAG_JS");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/interop");
    let typed = r#"{"rows":[[[],"α",null,"::X",{}],[["α"],"value","line","1.25::N",{"date":"2025-05-21::D"}]]}::JS::X"#;
    let plain =
        r#"{"rows":[[[],"odd",null,"::X",{}],[["odd"],"α",null,"🐍",{"value":["☀",true]}]]}::X"#;
    let reference = |data: &str, mode: &str| {
        let mut cmd = Command::new(&python);
        cmd.env("PYTHONDONTWRITEBYTECODE", "1")
            .arg(scripts.join("tytx.py"))
            .args(["records", mode, "false"]);
        run(cmd, data.as_bytes())
    };
    for data in [typed, plain] {
        let bag = Bag::from_tytx(data).unwrap();
        let expected = bag.to_json().unwrap();
        assert_eq!(expected.as_bytes(), reference(data, "typed"));
        let mut node = Command::new("node");
        node.arg(scripts.join("tytx.mjs"))
            .args([&js, "records", "false"]);
        assert_eq!(expected.as_bytes(), run(node, data.as_bytes()));
    }
    assert_eq!(
        Bag::from_tytx(plain)
            .unwrap()
            .to_json_untyped()
            .unwrap()
            .as_bytes(),
        reference(plain, "untyped")
    );
}
