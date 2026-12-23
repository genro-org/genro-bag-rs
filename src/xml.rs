//! XML fragments and documents. Python and JS differ on ordinary document roots.
use crate::tytx_decode_text;
use crate::{resolver::Resolver, Bag, BagNode, Value};
use genro_tytx::Registry;
use roxmltree::Node;

/// XML presentation options corresponding to the native Python serializer.
#[derive(Default)]
pub struct XmlOptions<'a> {
    pub pretty: bool,
    pub doc_header: bool,
    pub self_closed_tags: Option<&'a [&'a str]>,
}
impl Bag {
    /// Python reads the module-level genro_tytx registry. Rust gets it as the
    /// first argument.
    pub fn from_xml(registry: &Registry, text: &str) -> Result<Self, String> {
        let doc = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
        let element = doc.root_element();
        let legacy = element.tag_name().name() == "GenRoBag";
        if legacy {
            read_children(registry, element, legacy)
        } else {
            Ok(Bag::from_nodes(vec![read_node(registry, element, false)?]))
        }
    }
    /// A complete GenRoBag document for Python legacy_mode=True.
    /// Keep ordinary XML fragment serialization independent of this format.
    pub fn to_legacy_xml(&self) -> Result<String, String> {
        let mut out = String::from("<?xml version='1.0' encoding='UTF-8'?>\n<GenRoBag>");
        let options = XmlOptions {
            self_closed_tags: Some(&[]),
            ..Default::default()
        };
        for node in self.nodes() {
            write_node(node, &mut out, &options, &[], 0, false, true)?;
        }
        out.push_str("</GenRoBag>");
        Ok(out)
    }

    /// Emit the ordered top-level elements without a wrapper.
    pub fn to_xml(&self) -> Result<String, String> {
        self.to_xml_with(&XmlOptions::default())
    }

    pub fn to_xml_with(&self, opts: &XmlOptions<'_>) -> Result<String, String> {
        let mut text = String::new();
        if opts.doc_header {
            text.push_str("<?xml version='1.0' encoding='UTF-8'?>\n");
        }
        for (i, node) in self.nodes().iter().enumerate() {
            if i > 0 && opts.pretty {
                text.push('\n');
            }
            write_node(node, &mut text, opts, &[], 0, opts.pretty, false)?;
        }
        Ok(text)
    }
}

fn read_children(registry: &Registry, element: Node, legacy: bool) -> Result<Bag, String> {
    let mut nodes = Vec::new();
    let mut labels = std::collections::HashSet::new();
    for child in element.children().filter(Node::is_element) {
        let mut node = read_node(registry, child, legacy)?;
        let label = node.label.clone();
        let mut suffix = 1;
        while !labels.insert(node.label.clone()) {
            node.label = format!("{label}_{suffix}");
            suffix += 1;
        }
        nodes.push(node);
    }
    Ok(Bag::from_nodes(nodes))
}

fn read_node(registry: &Registry, element: Node, legacy: bool) -> Result<BagNode, String> {
    let input = element.document().input_text();
    let tag = input[element.range().start + 1..]
        .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .next()
        .unwrap();
    let dtype = element.attribute("_T");
    let mut node = BagNode::new(element.attribute("_tag").unwrap_or(tag), Value::default());
    node.xml_tag = Some(tag.to_string());
    for ns in element.namespaces() {
        if element
            .parent_element()
            .is_some_and(|p| p.namespaces().any(|other| other == ns))
        {
            continue;
        }
        let key = match ns.name() {
            Some(name) => format!("xmlns:{name}"),
            None => "xmlns".into(),
        };
        node.attrs.insert(key, ns.uri().into());
    }
    for a in element.attributes() {
        let name = &input[a.range_qname()];
        match name {
            "_tag" => continue,
            "_T" if legacy => continue,
            "_resolver" => {
                node.resolver = Some(Resolver::from_wire_string(a.value())?);
                continue;
            }
            _ => {}
        }
        let value = if a.value().starts_with("::RSLV:") {
            Value::Resolver(Resolver::from_wire_string(a.value())?)
        } else {
            tytx_decode_text(registry, a.value())?
        };
        node.attrs.insert(name.to_string(), value);
    }
    if element.children().any(|n| n.is_element())
        || dtype.is_some_and(|t| t.eq_ignore_ascii_case("bag"))
    {
        node.value = Value::Bag(read_children(registry, element, legacy)?);
    } else {
        let contents: String = element
            .children()
            .filter(Node::is_text)
            .filter_map(|n| n.text())
            .collect();
        node.value = match (legacy, dtype) {
            (true, Some(code)) if code != "T" => {
                tytx_decode_text(registry, &format!("{contents}::{code}"))?
            }
            _ => contents.into(),
        };
    }
    Ok(node)
}

fn escape(text: &str, attribute: bool) -> Result<String, String> {
    let mut out = String::new();
    for ch in text.chars() {
        if !matches!(ch, '\t'|'\n'|'\r'|'\u{20}'..='\u{d7ff}'|'\u{e000}'..='\u{fffd}'|'\u{10000}'..='\u{10ffff}')
        {
            return Err("invalid XML character".into());
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\n' if attribute => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' if attribute => out.push_str("&#9;"),
            _ => out.push(ch),
        }
    }
    Ok(out)
}
fn attr(out: &mut String, k: &str, v: &str) -> Result<(), String> {
    if k.is_empty()
        || !k.chars().enumerate().all(|(i, c)| {
            c.is_alphabetic()
                || c == '_'
                || c == ':'
                || i > 0 && (c.is_numeric() || matches!(c, '.' | '-'))
        })
    {
        return Err(format!("invalid XML attribute name {k}"));
    }
    out.push(' ');
    out.push_str(k);
    out.push_str("=\"");
    out.push_str(&escape(v, true)?);
    out.push('"');
    Ok(())
}
fn scalar_text(value: &Value) -> Result<String, String> {
    match value {
        Value::Scalar(genro_tytx::Value::Null) => Ok(String::new()),
        // Python str(value).
        Value::Scalar(v) => Ok(v.to_string()),
        Value::Resolver(r) => r.to_wire_string(),
        _ => Err("compound scalar is not representable as ordinary XML text".into()),
    }
}
// XML type names follow the GenroPy catalog, including DH and BAG.
fn legacy_scalar(value: &Value) -> Result<(String, &'static str), String> {
    use genro_tytx::Value as T;
    let Value::Scalar(v) = value else {
        return Err("Expected an XML scalar".into());
    };
    let dtype = match v {
        T::Null => return Ok((String::new(), "NN")),
        T::Str(_) => "T",
        T::Int(_) => "L",
        T::Bool(_) => "B",
        T::Float(x) if x.is_finite() => "R",
        T::Decimal(_) => "N",
        T::Date(_) => "D",
        T::Time(_) => "H",
        T::DateTime(_) | T::NaiveDateTime(_) => {
            return Ok((v.to_string().replacen(' ', "T", 1), "DH"))
        }
        _ => return Err("Unsupported GenRoBag XML scalar".into()),
    };
    Ok((v.to_string(), dtype))
}

fn write_node<'a>(
    node: &'a BagNode,
    out: &mut String,
    opts: &XmlOptions<'_>,
    inherited: &[&'a str],
    depth: usize,
    pretty: bool,
    legacy: bool,
) -> Result<(), String> {
    let original = if legacy {
        node.label.as_str()
    } else {
        node.xml_tag
            .as_deref()
            .or(node.node_tag.as_deref())
            .unwrap_or(&node.label)
    };
    let mut namespaces = inherited.to_vec();
    namespaces.extend(node.attrs.keys().filter_map(|k| k.strip_prefix("xmlns:")));
    let qualified = original
        .split_once(':')
        .is_some_and(|(prefix, _)| namespaces.contains(&prefix));
    let tag = if qualified {
        original.into()
    } else if original.is_empty() {
        "_none_".into()
    } else {
        let mut cleaned = String::new();
        for c in original.chars() {
            let c = if c.is_ascii_alphanumeric() || c == '.' {
                c
            } else {
                '_'
            };
            if c != '_' || !cleaned.ends_with('_') {
                cleaned.push(c);
            }
        }
        if cleaned.as_bytes()[0].is_ascii_digit() {
            cleaned.insert(0, '_');
        }
        cleaned
    };
    if pretty {
        for _ in 0..depth {
            out.push_str("  ");
        }
    }
    out.push('<');
    out.push_str(&tag);
    if !original.is_empty() && original != tag {
        attr(out, "_tag", original)?;
    }
    if let Some(resolver) = &node.resolver {
        attr(out, "_resolver", &resolver.to_wire_string()?)?;
    }
    for (key, value) in &node.attrs {
        if legacy {
            if matches!(key.as_str(), "_T" | "_tag" | "_resolver") {
                return Err(format!("Reserved XML attribute {key}"));
            }
            let (mut text, dtype) = legacy_scalar(value)?;
            if dtype != "T" || text.contains("::") {
                text.push_str("::");
                text.push_str(dtype);
            }
            attr(out, key, &text)?;
        } else if !value.is_null() {
            attr(out, key, &scalar_text(value)?)?;
        }
    }
    let body = match &node.value {
        Value::Bag(bag) => {
            if legacy && bag.is_empty() {
                attr(out, "_T", "BAG")?;
            }
            None
        }
        v if legacy => {
            let (text, dtype) = legacy_scalar(v)?;
            if dtype != "T" {
                attr(out, "_T", dtype)?;
            }
            Some(text)
        }
        v => Some(scalar_text(v)?),
    };
    let empty = match &node.value {
        Value::Bag(bag) => bag.is_empty(),
        _ => body.as_deref() == Some(""),
    };
    if empty
        && opts
            .self_closed_tags
            .is_none_or(|tags| tags.contains(&tag.as_str()))
    {
        out.push_str("/>");
        return Ok(());
    }
    out.push('>');
    if !empty {
        if let Value::Bag(bag) = &node.value {
            let indent = pretty && node.attrs.get("xml:space") != Some(&"preserve".into());
            for child in bag.nodes() {
                if indent {
                    out.push('\n');
                }
                write_node(child, out, opts, &namespaces, depth + 1, indent, legacy)?;
            }
            if indent {
                out.push('\n');
                for _ in 0..depth {
                    out.push_str("  ");
                }
            }
        } else {
            out.push_str(&escape(body.as_deref().expect("scalar"), false)?);
        }
    }
    out.push_str("</");
    out.push_str(&tag);
    out.push('>');
    Ok(())
}
