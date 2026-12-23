use genro_bag::{Bag, Value};
/// The registry that Python has after `import genro_bag`.
fn registry() -> genro_bag::genro_tytx::Registry {
    let mut registry = genro_bag::genro_tytx::Registry::default();
    genro_bag::register_bag(&mut registry).unwrap();
    registry
}

#[test]
fn python_document_root_and_repeated_xml_elements_keep_their_source_tags() {
    let xml = "<root><item n=\"1\">A</item><item_1>B</item_1><item>C</item></root>";
    let bag = Bag::from_xml(&registry(), xml).unwrap();
    let branch = bag.get_node("root").unwrap().value.as_bag().unwrap();
    assert_eq!(
        branch
            .nodes()
            .iter()
            .map(|n| n.label.as_str())
            .collect::<Vec<_>>(),
        ["item", "item_1", "item_2"]
    );
    assert_eq!(branch.nodes()[2].xml_tag.as_deref(), Some("item"));
    assert_eq!(bag.to_xml().unwrap(), xml);
}
#[test]
fn legacy_envelope_distinguishes_typed_values_and_plain_empty_nodes() {
    let bag = Bag::from_xml(
        &registry(),
        "<GenRoBag><n _T=\"L\" scale=\"2::L\">42</n><list _T=\"BAG\"/><text/></GenRoBag>",
    )
    .unwrap();
    let n = bag.get_node("n").unwrap();
    assert_eq!(n.value, 42.into());
    assert_eq!(n.attrs["scale"], 2.into());
    assert!(matches!(bag.get_node("list").unwrap().value, Value::Bag(_)));
    assert_eq!(bag.get_node("text").unwrap().value, "".into());
}

#[test]
#[ignore = "requires the reference Python and JavaScript checkouts"]
fn compare_xml_with_python_and_js() {
    use serde_json::json;
    use std::process::Command;
    let root = Bag::from_xml(
        &registry(),
        "<root><item n=\"1\">A</item><item_1>B</item_1><item>C</item></root>",
    )
    .unwrap();
    let branch = root.get_node("root").unwrap().value.as_bag().unwrap();
    let names = |b: &Bag| {
        b.nodes()
            .iter()
            .map(|n| n.label.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    let rust =
        json!({"keys":names(&root),"labels":names(branch),"fragment":branch.to_xml().unwrap()});
    for (exe, script, expected) in [
        (
            std::env::var("GENRO_BAG_PYTHON").unwrap(),
            "tests/interop/xml_reference.py",
            rust.clone(),
        ),
        (
            "node".into(),
            "tests/interop/xml.mjs",
            json!({"keys":names(branch),"labels":names(branch),"fragment":rust["fragment"]}),
        ),
    ] {
        let run = Command::new(exe).arg(script).output().unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let observed: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
        assert_eq!(observed, expected);
    }
}

#[test]
fn pretty_xml_respects_space_preserve_and_empty_tag_policy() {
    use genro_bag::xml::XmlOptions;
    let bag = Bag::from_xml(
        &registry(),
        "<root><group xml:space=\"preserve\"><a>x</a><b>y</b></group><empty/></root>",
    )
    .unwrap();
    let xml = bag
        .to_xml_with(&XmlOptions {
            pretty: true,
            doc_header: true,
            self_closed_tags: Some(&[]),
        })
        .unwrap();
    assert_eq!(xml,"<?xml version='1.0' encoding='UTF-8'?>\n<root>\n  <group xml:space=\"preserve\"><a>x</a><b>y</b></group>\n  <empty></empty>\n</root>");
}

#[test]
fn legacy_document_preserves_types_and_ordinary_fragments() {
    let r = registry();
    let input = r#"<GenRoBag><title>A &amp; B</title><n _T="L" price="12.50::N">0</n><date _T="D">2026-12-23</date><f _T="B">False</f><empty _T="BAG"/><missing _T="NN"/><branch><text>hello::D</text></branch></GenRoBag>"#;
    let data = Bag::from_xml(&r, input).unwrap();
    let ordinary = data.to_xml().unwrap();
    let xml = data.to_legacy_xml().unwrap();
    assert!(xml.contains("<date _T=\"D\">2026-12-23</date>"));
    assert!(xml.contains("<n price=\"12.50::N\" _T=\"L\">0</n>"));
    assert_eq!(
        Bag::from_xml(&r, &xml).unwrap().to_legacy_xml().unwrap(),
        xml
    );
    assert_eq!(data.to_xml().unwrap(), ordinary);
    assert!(!ordinary.contains("GenRoBag"));
}

#[test]
fn legacy_writer_marks_native_values() {
    let mut data = Bag::new();
    data.set_item("count", 42_i64).unwrap();
    data.set_item("ok", false).unwrap();
    data.set_item("nothing", Value::default()).unwrap();
    let xml = data.to_legacy_xml().unwrap();
    assert!(xml.contains("<count _T=\"L\">42</count>"));
    assert!(xml.contains("<ok _T=\"B\">False</ok>"));
    assert!(xml.contains("<nothing _T=\"NN\"></nothing>"));
}

#[test]
fn legacy_tag_keeps_original_label_after_read_and_save() {
    let r = registry();
    let data = Bag::from_xml(
        &r,
        r#"<GenRoBag><not_key _tag="not-key">hello</not_key></GenRoBag>"#,
    )
    .unwrap();
    let xml = data.to_legacy_xml().unwrap();
    let saved = Bag::from_xml(&r, &xml).unwrap();
    assert_eq!(saved.nodes()[0].label, "not-key");
}
