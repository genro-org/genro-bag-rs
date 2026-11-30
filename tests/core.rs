use genro_bag::{Attrs, Bag, BagNode, QueryCell, QueryOptions, Value, WriteOptions};
use serde_json::json;

/// The registry that Python has after `import genro_bag`.
fn registry() -> genro_bag::genro_tytx::Registry {
    let mut registry = genro_bag::genro_tytx::Registry::default();
    genro_bag::register_bag(&mut registry).unwrap();
    registry
}

/// The JSON value of a native TYTX value, for the traces that compare JSON.
fn json_of(value: &genro_bag::genro_tytx::Value) -> serde_json::Value {
    serde_json::from_slice(&genro_bag::genro_tytx::json_dumps(value).unwrap()).unwrap()
}

/// A Decimal value. genro-tytx holds it in a rust_decimal.
fn decimal(text: &str) -> Value {
    Value::Scalar(genro_bag::genro_tytx::Value::Decimal(
        genro_bag::genro_tytx::pystd::decimal_new(text).unwrap(),
    ))
}

#[test]
fn nested_selectors_preserve_types_and_autopromote_scalars() {
    let mut b = Bag::new();
    b.set_item("a", "initial").unwrap();
    b.set_item("a.first.value", 1).unwrap();
    b.set_item("a.first?id", 3).unwrap();
    b.set_item("a.second", "3").unwrap();
    b.set_item("a.second?id", "3").unwrap();
    assert_eq!(b.get_item_static("a.#0.#0"), Some(1.into()));
    assert_eq!(b.get_item_static("a.#id=3::L.value"), None);
    assert_eq!(b.get_item_static("a.#id=3"), Some("3".into()));
    assert_eq!(b.get_node("a.#=3").unwrap().label, "second");
    assert!(!b.contains("a.first.value?missing"));
    assert!(b.set_item("a.#0", 5).is_err());
}

#[test]
fn literal_labels_and_dotted_paths_preserve_python_lookup_and_order() {
    let mut b = Bag::from_nodes(vec![
        BagNode::new("a.b", 1),
        BagNode::new("middle", 2),
        BagNode::new("a.b", 3),
    ]);
    assert_eq!(b.keys().collect::<Vec<_>>(), ["a.b", "middle"]);
    assert_eq!(b.get_item_static("a.b"), None);
    assert_eq!(b.get_node_segments(&["a.b"]).unwrap().value, 3.into());
    b.set_item(r"a\.b", 4).unwrap();
    assert_eq!(b.get_item_static(r"a\.b"), Some(4.into()));
    assert_eq!(b.get_node("#2").unwrap().label, r"a\.b");
    b.set_item_with(
        "first",
        0,
        WriteOptions {
            position: "<",
            ..Default::default()
        },
    )
    .unwrap();
    b.set_item_with(
        "second",
        1,
        WriteOptions {
            position: ">first",
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        b.keys().collect::<Vec<_>>(),
        ["first", "second", "a.b", "middle", r"a\.b"]
    );
}

#[test]
fn assigning_attributes_preserves_unrelated_attributes_and_value() {
    let mut b = Bag::new();
    b.set_item("x", 1).unwrap();
    b.set_item("x?a&b", json!([2, 3])).unwrap();
    b.set_item("x?c", 4).unwrap();
    b.set_item("x?b", Value::default()).unwrap();
    assert!(b.contains("x?a&c"));
    assert!(!b.contains("x?a&b"));
    assert_eq!(
        b.get_item_static("x?a&b&c"),
        Some(json!([2, null, 4]).into())
    );
    assert_eq!(b.get_item_static("x?"), Some(json!({"a":2,"c":4}).into()));
    assert!(b.set_item("x?a&b", json!([1])).is_err());
    assert_eq!(b.get_item_static("x"), Some(1.into()));
    let attrs = Attrs::from([("d".to_owned(), 5.into())]);
    b.set_item_with(
        "x",
        7,
        WriteOptions {
            attrs: Some(attrs),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!b.contains("x?a"));
    assert_eq!(b.get_item_static("x?d"), Some(5.into()));
}

#[test]
fn native_ingestion_query_order_and_projection() {
    let mut b = Bag::from_value(
        json!({"invoice":{"lines":[{"price":2},{"price":3}]},"a.b":false}).into(),
        true,
    )
    .unwrap();
    assert_eq!(
        b.get_item_static("invoice.lines.r_01.price"),
        Some(3.into())
    );
    assert!(b.fill_from(0.into(), true).is_err());
    let rows = b.query("invoice.lines:#p,#v.price", QueryOptions::default());
    assert_eq!(
        rows,
        vec![
            vec![QueryCell::owned("r_00"), QueryCell::owned(2)],
            vec![QueryCell::owned("r_01"), QueryCell::owned(3)],
        ]
    );
    assert_eq!(
        b.query_where(
            "invoice:#p",
            QueryOptions {
                deep: true,
                branch: false,
                limit: Some(1),
                ..Default::default()
            },
            |_| true
        ),
        vec![vec![QueryCell::owned("lines.r_00.price")]]
    );
    assert_eq!(
        b.get_leaves_static()
            .into_iter()
            .map(|(p, _)| p)
            .collect::<Vec<_>>(),
        [
            "invoice.lines.r_00.price",
            "invoice.lines.r_01.price",
            "a.b"
        ]
    );
    let lines = b.get_node("invoice.lines").unwrap().value.as_bag().unwrap();
    assert_eq!(
        lines.get_node_by_value("price", &3.into()).unwrap().label,
        "r_01"
    );
}

#[test]
fn recursive_attribute_search_uses_reference_order() {
    let mut b = Bag::new();
    b.set_item("branch.deep?match", "yes").unwrap();
    b.set_item("sibling?match", "yes").unwrap();
    assert_eq!(
        b.get_node_by_attr("match", None, false, false)
            .unwrap()
            .label,
        "sibling"
    );
    assert_eq!(
        b.get_node_by_attr("match", Some(&"YES".into()), true, true)
            .unwrap()
            .label,
        "deep"
    );
}

#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn core_path_and_query_trace_matches_python_and_javascript() {
    let mut b = Bag::new();
    b.set_item("rows.a.count", 2).unwrap();
    b.set_item("rows.b.count", 4).unwrap();
    b.set_item("rows.a?id", 1).unwrap();
    b.set_item("rows.b?id", "1").unwrap();
    b.set_item("rows.a?unit&caption", json!(["kg", "first"]))
        .unwrap();
    b.set_item("rows.a?caption", Value::default()).unwrap();
    b.set_item_with(
        "title",
        "",
        WriteOptions {
            position: "<",
            ..Default::default()
        },
    )
    .unwrap();
    let popped = b.pop("rows.b.count").unwrap();
    fn native(v: Value) -> serde_json::Value {
        match v {
            Value::Scalar(j) => json_of(&j),
            Value::List(items) => serde_json::Value::Array(items.into_iter().map(native).collect()),
            _ => panic!("unexpected non-scalar/list in trace"),
        }
    }
    let result = json!([
        b.keys().collect::<Vec<_>>(),
        native(
            b.get_item(&registry(), "rows.#id=1.count")
                .unwrap()
                .unwrap_or_default()
        ),
        native(b.get_item(&registry(), "rows.#1?id").unwrap().unwrap()),
        native(b.get_item(&registry(), "rows.a?unit&id").unwrap().unwrap()),
        b.query("rows:#k", Default::default())
            .into_iter()
            .map(|r| match r.into_iter().next().unwrap() {
                QueryCell::Value(v) => native(*v),
                _ => unreachable!(),
            })
            .collect::<Vec<_>>(),
        b.get_leaves_static()
            .into_iter()
            .map(|(path, v)| (path, native(v.clone())))
            .collect::<Vec<_>>(),
        native(popped)
    ]);
    let py = std::env::var("GENRO_BAG_PYTHON").expect("set GENRO_BAG_PYTHON");
    let js = std::env::var("GENRO_BAG_JS").expect("set GENRO_BAG_JS");
    for (program, args) in [
        (py, vec!["tests/interop/core.py"]),
        ("node".into(), vec!["tests/interop/core.mjs", &js]),
    ] {
        let out = std::process::Command::new(program)
            .args(args)
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
            result
        );
    }
}

#[test]
fn stable_sort_and_strict_sums_keep_nulls_and_decimal_precision() {
    let mut b = Bag::new();
    for (label, score) in [
        ("n1", None),
        ("high", Some(10)),
        ("n2", None),
        ("zero", Some(0)),
    ] {
        b.set_item(label, "row").unwrap();
        if let Some(score) = score {
            b.set_item(&format!("{label}?score"), score).unwrap();
        }
    }
    b.sort(&registry(), "#a.score:a").unwrap();
    assert_eq!(b.keys().collect::<Vec<_>>(), ["n1", "n2", "zero", "high"]);
    b.sort(&registry(), "#a.score:D").unwrap();
    assert_eq!(b.keys().collect::<Vec<_>>(), ["high", "zero", "n1", "n2"]);
    assert_eq!(b.sum("#a.score", false).unwrap(), 10.into());
    assert!(b.sum("#a.score", true).unwrap().is_null());
    b.set_item("n2?score", "invalid").unwrap();
    assert!(b.sum("#a.score", true).is_err());
    let mut b = Bag::new();
    b.set_item("x", decimal("0.10")).unwrap();
    b.set_item("y", decimal("0.20")).unwrap();
    assert_eq!(b.sum("#v", true).unwrap(), decimal("0.30"));
    // The sum keeps Python's default context: 28 significant digits.
    b.set_item("big", decimal("999999999999999999999999999.7"))
        .unwrap();
    assert_eq!(
        b.sum("#v", true).unwrap(),
        decimal("1000000000000000000000000000")
    );
    // A rust_decimal holds at most 28 digits. Python Decimal holds more.
    assert!(genro_bag::genro_tytx::pystd::decimal_new("9999999999999999999999999999.9").is_err());
}

#[test]
fn numeric_sort_keeps_large_integers_distinct_without_float_rounding() {
    let mut b = Bag::new();
    b.set_item("hi", 9007199254740993u64).unwrap();
    b.set_item("lo", 9007199254740992f64).unwrap();
    b.set_item("negative", -1).unwrap();
    b.sort(&registry(), "#v").unwrap();
    assert_eq!(b.keys().collect::<Vec<_>>(), ["negative", "lo", "hi"]);
    let mut mixed = Bag::new();
    mixed.set_item("b", "one").unwrap();
    mixed.set_item("a", 1).unwrap();
    assert!(mixed.sort(&registry(), "#v").is_err());
    assert_eq!(mixed.keys().collect::<Vec<_>>(), ["b", "a"]);
}

#[test]
fn traversal_is_static_and_dynamic_leaves_read_each_uncached_node_once() {
    use genro_bag::resolver::{Resolver, ResolverOptions};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let resolver = Resolver::callback(ResolverOptions::default(), move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        let mut child = Bag::new();
        child.set_item("leaf", 7).unwrap();
        Ok(child.into())
    });
    let mut b = Bag::new();
    b.set_item("branch", Value::Resolver(resolver)).unwrap();
    assert_eq!(
        b.traverse().map(|n| n.label.as_str()).collect::<Vec<_>>(),
        ["branch"]
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        b.get_leaves(&registry()).unwrap(),
        [("branch.leaf".into(), 7.into())]
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
#[ignore = "requires the reference Python checkout"]
fn numeric_reductions_and_sort_trace_matches_python() {
    let mut results = Vec::new();
    // genro-tytx holds an int in an i64 and a Decimal in 28 digits: the
    // values beyond these limits have no Rust counterpart.
    for vals in [
        vec![decimal("0.10"), decimal("0.20")],
        vec![decimal("999999999999999999999999999.7"), decimal("0.30")],
        vec![Value::default(), 4.into()],
    ] {
        let b = Bag::from_nodes(
            vals.into_iter()
                .enumerate()
                .map(|(i, v)| BagNode::new(format!("v{i}"), v))
                .collect(),
        );
        let v = b.sum("#v", true).unwrap();
        results.push(match v {
            Value::Scalar(v @ genro_bag::genro_tytx::Value::Decimal(_)) => json!(v.to_string()),
            v if v.is_null() => json!("None"),
            _ => panic!("unexpected result"),
        });
    }
    let mut data = Bag::from_nodes(vec![
        BagNode::new("first", Value::default()),
        BagNode::new("max", 9007199254740993u64),
        BagNode::new("second", Value::default()),
        BagNode::new("float", 9007199254740992f64),
    ]);
    for spec in ["#v:a", "#v:D"] {
        data.sort(&registry(), spec).unwrap();
        results.push(json!(data.keys().collect::<Vec<_>>()));
    }
    let out = std::process::Command::new(std::env::var("GENRO_BAG_PYTHON").unwrap())
        .arg("tests/interop/core_numbers.py")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap(),
        json!(results)
    );
}

#[test]
fn nonfinite_and_unrepresentable_aggregates_fail_without_losing_values() {
    let mut b = Bag::new();
    b.set_item("x", f64::NAN).unwrap();
    assert!(!b.get_item_static("x").unwrap().is_null());
    assert!(b.sum("#v", false).is_err());
    b.set_item("x", f64::MAX).unwrap();
    b.set_item("y", f64::MAX).unwrap();
    assert!(b.sum("#v", true).is_err());
    b.pop("y");
    // Python accepts these exponents. A rust_decimal cannot hold them.
    for text in ["1e2147483647", "1e-2147483648"] {
        assert!(genro_bag::genro_tytx::pystd::decimal_new(text).is_err());
    }
    b.set_item("x", decimal("1E-28")).unwrap();
    b.set_item("y", decimal("79228162514264337593543950335"))
        .unwrap();
    assert!(b.sum("#v", true).is_err());
}
