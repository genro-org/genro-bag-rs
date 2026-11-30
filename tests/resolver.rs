use genro_bag::resolver::{CachePolicy, Resolver, ResolverOptions};
use genro_bag::{Attrs, Bag, BagNode, Value};
use serde_json::{json, Value as Json};

/// The registry that Python has after `import genro_bag`.
fn registry() -> genro_bag::genro_tytx::Registry {
    let mut registry = genro_bag::genro_tytx::Registry::default();
    genro_bag::register_bag(&mut registry).unwrap();
    registry
}

/// The JSON value of a native TYTX value, for the traces that compare JSON.
fn json_of(value: &genro_bag::genro_tytx::Value) -> Json {
    serde_json::from_slice(&genro_bag::genro_tytx::json_dumps(value).unwrap()).unwrap()
}
use std::sync::{Arc, Mutex};

fn trace(read_only: bool) -> Json {
    let calls: Arc<Mutex<Vec<Json>>> = Arc::default();
    let recorded = calls.clone();
    let resolver = Resolver::callback(
        ResolverOptions {
            cache: CachePolicy::Forever,
            read_only,
            parameters: Attrs::from([("n".into(), json!(1).into())]),
        },
        move |kw| {
            let Value::Scalar(n) = &kw["n"] else {
                panic!("expected a JSON integer");
            };
            recorded.lock().unwrap().push(json_of(n));
            Ok(kw["n"].clone())
        },
    );
    let mut node = BagNode::new("value", Json::Null);
    node.set_resolver(Some(resolver));
    let mut bag = Bag::from_nodes(vec![node]);
    let mut values = vec![bag.resolve_item(&registry(), "value").unwrap().unwrap()];
    bag.get_node_mut("value")
        .unwrap()
        .attrs
        .insert("ui".into(), json!(true).into());
    values.push(bag.resolve_item(&registry(), "value").unwrap().unwrap());
    bag.get_node_mut("value")
        .unwrap()
        .attrs
        .insert("n".into(), json!(2).into());
    for path in ["value", "value?n=8::L", "value"] {
        values.push(bag.resolve_item(&registry(), path).unwrap().unwrap());
    }
    values.push(bag.get_node("value").unwrap().value.clone());
    bag.get_node_mut("value")
        .unwrap()
        .resolver_mut()
        .unwrap()
        .reset();
    values.push(bag.resolve_item(&registry(), "value").unwrap().unwrap());
    let scalars = values
        .into_iter()
        .map(|v| {
            if let Value::Scalar(s) = v {
                json_of(&s)
            } else {
                panic!("expected scalar")
            }
        })
        .collect::<Vec<_>>();
    let calls = calls.lock().unwrap();
    json!([scalars, *calls])
}

#[test]
fn resolver_observable_trace() {
    let expected = json!([1, 1, 2, 8, 2, 2, 2]);
    assert_eq!(trace(false), json!([expected, [1, 2, 8, 2]]));
    assert_eq!(trace(true), json!([[1, 1, 2, 8, 2, null, 2], [1, 2, 8, 2]]));
}

#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn callback_trace_matches_python_and_javascript() {
    let expected = json!([trace(false), trace(true)]);
    let py = std::env::var("GENRO_BAG_PYTHON").expect("set GENRO_BAG_PYTHON");
    let js = std::env::var("GENRO_BAG_JS").expect("set GENRO_BAG_JS");
    for (program, args) in [
        (py, vec!["tests/interop/resolver.py"]),
        ("node".into(), vec!["tests/interop/resolver.mjs", &js]),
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
            serde_json::from_slice::<Json>(&out.stdout).unwrap(),
            expected
        );
    }
}

#[test]
fn branch_resolvers_and_attribute_resolvers_reuse_their_own_cache() {
    let calls = Arc::new(Mutex::new(0));
    let count = calls.clone();
    let options = ResolverOptions {
        cache: CachePolicy::Forever,
        ..Default::default()
    };
    let mut inner = BagNode::new("leaf", Json::Null);
    inner.set_resolver(Some(Resolver::callback(options.clone(), move |_| {
        *count.lock().unwrap() += 1;
        Ok(json!("leaf").into())
    })));
    inner.attrs.insert(
        "description".into(),
        Value::Resolver(Resolver::callback(options.clone(), |_| {
            Ok(json!("ok").into())
        })),
    );
    let mut outer = BagNode::new("outer", Json::Null);
    outer.set_resolver(Some(Resolver::callback(options, move |_| {
        Ok(Value::Bag(Bag::from_nodes(vec![inner.clone()])))
    })));
    let mut bag = Bag::from_nodes(vec![outer]);
    assert_eq!(
        bag.resolve_item(&registry(), "outer.leaf?description")
            .unwrap(),
        Some(json!("ok").into())
    );
    assert_eq!(*calls.lock().unwrap(), 0);
    for _ in 0..2 {
        assert_eq!(
            bag.resolve_item(&registry(), "outer.leaf").unwrap(),
            Some(json!("leaf").into())
        );
    }
    assert_eq!(*calls.lock().unwrap(), 1);
}

#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn base_resolver_uses_python_readonly_default_where_js_differs() {
    let mut n = BagNode::new("value", Json::Null);
    n.set_resolver(Some(Resolver::from_loader(
        CachePolicy::Never,
        None,
        Attrs::new(),
        |_| Ok(json!(42).into()),
    )));
    let Value::Scalar(dynamic) = n.resolve_value(&registry(), &Attrs::new()).unwrap() else {
        unreachable!()
    };
    let Value::Scalar(static_value) = n.value else {
        unreachable!()
    };
    let rust = json!([json_of(&dynamic), json_of(&static_value)]);
    let py = std::env::var("GENRO_BAG_PYTHON").expect("set GENRO_BAG_PYTHON");
    let js = std::env::var("GENRO_BAG_JS").expect("set GENRO_BAG_JS");
    for (program, args, expected) in [
        (py, vec!["tests/interop/resolver.py", "base"], rust),
        (
            "node".into(),
            vec!["tests/interop/resolver.mjs", &js, "base"],
            json!([42, 42]),
        ),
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
            serde_json::from_slice::<Json>(&out.stdout).unwrap(),
            expected
        );
    }
}

#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn native_uuid_versions_and_cache_match_python() {
    use genro_bag::resolver::UuidVersion;
    let mut rust = vec![];
    for v in [UuidVersion::V4, UuidVersion::V1] {
        let mut r = Resolver::uuid(v);
        let Value::Scalar(genro_bag::genro_tytx::Value::Str(first)) =
            r.resolve(&Attrs::new()).unwrap()
        else {
            panic!("UUID")
        };
        let parsed = uuid::Uuid::parse_str(&first).unwrap();
        let Value::Scalar(genro_bag::genro_tytx::Value::Str(second)) =
            r.resolve(&Attrs::new()).unwrap()
        else {
            panic!("UUID")
        };
        r.reset();
        let Value::Scalar(genro_bag::genro_tytx::Value::Str(third)) =
            r.resolve(&Attrs::new()).unwrap()
        else {
            panic!("UUID")
        };
        rust.push(json!([
            parsed.get_version_num(),
            first == second,
            first != third
        ]));
    }
    let py = std::env::var("GENRO_BAG_PYTHON").expect("set GENRO_BAG_PYTHON");
    let js = std::env::var("GENRO_BAG_JS").expect("set GENRO_BAG_JS");
    for (program, args, expected) in [
        (py, vec!["tests/interop/resolver.py", "uuid"], json!(rust)),
        (
            "node".into(),
            vec!["tests/interop/resolver.mjs", &js, "uuid"],
            json!([[4, true, true], [4, true, true]]),
        ),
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
            serde_json::from_slice::<Json>(&out.stdout).unwrap(),
            expected
        );
    }
}
