use genro_bag::{
    events::{EventKind, On},
    Bag,
};
use std::sync::{Arc, Mutex};

#[test]
fn events_preserve_order_origin_and_the_distinction_between_a_leaf_and_its_parent() {
    let mut bag = Bag::new();
    let log = Arc::new(Mutex::new(Vec::new()));
    let trace = log.clone();
    bag.subscribe("watch", On::Any, move |event| {
        trace.lock().unwrap().push(event.clone())
    });
    bag.set_item("cart.count", 1).unwrap();
    bag.set_item("cart.count", 2).unwrap();
    bag.set_item("cart.count", 2).unwrap();
    bag.pop_node("cart.count").unwrap();
    let events = log.lock().unwrap();
    assert_eq!(
        events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            EventKind::Insert,
            EventKind::Insert,
            EventKind::UpdateValue,
            EventKind::Delete
        ]
    );
    assert_eq!(events[0].reason.as_deref(), Some("autocreate"));
    assert_eq!(events[1].pathlist().unwrap(), &["cart"]);
    assert_eq!(events[2].pathlist().unwrap(), &["cart", "count"]);
    assert_eq!(events[3].pathlist().unwrap(), &["cart"]);
    assert_eq!(events[2].before.as_ref().unwrap().value, 1.into());
}

#[test]
fn replacing_a_channel_subscription_preserves_other_channels_and_data_clones_are_detached() {
    let mut bag = Bag::new();
    let log = Arc::new(Mutex::new(Vec::new()));
    let old = log.clone();
    bag.subscribe("viewer", On::Any, move |_| {
        old.lock().unwrap().push("general")
    });
    let new = log.clone();
    bag.subscribe("viewer", On::Update, move |_| {
        new.lock().unwrap().push("updated")
    });
    bag.set_item("x", 1).unwrap();
    bag.set_item("x", 2).unwrap();
    bag.unsubscribe("viewer", On::Insert);
    bag.set_item("y", 3).unwrap();
    let mut copy = bag.clone();
    copy.pop_node("x").unwrap();
    bag.pop_node("x").unwrap();
    assert_eq!(*log.lock().unwrap(), ["general", "updated", "general"]);
}

#[test]
fn nested_and_failed_transactions_match_the_python_notification_contract() {
    let mut bag = Bag::new();
    let batches = Arc::new(Mutex::new(Vec::new()));
    let out = batches.clone();
    bag.subscribe_transaction("batch", move |es| {
        out.lock().unwrap().push(
            es.iter()
                .map(|e| e.path.last().unwrap().clone())
                .collect::<Vec<_>>(),
        )
    });
    bag.subscribe("unexpected", On::Any, |_| -> () {
        panic!("granular event inside transaction")
    });
    bag.transaction(|bag| {
        bag.set_item("first", 1)?;
        bag.transaction(|b| b.set_item("inner", 2))?;
        bag.set_item("last", 3)
    })
    .unwrap();
    let failed = bag.transaction(|bag| {
        bag.set_item("retained", true).unwrap();
        Err::<(), _>("aborted")
    });
    assert!(failed.is_err());
    assert!(bag.get_node("retained").is_some());
    assert_eq!(
        *batches.lock().unwrap(),
        [vec!["inner"], vec!["first", "last"]]
    );
}

#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn change_trace_matches_the_python_and_javascript_bags() {
    use genro_bag::{Attrs, WriteOptions};
    use serde_json::json;
    let mut bag = Bag::new();
    let events = Arc::new(Mutex::new(Vec::new()));
    let recorded = events.clone();
    bag.subscribe("log", On::Any, move |e| {
        recorded.lock().unwrap().push(json!([
            e.kind.as_str(),
            e.pathlist(),
            e.path.last(),
            e.reason,
            e.fired
        ]));
    });
    for n in [1, 2, 2] {
        bag.set_item_with(
            "order.quantity",
            n,
            WriteOptions {
                reason: Some("input"),
                ..Default::default()
            },
        )
        .unwrap();
    }
    bag.set_item_with(
        "order.quantity",
        2,
        WriteOptions {
            attrs: Some(Attrs::from([("unit".into(), "each".into())])),
            reason: Some("server"),
            ..Default::default()
        },
    )
    .unwrap();
    bag.set_item_with(
        "order.signal",
        "click",
        WriteOptions {
            fired: true,
            ..Default::default()
        },
    )
    .unwrap();
    bag.pop_node_with_reason("order.quantity", Some("client"))
        .unwrap();
    for (exe, script) in [
        (
            std::env::var("GENRO_BAG_PYTHON").unwrap(),
            "tests/interop/events.py",
        ),
        ("node".into(), "tests/interop/events.mjs"),
    ] {
        let output = std::process::Command::new(exe)
            .arg(script)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let trace: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(*events.lock().unwrap(), trace);
    }
}
