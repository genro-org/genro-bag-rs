//! Contract: `Bag::to_tytxl`, `Bag::from_tytxl`, `Bag::read_tytxl_blocks`.
//!
//! Python `tests/spec/test_tytxl.py`. The format is in genro-bag
//! `docs/bag/tytxl.md`. The parity cases shared with the other languages are
//! in tytxl_fixtures.rs.
//!
//! Scale
//! 1. Writing         lines with LF, header, __meta, __totalrows, root class
//! 2. Canonical text  no spaces, UTF-8, float text
//! 3. Reading         one block, nothing more read, count, end of input
//! 6. Errors          line numbers beyond the fixture cases
//! 7. to_tytx         no compact mode; resolver payload JSON without spaces
//!
//! Rust has no async readers (Python section 4) and no signing (Python
//! section 5).
use genro_bag::genro_tytx::{
    pystd::decimal_new, register_subtype, Encoded, Registry, Transport, Value as TytxValue,
};
use genro_bag::resolver::{Resolver, UuidVersion};
use genro_bag::{register_bag, register_bag_type, Attrs, Bag, BagClass, Value, WriteOptions};

fn registry() -> Registry {
    let mut registry = Registry::default();
    register_bag(&mut registry).unwrap();
    registry
}

/// Python fixture `source_registered`.
fn source_registered(registry: &mut Registry) -> BagClass {
    let source = BagClass::subclass("FixtureSource", "X");
    register_subtype(registry, "X", source.cls(), None).unwrap();
    source
}

fn decimal(text: &str) -> Value {
    Value::Scalar(TytxValue::Decimal(decimal_new(text).unwrap()))
}

fn set_with_attrs(bag: &mut Bag, path: &str, value: impl Into<Value>, attrs: Attrs) {
    bag.set_item_with(
        path,
        value,
        WriteOptions {
            attrs: Some(attrs),
            ..WriteOptions::default()
        },
    )
    .unwrap();
}

fn sample() -> Bag {
    let mut bag = Bag::new();
    bag.set_item("a.b", decimal("1.5")).unwrap();
    set_with_attrs(&mut bag, "c", "text", Attrs::from([("k".into(), 1.into())]));
    bag.get_node_mut("c").unwrap().node_tag = Some("field".into());
    bag
}

fn text_of(registry: &Registry, bag: &Bag, meta: Option<&Value>) -> String {
    bag.to_tytxl(registry, meta).unwrap().concat()
}

/// Python `io.StringIO(text)`: lines split on LF only, LF kept.
fn lines(text: &str) -> std::str::SplitInclusive<'_, char> {
    text.split_inclusive('\n')
}

fn meta_n(n: i64) -> Value {
    Value::Object(Attrs::from([("n".into(), n.into())]))
}

// =============================================================================
// 1. Writing
// =============================================================================

#[test]
fn lines_end_with_lf() {
    let registry = registry();
    assert_eq!(
        sample().to_tytxl(&registry, None).unwrap(),
        [
            "{\"__cls\":\"Bag\"}\n",
            "[[],\"a\",null,\"::X\",{}]\n",
            "[[\"a\"],\"b\",null,\"1.5::N\",{}]\n",
            "[[],\"c\",\"field\",\"text\",{\"k\":1}]\n",
            "{\"__totalrows\":3}\n",
        ]
    );
}

#[test]
fn empty_bag() {
    assert_eq!(
        text_of(&registry(), &Bag::new(), None),
        "{\"__cls\":\"Bag\"}\n{\"__totalrows\":0}\n"
    );
}

#[test]
fn meta_only_when_given() {
    let registry = registry();
    assert!(!text_of(&registry, &Bag::new(), None).contains("\"__meta\""));
    assert!(
        text_of(&registry, &Bag::new(), Some(&Value::Object(Attrs::new())))
            .starts_with("{\"__cls\":\"Bag\",\"__meta\":{}}\n")
    );
}

#[test]
fn meta_values_are_typed() {
    let meta = Value::Object(Attrs::from([
        ("n".into(), decimal("2.5")),
        ("role".into(), "data".into()),
    ]));
    let text = text_of(&registry(), &Bag::new(), Some(&meta));
    assert_eq!(
        text.split('\n').next().unwrap(),
        "{\"__cls\":\"Bag\",\"__meta\":{\"n\":\"2.5::N\",\"role\":\"data\"}}"
    );
}

#[test]
fn subclass_root() {
    let mut registry = registry();
    let source = source_registered(&mut registry);
    assert!(text_of(&registry, &Bag::with_class(source), None)
        .starts_with("{\"__cls\":\"FixtureSource\"}\n"));
}

#[test]
fn root_of_other_suffix_refused() {
    let mut registry = registry();
    let typed = BagClass::subclass("FixtureTyped", "FIXTYPED");
    register_bag_type(&mut registry, &typed).unwrap();
    let error = Bag::with_class(typed)
        .to_tytxl(&registry, None)
        .unwrap_err();
    assert!(error.contains("suffix 'FIXTYPED'"), "{error}");
}

#[test]
fn unregistered_root_refused() {
    let registry = registry();
    let error = Bag::with_class(BagClass::subclass("FixtureSource", "X"))
        .to_tytxl(&registry, None)
        .unwrap_err();
    assert!(
        error.contains("not in the TYTX subtype dictionary"),
        "{error}"
    );
}

// =============================================================================
// 2. Canonical text
// =============================================================================

#[test]
fn no_spaces_and_utf8() {
    let mut bag = Bag::new();
    set_with_attrs(
        &mut bag,
        "città",
        "a b",
        Attrs::from([("x".into(), Value::List(vec![1.into(), 2.into()]))]),
    );
    assert_eq!(
        text_of(&registry(), &bag, None).split('\n').nth(1).unwrap(),
        "[[],\"città\",null,\"a b\",{\"x\":[1,2]}]"
    );
}

#[test]
fn float_shortest_text() {
    let mut bag = Bag::new();
    bag.set_item("a", 0.1).unwrap();
    bag.set_item("b", 2.5).unwrap();
    let text = text_of(&registry(), &bag, None);
    assert!(text.contains("\"a\",null,0.1,"), "{text}");
    assert!(text.contains("\"b\",null,2.5,"), "{text}");
}

#[test]
fn control_characters_escaped() {
    let mut bag = Bag::new();
    bag.set_item("a", "\u{1}\n").unwrap();
    assert!(text_of(&registry(), &bag, None).contains("\"\\u0001\\n\""));
}

// =============================================================================
// 3. Reading
// =============================================================================

#[test]
fn round_trip() {
    let registry = registry();
    let role = Value::Object(Attrs::from([("role".into(), "x".into())]));
    let written = sample().to_tytxl(&registry, Some(&role)).unwrap();
    let (meta, bag) = Bag::from_tytxl(&registry, &written, 1).unwrap();
    assert_eq!(meta, Some(role));
    assert_eq!(bag.get_item_static("a.b"), Some(decimal("1.5")));
    assert_eq!(
        bag.get_node("c").unwrap().node_tag.as_deref(),
        Some("field")
    );
    assert_eq!(bag.get_node("c").unwrap().attrs["k"], Value::from(1));
}

#[test]
fn meta_none_when_absent() {
    let registry = registry();
    let written = Bag::new().to_tytxl(&registry, None).unwrap();
    let (meta, bag) = Bag::from_tytxl(&registry, &written, 1).unwrap();
    assert_eq!(meta, None);
    assert_eq!(bag.wire_class(), &BagClass::default());
    assert!(bag.is_empty());
}

#[test]
fn class_from_header() {
    let mut registry = registry();
    let source = source_registered(&mut registry);
    let mut bag = Bag::with_class(source.clone());
    bag.set_item("a", 1).unwrap();
    let written = bag.to_tytxl(&registry, None).unwrap();
    let (_, bag) = Bag::from_tytxl(&registry, &written, 1).unwrap();
    assert_eq!(bag.wire_class(), &source);
}

#[test]
fn reads_nothing_after_totalrows() {
    let registry = registry();
    let text = text_of(&registry, &sample(), None) + "not json\n";
    let mut lines = lines(&text);
    Bag::from_tytxl(&registry, lines.by_ref(), 1).unwrap();
    assert_eq!(lines.next(), Some("not json\n"));
}

#[test]
fn count_stops_after_last_block() {
    let registry = registry();
    let text =
        text_of(&registry, &sample(), None) + &text_of(&registry, &Bag::new(), None) + "rest\n";
    let mut lines = lines(&text);
    let blocks = Bag::read_tytxl_blocks(&registry, lines.by_ref(), Some(2), 1)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(lines.next(), Some("rest\n"));
}

#[test]
fn count_zero_reads_nothing() {
    let registry = registry();
    let text = text_of(&registry, &Bag::new(), None);
    let mut lines = lines(&text);
    assert_eq!(
        Bag::read_tytxl_blocks(&registry, lines.by_ref(), Some(0), 1).count(),
        0
    );
    assert_eq!(lines.next(), Some("{\"__cls\":\"Bag\"}\n"));
}

#[test]
fn count_none_reads_to_end() {
    let registry = registry();
    let text = text_of(&registry, &sample(), Some(&meta_n(1)))
        + "\n\n"
        + &text_of(&registry, &Bag::new(), Some(&meta_n(2)))
        + " \n";
    let metas = Bag::read_tytxl_blocks(&registry, lines(&text), None, 1)
        .map(|block| block.unwrap().0)
        .collect::<Vec<_>>();
    assert_eq!(metas, [Some(meta_n(1)), Some(meta_n(2))]);
}

#[test]
fn count_none_on_empty_input() {
    let registry = registry();
    assert_eq!(
        Bag::read_tytxl_blocks(&registry, Vec::<&str>::new(), None, 1).count(),
        0
    );
}

#[test]
fn blocks_are_lazy() {
    let registry = registry();
    let text = text_of(&registry, &Bag::new(), None) + &text_of(&registry, &Bag::new(), None);
    let mut lines = lines(&text);
    let mut blocks = Bag::read_tytxl_blocks(&registry, lines.by_ref(), None, 1);
    blocks.next().unwrap().unwrap();
    drop(blocks);
    assert_eq!(lines.count(), 2);
}

#[test]
fn line_separators_inside_strings() {
    let registry = registry();
    let mut bag = Bag::new();
    bag.set_item("a", "x y\u{85}z\u{2028}").unwrap();
    let text = text_of(&registry, &bag, None);
    let (_, back) = Bag::from_tytxl(&registry, lines(&text), 1).unwrap();
    assert_eq!(
        back.get_item_static("a"),
        Some(Value::from("x y\u{85}z\u{2028}"))
    );
}

// =============================================================================
// 6. Errors
// =============================================================================

fn read_error(text: &str) -> String {
    Bag::from_tytxl(&registry(), lines(text), 1).unwrap_err()
}

#[test]
fn unknown_branch_class() {
    let error = read_error(
        "{\"__cls\":\"Bag\"}\n[[],\"a\",null,\"::X\",{\"__cls\":\"Nope\"}]\n{\"__totalrows\":1}\n",
    );
    assert!(
        error.starts_with("line 2: Unknown Bag class \"Nope\""),
        "{error}"
    );
}

#[test]
fn cls_on_a_scalar() {
    let error = read_error(
        "{\"__cls\":\"Bag\"}\n[[],\"a\",null,1,{\"__cls\":\"Bag\"}]\n{\"__totalrows\":1}\n",
    );
    assert!(error.starts_with("line 2: node"), "{error}");
}

#[test]
fn child_of_a_leaf_is_unknown_parent() {
    let error = read_error(
        "{\"__cls\":\"Bag\"}\n[[],\"a\",null,1,{}]\n[[\"a\"],\"b\",null,1,{}]\n{\"__totalrows\":2}\n",
    );
    assert_eq!(error, "line 3: unknown parent [\"a\"]");
}

#[test]
fn totalrows_true_is_not_one() {
    let error = read_error("{\"__cls\":\"Bag\"}\n[[],\"a\",null,1,{}]\n{\"__totalrows\":true}\n");
    assert_eq!(error, "line 3: \"__totalrows\" is true, rows read: 1");
}

#[test]
fn invalid_nested_bag_payload() {
    let error = read_error(
        "{\"__cls\":\"Bag\"}\n[[],\"a\",null,{\"x\":\"{\\\"bad\\\":1}::X\"},{}]\n{\"__totalrows\":1}\n",
    );
    assert_eq!(error, "line 2: Invalid TYTX Bag: expected rows");
}

#[test]
fn start_line() {
    let text = "{\"__envelope\":{}}\n{\"__cls\":\"Bag\"}\n[[],\"a\",null,1]\n";
    let mut lines = lines(text);
    lines.next();
    let error = Bag::from_tytxl(&registry(), lines, 2).unwrap_err();
    assert!(error.starts_with("line 3: row is not an array"), "{error}");
}

#[test]
fn start_line_at_end_of_input() {
    let error = Bag::read_tytxl_blocks(&registry(), ["\n", "\n"], Some(1), 3)
        .collect::<Result<Vec<_>, _>>()
        .unwrap_err();
    assert!(error.starts_with("line 5: truncated input"), "{error}");
}

#[test]
fn header_class_must_be_text() {
    let error =
        Bag::from_tytxl(&registry(), ["{\"__cls\":1}\n", "{\"__totalrows\":0}\n"], 1).unwrap_err();
    assert_eq!(error, "line 1: unknown Bag class 1");
}

// =============================================================================
// 7. to_tytx
// =============================================================================

#[test]
fn compact_payload_not_read() {
    let wire = r#"{"rows":[[null,"a",null,"::X",{}],[0,"b",null,1,{}]],"paths":{"0":"a"}}::X"#;
    let error =
        Bag::from_tytx(&registry(), &Encoded::from(wire), Transport::Json, true).unwrap_err();
    assert!(error.contains("Invalid TYTX parent path"), "{error}");
}

#[test]
fn resolver_payload_without_spaces() {
    let registry = registry();
    let mut bag = Bag::new();
    bag.set_item("id", Value::Resolver(Resolver::uuid(UuidVersion::V4)))
        .unwrap();
    let wire = bag.to_tytx(&registry, Transport::Json).unwrap().cast_str();
    assert!(wire.contains(r#"\"args\":[\"uuid4\"]"#), "{wire}");
    assert!(!wire.contains(", ") && !wire.contains(": "), "{wire}");
}

#[test]
fn msgpack_still_round_trips() {
    let registry = registry();
    let packed = sample().to_tytx(&registry, Transport::Msgpack).unwrap();
    let back = Bag::from_tytx(&registry, &packed, Transport::Msgpack, true).unwrap();
    assert_eq!(back.get_item_static("a.b"), Some(decimal("1.5")));
}
