//! Lookup by sibling label after every kind of change, on Bags with an index
//! (more than 8 nodes) and without one.
use genro_bag::events::{Change, EventKind, On};
use genro_bag::genro_tytx::{json_dumps, Encoded, Registry, Transport};
use genro_bag::{register_bag, Attrs, Bag, BagNode, Value, WriteOptions};
use serde_json::{json, Value as Json};
use std::sync::{Arc, Mutex};

const CASES: &str = "tests/fixtures/label_index.json";

fn registry() -> Registry {
    let mut registry = Registry::default();
    register_bag(&mut registry).unwrap();
    registry
}

fn write(registry: &Registry, bag: &Bag) -> String {
    bag.to_tytx(registry, Transport::Json).unwrap().cast_str()
}

fn read(registry: &Registry, text: &str) -> Bag {
    Bag::from_tytx(registry, &Encoded::from(text), Transport::Json, true).unwrap()
}

fn wide(count: usize) -> Bag {
    let nodes = (0..count).map(|i| BagNode::new(format!("n{i:03}"), i));
    Bag::from_nodes(nodes.collect())
}

fn at(position: &str) -> WriteOptions<'_> {
    WriteOptions {
        position,
        ..Default::default()
    }
}

fn labels(bag: &Bag) -> Vec<&str> {
    bag.keys().collect()
}

#[test]
fn bag_stays_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<Bag>();
    let bag = wide(100);
    std::thread::scope(|scope| {
        for offset in 0..4 {
            let bag = &bag;
            scope.spawn(move || {
                for i in (offset..100).step_by(4) {
                    let node = bag.get_node(&format!("n{i:03}")).unwrap();
                    assert_eq!(node.value, i.into());
                }
            });
        }
    });
}

#[test]
fn label_edits_through_a_node_are_visible_at_once() {
    let mut bag = wide(20);
    bag.get_node_mut("n005").unwrap().label = "edited".into();
    assert!(bag.get_node("n005").is_none());
    assert_eq!(bag.get_node("edited").unwrap().value, 5.into());

    // The pending edit goes with a clone, and the two Bags are independent.
    let mut copy = bag.clone();
    copy.get_node_mut("edited").unwrap().label = "copy".into();
    assert!(copy.contains("copy") && !copy.contains("edited"));
    assert!(bag.contains("edited") && !bag.contains("copy"));

    // A swap of two nodes changes two labels.
    let mut taken = std::mem::replace(
        bag.get_node_mut("n001").unwrap(),
        BagNode::new("placeholder", 0),
    );
    std::mem::swap(bag.get_node_mut("n010").unwrap(), &mut taken);
    *bag.get_node_mut("placeholder").unwrap() = taken;
    assert_eq!(bag.get_node("#1").unwrap().label, "n010");
    assert_eq!(bag.get_node("#10").unwrap().label, "n001");
    assert_eq!(bag.get_item_static("n001"), Some(1.into()));
    assert_eq!(bag.get_item_static("n010"), Some(10.into()));
    assert!(!bag.contains("placeholder"));

    // An edited label is a position reference, and its old label is free.
    bag.set_item_with("n005", 50, at("<edited")).unwrap();
    assert_eq!(bag.get_node("#5").unwrap().label, "n005");
    assert_eq!(bag.get_node("#6").unwrap().label, "edited");
    let registry = registry();
    assert_eq!(read(&registry, &write(&registry, &bag)), bag);
}

#[test]
fn duplicate_labels_from_an_edit_lose_no_node() {
    let mut bag = wide(20);
    bag.get_node_mut("n012").unwrap().label = "n003".into();
    assert_eq!(bag.len(), 20);
    assert_eq!(bag.get_node("#12").unwrap().label, "n003");
    assert_eq!(bag.pop("n003"), Some(3.into()));
    assert_eq!(bag.pop("n003"), Some(12.into()));
    assert_eq!(bag.pop("n003"), None);
    assert_eq!(bag.len(), 18);
}

#[test]
fn nested_bags_keep_their_own_index() {
    let mut bag = Bag::new();
    bag.set_item("a.b", wide(30)).unwrap();
    bag.get_node_mut("a.b.n004").unwrap().label = "leaf".into();
    bag.get_node_mut("a.b").unwrap().label = "c".into();
    assert_eq!(bag.get_item_static("a.c.leaf"), Some(4.into()));
    assert!(!bag.contains("a.b.leaf") && !bag.contains("a.c.n004"));

    // The caller can also change a nested Bag through a node value.
    let nested = bag.get_node_mut("a.c").unwrap().value.as_bag_mut().unwrap();
    nested.pop("n000");
    *nested.get_node_mut("n001").unwrap() = BagNode::new("first", wide(9));
    assert_eq!(bag.get_item_static("a.c.first.n008"), Some(8.into()));
    assert_eq!(bag.get_node("a.c.#2").unwrap().label, "n003");
    *bag.get_node_mut("a.c").unwrap().value.as_bag_mut().unwrap() = wide(12);
    assert_eq!(bag.get_item_static("a.c.n004"), Some(4.into()));
    assert!(!bag.contains("a.c.leaf"));
}

#[test]
fn construction_keeps_the_first_position_and_the_last_node() {
    let nodes = |suffix: &str| {
        (0..20)
            .map(|i| BagNode::new(format!("n{i:03}"), format!("{suffix}{i}")))
            .collect::<Vec<_>>()
    };
    let mut twice = nodes("old");
    twice.extend(nodes("new"));
    let mut bag = Bag::from_nodes(twice);
    assert_eq!(bag, Bag::from_nodes(nodes("new")));
    bag.append_node(BagNode::new("n007", "last"));
    assert_eq!(bag.len(), 20);
    assert_eq!(bag.get_node("#7").unwrap().value, "last".into());

    let object = json!({"a.b": 1, "#0": 2, "c": {"d": 3}});
    bag.fill_from(object.into(), true).unwrap();
    assert_eq!(labels(&bag), ["a.b", "#0", "c"]);
    assert_eq!(bag.get_item_static("#0"), Some(2.into()));
    assert_eq!(bag.get_item_static("c.d"), Some(3.into()));
    assert!(!bag.contains("n007"));
}

/// Marsaglia xorshift: the sequence is the same in each run.
struct Random(u64);
impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
    fn label(&mut self) -> String {
        format!("l{:02}", self.below(30))
    }
}

/// The reference: a list of labels and values, and no index.
#[derive(Clone, Default)]
struct Model(Vec<(String, i64)>);
impl Model {
    fn position(&self, label: &str) -> Option<usize> {
        self.0.iter().position(|(l, _)| l == label)
    }
    fn set_at(&mut self, label: &str, value: i64, new_position: usize) {
        match self.position(label) {
            Some(i) => self.0[i].1 = value,
            None => self.0.insert(new_position, (label.to_owned(), value)),
        }
    }
    /// The TYTX reader keeps one node for each label.
    fn unique(self) -> Self {
        let mut result = Self::default();
        for (label, value) in self.0 {
            result.set_at(&label, value, result.0.len());
        }
        result
    }
}

fn branch<'a>(root: &'a Bag, path: &str) -> &'a Bag {
    if path.is_empty() {
        root
    } else {
        root.get_node(path).unwrap().value.as_bag().unwrap()
    }
}

fn branch_mut<'a>(root: &'a mut Bag, path: &str) -> &'a mut Bag {
    if path.is_empty() {
        root
    } else {
        let node = root.get_node_mut(path).unwrap();
        node.value.as_bag_mut().unwrap()
    }
}

fn compare(bag: &Bag, model: &Model, context: &str) {
    let expected: Vec<_> = model
        .0
        .iter()
        .map(|(l, v)| (l.as_str(), Value::from(*v)))
        .collect();
    let items: Vec<_> = bag.items().map(|(l, v)| (l, v.clone())).collect();
    assert_eq!(items, expected, "{context}");
    for i in 0..31 {
        // l30 is never in the Bag.
        let label = format!("l{i:02}");
        let found = model.position(&label).map(|i| &expected[i].1);
        let node = bag.get_node(&label);
        assert_eq!(node.map(|n| &n.value), found, "{context} {label}");
        let ordinal = bag.get_node(&format!("#{i}"));
        let found = expected.get(i).map(|(l, _)| *l);
        assert_eq!(
            ordinal.map(|n| n.label.as_str()),
            found,
            "{context} ordinal {i}"
        );
    }
}

#[test]
fn mixed_operations_agree_with_a_list_without_an_index() {
    let registry = registry();
    for (seed, path) in [(1, ""), (2, "one"), (3, "one.two"), (4, "")] {
        let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ seed);
        let mut root = Bag::new();
        if !path.is_empty() {
            root.set_item(path, Bag::new()).unwrap();
        }
        let full = |label: &str| {
            if path.is_empty() {
                label.to_owned()
            } else {
                format!("{path}.{label}")
            }
        };
        let mut model = Model::default();
        for step in 0..3000_i64 {
            let label = random.label();
            let len = model.0.len();
            let operation = random.below(12);
            match operation {
                0..=2 => {
                    root.set_item(&full(&label), step).unwrap();
                    model.set_at(&label, step, len);
                }
                3 => {
                    let i = random.below(35);
                    let (position, i) = match random.below(4) {
                        0 => ("<".to_owned(), 0),
                        1 => (format!("#{i}"), i.min(len)),
                        2 => (format!("<#{i}"), i.min(len)),
                        _ => (format!(">#{i}"), (i + 1).min(len)),
                    };
                    root.set_item_with(&full(&label), step, at(&position))
                        .unwrap();
                    model.set_at(&label, step, i);
                }
                4 => {
                    let reference = random.label();
                    let after = random.below(2);
                    let position = format!("{}{reference}", ["<", ">"][after]);
                    let done = root.set_item_with(&full(&label), step, at(&position));
                    let known = model.position(&reference);
                    // The position has an effect on a new node only.
                    assert_eq!(done.is_ok(), known.or(model.position(&label)).is_some());
                    if done.is_ok() {
                        model.set_at(&label, step, known.map_or(0, |i| i + after));
                    }
                }
                5 | 6 => {
                    let i = model.position(&label);
                    let value = i.map(|i| Value::from(model.0.remove(i).1));
                    assert_eq!(root.pop(&full(&label)), value);
                }
                7 => {
                    let i = random.below(35);
                    let node = root.pop_node(&full(&format!("#{i}")));
                    let expected = (i < len).then(|| model.0.remove(i));
                    let expected = expected.map(|(l, v)| (l, Value::from(v)));
                    assert_eq!(node.map(|n| (n.label, n.value)), expected);
                }
                8 => {
                    // The new label can be the label of another node.
                    if let Some(i) = model.position(&label) {
                        let new = random.label();
                        root.get_node_mut(&full(&label)).unwrap().label = new.clone();
                        model.0[i].0 = new;
                    }
                }
                9 if len > 0 => {
                    let i = random.below(len);
                    *root.get_node_mut(&full(&format!("#{i}"))).unwrap() =
                        BagNode::new(label.as_str(), step);
                    model.0[i] = (label, step);
                }
                10 => {
                    branch_mut(&mut root, path).append_node(BagNode::new(label.as_str(), step));
                    model.set_at(&label, step, len);
                }
                _ => match random.below(12) {
                    0 => root = root.clone(),
                    1 => {
                        root = read(&registry, &write(&registry, &root));
                        model = model.unique();
                    }
                    2 => {
                        let bag = branch_mut(&mut root, path);
                        bag.sort(&registry, "#k").unwrap();
                        model.0.sort_by(|a, b| a.0.cmp(&b.0));
                    }
                    3 => {
                        let bag = branch_mut(&mut root, path);
                        *bag = Bag::from_nodes(bag.nodes().to_vec());
                        model = model.unique();
                    }
                    _ => {}
                },
            }
            let context = format!("seed {seed} step {step} operation {operation}");
            compare(branch(&root, path), &model, &context);
        }
    }
}

#[test]
fn event_positions_rebuild_the_order() {
    let mut bag = Bag::new();
    let mirror = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
    let log = mirror.clone();
    bag.subscribe("mirror", On::Any, move |event| {
        let mut nodes = log.lock().unwrap();
        let node = event.after.as_ref().or(event.before.as_ref()).unwrap();
        let item = (node.label.clone(), node.value.clone());
        match event.kind {
            EventKind::Insert => nodes.insert(event.index, item),
            EventKind::Delete => assert_eq!(nodes.remove(event.index), item),
            _ => nodes[event.index] = item,
        }
    });
    let mut random = Random(77);
    for step in 0..2000_i64 {
        let label = random.label();
        match random.below(5) {
            0 | 1 => {
                bag.pop(&label);
            }
            2 => bag.append_node(BagNode::new(label, step)),
            _ => {
                let position = format!("#{}", random.below(30));
                bag.set_item_with(&label, step, at(&position)).unwrap();
            }
        }
        let items: Vec<_> = bag
            .items()
            .map(|(l, v)| (l.to_owned(), v.clone()))
            .collect();
        assert_eq!(*mirror.lock().unwrap(), items, "step {step}");
    }
}

/// The value as JSON. A Bag is null, as in the Python and JavaScript scripts.
fn plain(value: &Value) -> Json {
    match value {
        Value::Scalar(value) => serde_json::from_slice(&json_dumps(value).unwrap()).unwrap(),
        Value::Bag(_) => Json::Null,
        value => panic!("no case has the value {value:?}"),
    }
}

fn event_row(event: &Change) -> Json {
    let value = |node: &Option<BagNode>| node.as_ref().map(|n| plain(&n.value));
    let moved = matches!(event.kind, EventKind::Insert | EventKind::Delete);
    let changed = event.kind.as_str().starts_with("upd_value");
    let old = value(&event.before).filter(|_| changed);
    let diff: serde_json::Map<_, _> = event
        .attrs_diff
        .iter()
        .map(|(name, change)| {
            let old = change.old.as_ref().map(plain);
            let new = change.new.as_ref().map(plain);
            (name.clone(), json!([old, new]))
        })
        .collect();
    json!([
        event.kind.as_str(),
        event.pathlist(),
        event.path.last(),
        moved.then_some(event.index),
        event.reason,
        old,
        value(&event.after).or_else(|| value(&event.before)),
        (!diff.is_empty()).then_some(diff),
    ])
}

fn step(registry: &Registry, bag: &mut Bag, op: &Json) -> Json {
    let text = |i: usize| op[i].as_str().unwrap();
    match text(0) {
        "set" => {
            let position = op.get(3).map_or(">", |p| p.as_str().unwrap());
            match bag.set_item_with(text(1), op[2].clone(), at(position)) {
                Ok(()) => json!("ok"),
                Err(_) => json!("error"),
            }
        }
        "fill" => {
            for i in 0..op[2].as_u64().unwrap() {
                bag.set_item(&format!("{}{i:03}", text(1)), i).unwrap();
            }
            json!("ok")
        }
        "replace" => {
            bag.fill_from(op[1].clone().into(), true).unwrap();
            json!("ok")
        }
        "rename" => {
            bag.get_node_mut(text(1)).unwrap().label = text(2).into();
            json!("ok")
        }
        "copy" => {
            *bag = bag.clone();
            json!("ok")
        }
        "wire" => {
            *bag = read(registry, &write(registry, bag));
            json!("ok")
        }
        "get" => bag
            .get_item_static(text(1))
            .map_or(Json::Null, |v| plain(&v)),
        "node" => json!(bag.get_node(text(1)).map(|n| &n.label)),
        "has" => json!(bag.contains(text(1))),
        "pop" => bag.pop(text(1)).map_or(Json::Null, |v| plain(&v)),
        "keys" => json!(labels(branch(bag, text(1)))),
        other => panic!("unknown operation {other}"),
    }
}

/// Run a case and check the Rust results. Return the final Bag.
fn run(registry: &Registry, case: &Json) -> Bag {
    let name = &case["name"];
    let start = case.get("start").cloned().unwrap_or_default();
    let mut bag = Bag::from_value(start.into(), true).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    if case.get("events").is_some() {
        let log = events.clone();
        bag.subscribe("log", On::Any, move |event| {
            log.lock().unwrap().push(event_row(event))
        });
    }
    for entry in case["steps"].as_array().unwrap() {
        let result = step(registry, &mut bag, &entry[0]);
        assert_eq!(result, entry[1], "{name} {}", entry[0]);
    }
    let expected = case.get("events").and_then(Json::as_array);
    let expected: Vec<_> = expected.into_iter().flatten().map(|e| &e[0]).collect();
    let events = events.lock().unwrap();
    assert_eq!(events.iter().collect::<Vec<_>>(), expected, "{name}");
    bag
}

fn cases() -> Vec<Json> {
    serde_json::from_str(&std::fs::read_to_string(CASES).unwrap()).unwrap()
}

#[test]
fn shared_cases_give_the_recorded_results() {
    let registry = registry();
    for case in cases() {
        let bag = run(&registry, &case);
        assert_eq!(read(&registry, &write(&registry, &bag)), bag);
    }
}

#[test]
fn attribute_and_value_selectors_follow_changes() {
    let mut bag = wide(20);
    let attrs = |id: &str| Attrs::from([("id".to_owned(), id.into())]);
    bag.set_attrs("n015", attrs("x")).unwrap();
    assert_eq!(bag.get_node("#id=x").unwrap().label, "n015");
    bag.set_attrs("n002", attrs("x")).unwrap();
    assert_eq!(bag.get_node("#id=x").unwrap().label, "n002");
    bag.get_node_mut("n002").unwrap().attrs.clear();
    assert_eq!(bag.get_node("#id=x").unwrap().label, "n015");
    // A literal label comes before a selector with the same text.
    bag.append_node(BagNode::new("#id=x", "literal"));
    assert_eq!(bag.get_node("#id=x").unwrap().value, "literal".into());
}

/// The results that the fixture has for a runtime: its own ones, or those of Rust.
fn recorded<'a>(entries: &'a Json, rust: usize, runtime: &str) -> Vec<&'a Json> {
    let entries = entries.as_array().into_iter().flatten();
    entries
        .map(|entry| {
            let own = entry.get(rust + 1).and_then(|own| own.get(runtime));
            own.unwrap_or(&entry[rust])
        })
        .collect()
}

#[test]
#[ignore = "needs GENRO_BAG_PYTHON and GENRO_BAG_JS"]
fn shared_cases_match_python_and_javascript() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let registry = registry();
    let cases = cases();
    let bags: Vec<_> = cases.iter().map(|case| run(&registry, case)).collect();
    let documents: serde_json::Map<_, _> = cases
        .iter()
        .zip(&bags)
        .map(|(case, bag)| {
            let name = case["name"].as_str().unwrap().to_owned();
            (name, json!(write(&registry, bag)))
        })
        .collect();
    let input = serde_json::to_vec(&documents).unwrap();
    let python = std::env::var("GENRO_BAG_PYTHON").expect("set GENRO_BAG_PYTHON");
    std::env::var("GENRO_BAG_JS").expect("set GENRO_BAG_JS");
    for (runtime, program, script) in [
        ("python", python.as_str(), "tests/interop/label_index.py"),
        ("javascript", "node", "tests/interop/label_index.mjs"),
    ] {
        let mut child = Command::new(program)
            .args([script, CASES])
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{runtime}");
        let output: Json = serde_json::from_slice(&output.stdout).unwrap();
        for (case, bag) in cases.iter().zip(&bags) {
            let name = case["name"].as_str().unwrap();
            let actual = &output[name];
            let results: Vec<_> = actual["results"].as_array().unwrap().iter().collect();
            let expected = recorded(&case["steps"], 1, runtime);
            assert_eq!(results, expected, "{runtime} {name}");
            let events: Vec<_> = actual["events"].as_array().unwrap().iter().collect();
            let expected = recorded(&case["events"], 0, runtime);
            assert_eq!(events, expected, "{runtime} {name}");

            let reread = read(&registry, actual["reread"].as_str().unwrap());
            assert_eq!(&reread, bag, "{runtime} {name}");
            let differs = case["document_differs"].as_array();
            if !differs.is_some_and(|d| d.contains(&json!(runtime))) {
                let own = read(&registry, actual["document"].as_str().unwrap());
                assert_eq!(&own, bag, "{runtime} {name}");
            }
        }
    }
}
