use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicU32, Ordering};

/// The registry that Python has after `import genro_bag`.
fn tytx_registry() -> genro_tytx::Registry {
    let mut registry = genro_tytx::Registry::default();
    crate::register_bag(&mut registry).unwrap();
    registry
}

fn number(n: u32) -> Value {
    Value::from(json!(n))
}
fn node(value: Value) -> BagNode {
    BagNode::new("value", value)
}

#[test]
fn declared_inputs_cache_one_off_and_read_only_are_independent() {
    let mut n = node(number(70));
    let calls = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&calls);
    let opts = ResolverOptions {
        read_only: true,
        cache: CachePolicy::Forever,
        parameters: Attrs::from([("n".into(), number(1))]),
    };
    n.set_resolver(Some(Resolver::callback(opts, move |kw| {
        count.fetch_add(1, Ordering::Relaxed);
        assert!(!kw.contains_key("ui"));
        Ok(kw["n"].clone())
    })));
    n.attrs.insert("ui".into(), number(0));
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()),
        Ok(number(1))
    );
    n.attrs.insert("ui".into(), number(9));
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()),
        Ok(number(1))
    );
    n.attrs.insert("n".into(), number(2));
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()),
        Ok(number(2))
    );
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::from([("n".into(), number(8))])),
        Ok(number(8))
    );
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()),
        Ok(number(2))
    );
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    assert_eq!(n.value, number(70));
    n.resolver_mut().unwrap().reset();
    assert!(n.resolver().unwrap().expired());
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()),
        Ok(number(2))
    );
    assert_eq!(calls.load(Ordering::Relaxed), 4);
}

#[test]
fn writable_rebind_always_reloads_and_stores_without_a_cache_ttl() {
    let mut n = node(number(90));
    let mut resolver = Resolver::callback(
        ResolverOptions {
            cache: CachePolicy::Forever,
            ..Default::default()
        },
        {
            let count = AtomicU32::new(0);
            move |_| Ok(number(1 + count.fetch_add(1, Ordering::Relaxed)))
        },
    );
    assert_eq!(resolver.resolve(&Attrs::new()), Ok(number(1)));
    n.set_resolver(Some(resolver));
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()),
        Ok(number(2))
    );
    assert_eq!(n.value, number(2));
    let mut resolver = n.set_resolver(None).unwrap();
    assert_eq!(resolver.resolve(&Attrs::new()), Ok(number(3)));
    assert_eq!(n.value, number(2));
}

#[test]
fn ttl_expires_only_after_boundary_and_null_can_be_cached() {
    let mut r = Resolver::callback(
        ResolverOptions {
            cache: CachePolicy::Ttl(Duration::from_secs(1)),
            ..Default::default()
        },
        |_| Ok(Value::default()),
    );
    assert!(r.expired());
    r.resolve(&Attrs::new()).unwrap();
    let then = r.0.last_load.as_ref().unwrap().0;
    assert!(!r.expired_at(then + Duration::from_secs(1)));
    assert!(r.expired_at(then + Duration::from_millis(1001)));
    assert_eq!(r.private_cached_value(), Some(&Value::default()));
    assert_eq!(
        CachePolicy::from_seconds(-0.5).unwrap(),
        CachePolicy::Forever
    );
}

#[test]
fn failed_reads_preserve_previous_snapshot_and_retry_the_new_inputs() {
    let mut n = node(number(10));
    let calls = Arc::new(AtomicU32::new(0));
    let count = calls.clone();
    n.set_resolver(Some(Resolver::callback(
        ResolverOptions {
            cache: CachePolicy::Forever,
            parameters: Attrs::from([("value".into(), number(11))]),
            ..Default::default()
        },
        move |args| {
            if count.fetch_add(1, Ordering::Relaxed) == 1 {
                return Err(ResolverError::Load("transient".into()));
            }
            Ok(args["value"].clone())
        },
    )));
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()),
        Ok(number(11))
    );
    n.attrs.insert("value".into(), number(12));
    assert!(n.resolve_value(&tytx_registry(), &Attrs::new()).is_err());
    assert_eq!(n.value, number(11));
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()),
        Ok(number(12))
    );
}

#[test]
fn descriptors_do_not_run_and_roundtrip_byte_for_byte() {
    for input in [
        r#"::RSLV:{ "resolver_module": "module", "resolver_class":"Foreign", "kwargs":{} }"#,
        "::RSLV:abc..sig",
    ] {
        let mut r = Resolver::from_wire_string(input).unwrap();
        assert_eq!(r.resolve(&Attrs::new()), Err(ResolverError::Opaque));
        assert_eq!(r.to_wire_string().unwrap(), input);
    }
    assert!(Resolver::from_wire_string("::RSLV:[]").is_err());
    assert!(Resolver::from_wire_string("::RSLV:a..").is_err());
    assert!(
        Resolver::callback(ResolverOptions::default(), |_| Ok(number(1)))
            .to_wire_string()
            .is_err()
    );
}

#[test]
fn python_base_defaults_depend_on_ttl_but_callbacks_default_writable() {
    let mut n = node(number(7));
    n.set_resolver(Some(Resolver::from_loader(
        CachePolicy::Never,
        None,
        Attrs::new(),
        |_| Ok(number(1)),
    )));
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()).unwrap(),
        number(1)
    );
    assert_eq!(n.value, number(7));
    n.set_resolver(Some(Resolver::callback(ResolverOptions::default(), |_| {
        Ok(number(2))
    })));
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()).unwrap(),
        number(2)
    );
    assert_eq!(n.value, number(2));
    n.set_resolver(Some(Resolver::from_loader(
        CachePolicy::Forever,
        None,
        Attrs::new(),
        |_| Ok(number(3)),
    )));
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()).unwrap(),
        number(3)
    );
    assert_eq!(n.value, number(3));
}

#[test]
fn registered_descriptions_bind_without_loading_and_preserve_unknown_and_signed_values() {
    let count = Arc::new(AtomicU32::new(0));
    let c = count.clone();
    let mut reg = ResolverRegistry::new();
    reg.register("my.app", "Load", move |_, kw| {
        let c = c.clone();
        let v: Value = kw.get("n").cloned().ok_or("missing n")?.into();
        Ok(Resolver::callback(ResolverOptions::default(), move |_| {
            c.fetch_add(1, Ordering::Relaxed);
            Ok(v.clone())
        }))
    })
    .unwrap();
    assert!(reg
        .register("my.app", "Load", |_, _| Err("duplicate".into()))
        .is_err());
    let wire = r#"::RSLV:{ "resolver_module":"my.app","resolver_class":"Load","kwargs":{"n":7} }"#;
    let mut n = node(number(0));
    n.set_resolver(Some(Resolver::from_wire_string(wire).unwrap()));
    n.attrs.insert(
        "lazy".into(),
        Value::Resolver(Resolver::from_wire_string(wire).unwrap()),
    );
    let mut bad = node(number(1));
    bad.set_resolver(Some(
        Resolver::from_wire_string(&wire.replace(r#""n":7"#, r#""z":7"#)).unwrap(),
    ));
    bad.label = "bad".into();
    let mut bag = Bag::from_nodes(vec![n, bad]);
    assert!(reg.bind_bag(&mut bag).is_err());
    assert_eq!(
        bag.resolve_item(&tytx_registry(), "value"),
        Err(ResolverError::Opaque)
    );
    bag.get_node_mut("bad").unwrap().set_resolver(None);
    reg.bind_bag(&mut bag).unwrap();
    assert_eq!(count.load(Ordering::Relaxed), 0);
    assert_eq!(
        bag.resolve_item(&tytx_registry(), "value?lazy").unwrap(),
        Some(number(7))
    );
    assert_eq!(
        bag.resolve_item(&tytx_registry(), "value").unwrap(),
        Some(number(7))
    );
    assert_eq!(
        bag.get_node("value")
            .unwrap()
            .resolver()
            .unwrap()
            .to_wire_string()
            .unwrap(),
        wire
    );
    assert_eq!(count.load(Ordering::Relaxed), 2);
    let mut signed = reg.decode("::RSLV:abc..sig").unwrap();
    assert_eq!(signed.resolve(&Attrs::new()), Err(ResolverError::Opaque));
}

#[test]
fn retries_filter_errors_and_only_cache_success() {
    let mut r = Resolver::callback(
        ResolverOptions {
            cache: CachePolicy::Forever,
            ..Default::default()
        },
        {
            let count = AtomicU32::new(0);
            move |_| match count.fetch_add(1, Ordering::Relaxed) {
                0 => Err(ResolverError::Classified {
                    class: RetryClass::Timeout,
                    message: "retry".into(),
                }),
                1 => Err(ResolverError::Load("leave retry loop".into())),
                n => Ok(number(n)),
            }
        },
    )
    .with_retry(
        RetryPolicy::new(
            3.try_into().unwrap(),
            Duration::ZERO,
            1.0,
            false,
            vec![RetryClass::Timeout],
        )
        .unwrap(),
    );
    assert_eq!(
        r.resolve(&Attrs::new()),
        Err(ResolverError::Load("leave retry loop".into()))
    );
    assert!(r.expired());
    assert_eq!(r.resolve(&Attrs::new()), Ok(number(2)));
    assert_eq!(r.resolve(&Attrs::new()), Ok(number(2)));
}

#[test]
fn as_bag_converts_attached_nonempty_results_after_loading() {
    let mut n = node(number(0));
    let opts = ResolverOptions::default();
    for (source, path, expected) in [
        (json!({"one.two":{"n":7}}), "one.two.n", json!(7)),
        (json!([3, 4]), "0", json!(3)),
        (json!("[3,4]"), "r_00", json!(3)),
        (json!("<a><line>first</line></a>"), "a.line", json!("first")),
    ] {
        let raw: Value = source.into();
        let captured = raw.clone();
        let mut r =
            Resolver::callback(opts.clone(), move |_| Ok(captured.clone())).with_as_bag(true);
        assert_eq!(r.resolve(&Attrs::new()).unwrap(), raw);
        n.set_resolver(Some(r));
        let Value::Bag(b) = n.resolve_value(&tytx_registry(), &Attrs::new()).unwrap() else {
            panic!("expected inline Bag");
        };
        assert_eq!(b.get_node(path).unwrap().value, expected.into());
    }
    for source in [
        json!({}),
        json!([]),
        json!("unchanged"),
        json!("not-a-path"),
    ] {
        let raw: Value = source.into();
        let captured = raw.clone();
        n.set_resolver(Some(
            Resolver::callback(opts.clone(), move |_| Ok(captured.clone())).with_as_bag(true),
        ));
        assert_eq!(
            n.resolve_value(&tytx_registry(), &Attrs::new()).unwrap(),
            raw
        );
    }
}

#[test]
fn native_uuid_and_environment_load_only_after_explicit_class_registration() {
    let mut registry = ResolverRegistry::new();
    let mut uuid = Resolver::uuid(UuidVersion::V1);
    let desc = uuid.to_wire_string().unwrap();
    assert_eq!(
        registry.decode(&desc).unwrap().resolve(&Attrs::new()),
        Err(ResolverError::Opaque)
    );
    registry.register_uuid().unwrap();
    let mut decoded = registry.decode(&desc).unwrap();
    for r in [&mut uuid, &mut decoded] {
        let Value::Scalar(genro_tytx::Value::Str(s)) = r.resolve(&Attrs::new()).unwrap() else {
            panic!("uuid string")
        };
        assert_eq!(uuid::Uuid::parse_str(&s).unwrap().get_version_num(), 1);
    }
    registry.register_environment(&tytx_registry()).unwrap();
    let missing = "GENRO_BAG_RS_TEST_NONEXISTENT_36AA91061E404B2DA743";
    let mut r = Resolver::environment(&tytx_registry(), missing, json!("12"), Some("L"));
    assert_eq!(r.resolve(&Attrs::new()), Ok(number(12)));
    let mut decoded = registry.decode(&r.to_wire_string().unwrap()).unwrap();
    assert_eq!(decoded.resolve(&Attrs::new()), Ok(number(12)));
    assert!(
        Resolver::environment(&tytx_registry(), missing, json!("oops"), Some("L"))
            .resolve(&Attrs::new())
            .is_err()
    );
    assert_eq!(
        Resolver::environment(&tytx_registry(), missing, json!(null), Some("L"))
            .resolve(&Attrs::new()),
        Ok(json!(null).into())
    );
    let mut input = node(number(0));
    input.set_resolver(Some(Resolver::environment(
        &tytx_registry(),
        missing,
        json!("fallback"),
        None,
    )));
    input.attrs.insert("var_name".into(), Value::from("PATH"));
    assert_eq!(
        input.resolve_value(&tytx_registry(), &Attrs::new()),
        Ok(Value::from(std::env::var("PATH").unwrap()))
    );
}

#[test]
fn copied_bags_rebuild_resolvers_and_keep_their_cache_private() {
    let count = Arc::new(AtomicU32::new(0));
    let observed = count.clone();
    let mut n = node(number(0));
    n.set_resolver(Some(Resolver::callback(
        ResolverOptions {
            cache: CachePolicy::Forever,
            ..Default::default()
        },
        move |_| Ok(number(1 + observed.fetch_add(1, Ordering::Relaxed))),
    )));
    let mut bag = Bag::from_nodes(vec![n]);
    assert_eq!(
        bag.resolve_item(&tytx_registry(), "value").unwrap(),
        Some(number(1))
    );
    let mut copy = bag.clone();
    assert_eq!(copy.get_node("value").unwrap().value, number(1));
    assert_eq!(
        copy.resolve_item(&tytx_registry(), "value").unwrap(),
        Some(number(2))
    );
    assert_eq!(
        bag.resolve_item(&tytx_registry(), "value").unwrap(),
        Some(number(1))
    );
}

#[test]
fn ordinary_reads_keep_effective_inputs_but_one_off_and_copy_leave_owner_unchanged() {
    let mut reg = ResolverRegistry::new();
    reg.register_environment(&tytx_registry()).unwrap();
    let raw = r#"::RSLV:{"resolver_module":"genro_bag.resolvers.env_resolver","resolver_class":"EnvResolver","args":["GENRO_BAG_SCRATCH_DOES_NOT_EXIST"],"kwargs":{}}"#;
    let mut n = node(number(0));
    n.set_resolver(Some(reg.decode(raw).unwrap()));
    n.attrs.insert("var_name".into(), Value::from("PATH"));
    let result = n.resolve_value(&tytx_registry(), &Attrs::new()).unwrap();
    assert!(!result.is_null());
    n.attrs.shift_remove("var_name");
    assert_eq!(
        n.resolve_value(&tytx_registry(), &Attrs::new()).unwrap(),
        result
    );
    assert!(n
        .resolve_value(
            &tytx_registry(),
            &Attrs::from([(
                "var_name".into(),
                Value::from("GENRO_BAG_SCRATCH_DOES_NOT_EXIST")
            )])
        )
        .unwrap()
        .is_null());
    let wire = n.resolver().unwrap().to_wire_string().unwrap();
    let args: serde_json::Value =
        serde_json::from_str(wire.strip_prefix("::RSLV:").unwrap()).unwrap();
    assert_eq!(args["kwargs"]["var_name"], "PATH");
}
