use genro_bag::genro_tytx::{
    from_tytx, register_subtype, to_tytx, Encoded, Registry, Transport, Value as TytxValue,
};
use genro_bag::{register_bag, register_bag_type, Bag, BagClass, BagNode, Value};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

/// The registry that Python has after `import genro_bag`.
fn registry() -> Registry {
    let mut registry = Registry::default();
    register_bag(&mut registry).unwrap();
    registry
}

fn read(registry: &Registry, text: &str) -> Result<Bag, String> {
    Bag::from_tytx(registry, &Encoded::from(text), Transport::Json, true)
}

fn write(registry: &Registry, bag: &Bag, compact: bool) -> String {
    bag.to_tytx(registry, Transport::Json, compact)
        .unwrap()
        .cast_str()
}

fn read_msgpack(registry: &Registry, bytes: &[u8]) -> Result<Bag, String> {
    Bag::from_tytx(registry, &Encoded::from(bytes), Transport::Msgpack, true)
}

fn write_msgpack(registry: &Registry, bag: &Bag, compact: bool) -> Vec<u8> {
    match bag.to_tytx(registry, Transport::Msgpack, compact).unwrap() {
        Encoded::Bytes(bytes) => bytes,
        Encoded::Str(_) => panic!("msgpack gives bytes"),
    }
}

#[test]
fn typed_rows_literals_duplicate_branches_and_compact_references() {
    let source = r#"{"rows":[[[],"a.b::D::T","group","::X",{}],[["a.b::D::T"],"v",null,"::X::T",{}],[[],"a.b::D::T",null,"::X",{}],[["a.b::D::T"],"v",null,"12.00::N",{"literal":"::D::T","list":[true,2,{"v":"2024-01-20::D"}]}],[[],"nothing",null,"::NN",{}]]}::JS::X"#;
    let registry = registry();
    let bag = read(&registry, source).unwrap();
    let expected = r#"{"rows":[[[],"a.b::D::T",null,"::X",{}],[["a.b::D::T"],"v",null,"12.00::N",{"literal":"::D::T","list":[true,2,{"v":"2024-01-20::D"}]}],[[],"nothing",null,"::NN",{}]]}::JS::X"#;
    assert_eq!(write(&registry, &bag, false), expected);
    let compact = write(&registry, &bag, true);
    assert!(compact.contains(r#""paths":{"0":["a.b::D::T"]}"#));
    assert_eq!(read(&registry, &compact).unwrap(), bag);
    for compact in [false, true] {
        assert_eq!(
            read_msgpack(&registry, &write_msgpack(&registry, &bag, compact)).unwrap(),
            bag
        );
    }
}

#[test]
fn bag_in_a_plain_container_travels_through_the_registry() {
    // Python: to_tytx({"amount": Decimal("37.50"), "values": [bag, "3"]}).
    let registry = registry();
    let mut record = Bag::new();
    record.set_item("literal", "3::L").unwrap();
    let amount = TytxValue::Decimal(genro_bag::genro_tytx::pystd::decimal_new("37.50").unwrap());
    let fields = Value::Object(
        [
            ("amount".to_owned(), Value::Scalar(amount)),
            (
                "values".to_owned(),
                Value::List(vec![Value::Bag(record), Value::from("3")]),
            ),
        ]
        .into(),
    );
    let encoded = to_tytx(
        &registry,
        &fields.tytx_value(&registry).unwrap(),
        None,
        false,
        false,
        false,
    )
    .unwrap();
    assert_eq!(
        encoded,
        Encoded::from(
            r#"{"amount":"37.50::N","values":["{\"rows\":[[[],\"literal\",null,\"3::L::T\",{}]]}::X","3"]}::JS"#
        )
    );
    let decoded = Value::from(from_tytx(&registry, Some(&encoded), None).unwrap());
    assert_eq!(decoded, fields);
}

#[test]
fn rejects_unknown_parent_subtype_and_incorrect_envelope() {
    let registry = registry();
    for input in [
        r#"{"rows":[[["absent"],"v",null,1,{}]]}::X"#,
        r#"{"rows":[[4,"v",null,1,{}]],"paths":{}}::X"#,
        r#"{"rows":[[[],"v",null,1]]}::X"#,
        r#"{"rows":[],"__cls":"Special"}::X"#,
    ] {
        assert!(read(&registry, input).is_err(), "{input}");
    }
    for bytes in [
        &[0xc7, 2, 4, b'X', b':', 0][..],
        &[0xc8, 0][..],
        &[0xd5, 5, b'X', b':'][..],
    ] {
        assert!(read_msgpack(&registry, bytes).is_err());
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
            let registry = registry();
            let read = |bytes: Vec<u8>| {
                if transport == "json" {
                    read(&registry, std::str::from_utf8(&bytes).unwrap())
                } else {
                    read_msgpack(&registry, &bytes)
                }
            };
            let write = |b: &Bag| -> Result<Vec<u8>, String> {
                if transport == "msgpack" {
                    Ok(write_msgpack(&registry, b, compact))
                } else {
                    Ok(write(&registry, b, compact).into_bytes())
                }
            };
            let mut bag = read(run(py("produce"), &[])).unwrap();
            bag.append_node(BagNode::new("rust", "from Rust::T"));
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
    let registry = registry();
    let data = r#"{"rows":[{"label":"person","value":"2024-01-01::D"}],"root":true}::JS"#;
    let recursive = read(&registry, data).unwrap();
    assert_eq!(
        recursive.get_item_static("rows.r_00.label"),
        Some(Value::from("person"))
    );
    let shallow = Bag::from_tytx(&registry, &Encoded::from(data), Transport::Json, false).unwrap();
    assert!(matches!(
        shallow.get_item_static("rows"),
        Some(Value::List(_))
    ));
    for scalar in ["null", "0", "false", "42::N"] {
        assert!(read(&registry, scalar).is_err());
    }
}

#[test]
fn replaced_branch_ids_are_never_rebound_to_new_content() {
    let input = r#"{"rows":[[[],"a",null,"::X",{}],[["a"],"b",null,"::X",{}],[[],"a",null,"::X",{}],[["a","b"],"v",null,42,{}]]}::X"#;
    let registry = registry();
    assert_eq!(
        write(&registry, &read(&registry, input).unwrap(), false),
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
        let registry = registry();
        assert_eq!(
            write(&registry, &read(&registry, input).unwrap(), false).as_bytes(),
            python_result
        );
        assert_eq!(js_result, raw.as_bytes());
    }
}

#[test]
fn subclass_registry_multiple_suffixes_and_inherited_classes() {
    let mut registry = registry();
    let page = BagClass::subclass("Page", "X");
    register_subtype(&mut registry, "X", page.cls(), None).unwrap();
    let source = BagClass::subclass("Source", "CUSTOM");
    register_bag_type(&mut registry, &source).unwrap();
    register_subtype(&mut registry, "CUSTOM", source.cls(), None).unwrap();
    let extended = BagClass::subclass("Extended", "CUSTOM");
    register_subtype(&mut registry, "CUSTOM", extended.cls(), None).unwrap();
    let data = r#"{"rows":[[[],"branch",null,"::CUSTOM",{}],[["branch"],"base",null,"::CUSTOM",{"__cls":"Source"}],[[],"plain",null,"::X",{}],[[],"sibling",null,"::X",{"__cls":"Page"}]],"__cls":"Extended"}::CUSTOM"#;
    assert!(read(&self::registry(), data).is_err());
    let bag = read(&registry, data).unwrap();
    assert_eq!(bag.wire_class(), &extended);
    assert_eq!(
        bag.get_node("branch")
            .unwrap()
            .value
            .as_bag()
            .unwrap()
            .wire_class(),
        &extended
    );
    assert_eq!(
        bag.get_node("branch.base")
            .unwrap()
            .value
            .as_bag()
            .unwrap()
            .wire_class(),
        &source
    );
    assert_eq!(
        bag.get_node("plain")
            .unwrap()
            .value
            .as_bag()
            .unwrap()
            .wire_class(),
        &BagClass::default()
    );
    assert_eq!(
        bag.get_node("sibling")
            .unwrap()
            .value
            .as_bag()
            .unwrap()
            .wire_class(),
        &page
    );
    assert_eq!(write(&registry, &bag, false), data);
    for compact in [true, false] {
        let packed = write_msgpack(&registry, &bag, compact);
        assert_eq!(read_msgpack(&registry, &packed).unwrap(), bag);
    }
    let bad = r#"{"rows":[[[],"v",null,1,{"__cls":"Page"}]]}::X"#;
    assert!(read(&registry, bad).is_err());
    assert!(register_bag_type(&mut registry, &BagClass::subclass("Date", "D")).is_err());
}

#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn subclass_round_trip_python_rust_js_rust_python() {
    let python = std::env::var("GENRO_BAG_PYTHON").expect("set GENRO_BAG_PYTHON");
    let js = std::env::var("GENRO_BAG_JS").expect("set GENRO_BAG_JS");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/interop");
    let mut registry = registry();
    let source = BagClass::subclass("Source", "X");
    register_subtype(&mut registry, "X", source.cls(), None).unwrap();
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
                    read(&registry, std::str::from_utf8(bytes).unwrap()).unwrap()
                } else {
                    read_msgpack(&registry, bytes).unwrap()
                };
                assert_eq!(bag.wire_class(), &source);
                if transport == "json" {
                    write(&registry, &bag, compact).into_bytes()
                } else {
                    write_msgpack(&registry, &bag, compact)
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
    let registry = registry();
    let plain = read(&registry, wire).unwrap();
    assert_eq!(
        plain.to_json(&registry, false).unwrap(),
        r#"[{"label": "\u03b1", "value": [{"label": "dup", "value": "word::N", "attr": {"a": "\u2600"}, "tag": "tag"}], "attr": {}}]"#
    );
    assert_eq!(
        plain.to_json(&registry, true).unwrap(),
        r#"[{"label":"α","value":[{"label":"dup","value":"word::N","attr":{"a":"☀"},"tag":"tag"}],"attr":{}}]"#
    );
    let typed = read(
        &registry,
        r#"{"rows":[[[],"price",null,"12.50::N",{"changed":"2025-05-21::D"}]]}::JS::X"#,
    )
    .unwrap();
    let output = typed.to_json(&registry, true).unwrap();
    assert_eq!(
        output,
        r#"[{"label":"price","value":"12.50::N","attr":{"changed":"2025-05-21::D"}}]::JS"#
    );
    assert!(typed.to_json(&registry, false).is_err());
    assert_eq!(
        Bag::from_json(&registry, &output, true)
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
    let registry = registry();
    for data in [typed, plain] {
        let bag = read(&registry, data).unwrap();
        let expected = bag.to_json(&registry, true).unwrap();
        assert_eq!(expected.as_bytes(), reference(data, "typed"));
        let mut node = Command::new("node");
        node.arg(scripts.join("tytx.mjs"))
            .args([&js, "records", "false"]);
        assert_eq!(expected.as_bytes(), run(node, data.as_bytes()));
    }
    assert_eq!(
        read(&registry, plain)
            .unwrap()
            .to_json(&registry, false)
            .unwrap()
            .as_bytes(),
        reference(plain, "untyped")
    );
}

#[test]
fn bag_serializer_error_goes_up_through_genro_tytx() {
    // Python: the exception of _to_tytx_payload goes up through to_tytx.
    let registry = registry();
    let mut nested = Bag::new();
    nested.set_item("v?__cls", "Page").unwrap();
    let value = Value::List(vec![Value::Bag(nested)]);
    let error = to_tytx(
        &registry,
        &value.tytx_value(&registry).unwrap(),
        None,
        false,
        false,
        false,
    )
    .unwrap_err();
    assert!(error.to_string().contains("__cls"), "{error}");
    let mut outer = Bag::new();
    outer.set_item("values", value).unwrap();
    assert!(outer.to_tytx(&registry, Transport::Json, false).is_err());
}
