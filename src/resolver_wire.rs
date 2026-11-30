//! Wire encoding for resolvers, shared by the serializers and the parsers.
//!
//! A resolver travels as a marked string, `::RSLV:<payload>`, which every
//! format can carry: an XML attribute, a JSON string, a TYTX value.
//!
//! Python also takes a signature key (`key`, `expires_in`) in these
//! functions. The Rust serializers take no key, so these functions take none.
//! `Resolver::from_wire_string` reads a signed payload.
use crate::resolver::Resolver;
use crate::{Attrs, Value};

pub const RESOLVER_MARKER: &str = "::RSLV:";

/// Encode a resolver as a `::RSLV:` marked string.
///
/// `where_` is the location used in error messages, e.g. "node 'a.b' attribute 'x'".
pub fn encode_resolver(resolver: &Resolver, where_: &str) -> Result<String, String> {
    resolver.to_wire_string().map_err(|err| {
        format!(
            "{where_} holds a resolver that cannot be serialized: {err}. \
             Callback-based resolvers and non-JSON parameters cannot travel."
        )
    })
}

/// Rebuild a resolver from a marked string, inert. Anything unmarked returns None.
pub fn decode_resolver(value: &Value) -> Result<Option<Resolver>, String> {
    match value.as_str() {
        Some(s) if s.starts_with(RESOLVER_MARKER) => Resolver::from_wire_string(s).map(Some),
        _ => Ok(None),
    }
}

/// Return a copy of attr with every resolver encoded.
///
/// Attributes that hold no resolver are copied untouched.
pub fn encode_attrs(attr: &Attrs, where_: &str) -> Result<Attrs, String> {
    let mut encoded = Attrs::new();
    for (k, v) in attr {
        if let Value::Resolver(resolver) = v {
            let where_ = format!("{where_} attribute {k:?}");
            encoded.insert(
                k.clone(),
                Value::from(encode_resolver(resolver, where_.trim())?),
            );
        } else {
            encoded.insert(k.clone(), v.clone());
        }
    }
    Ok(encoded)
}

/// Return a copy of attr with every marked string rebuilt as a resolver.
pub fn decode_attrs(attr: Attrs) -> Result<Attrs, String> {
    let mut decoded = Attrs::new();
    for (k, v) in attr {
        let value = match decode_resolver(&v)? {
            Some(resolver) => Value::Resolver(resolver),
            None => v,
        };
        decoded.insert(k, value);
    }
    Ok(decoded)
}
