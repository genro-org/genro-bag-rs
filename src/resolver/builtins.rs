//! Native UUID and environment resolvers. Decoders never opt into using these
//! loaders automatically; an application explicitly registers each class.
use super::{CachePolicy, Resolver, ResolverError, ResolverOptions, ResolverRegistry, RetryPolicy};
use crate::{Attrs, Value};
use genro_tytx::Registry;
use serde_json::{json, Map, Value as Json};
use std::sync::OnceLock;
use uuid::Uuid;

const UUID_CLASS: (&str, &str) = ("genro_bag.resolvers.uuid_resolver", "UuidResolver");
const ENV_CLASS: (&str, &str) = ("genro_bag.resolvers.env_resolver", "EnvResolver");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UuidVersion {
    V1,
    V4,
}
impl UuidVersion {
    fn generate(self) -> String {
        static NODE: OnceLock<[u8; 6]> = OnceLock::new();
        match self {
            Self::V4 => Uuid::new_v4(),
            Self::V1 => Uuid::now_v1(NODE.get_or_init(|| {
                // RFC 9562: a random, process-local node identifier has the
                // multicast bit set so it cannot collide with a network card.
                let mut node: [u8; 6] = Uuid::new_v4().into_bytes()[..6].try_into().unwrap();
                node[0] |= 1;
                node
            })),
        }
        .to_string()
    }
}

impl Resolver {
    pub fn uuid(version: UuidVersion) -> Self {
        let version = match version {
            UuidVersion::V1 => "uuid1",
            UuidVersion::V4 => "uuid4",
        };
        let kwargs = json!({"version":version,"cache_time":-1,"read_only":false});
        let mut r = uuid_resolver(&[], kwargs.as_object().unwrap()).unwrap();
        r.attach_description(description(UUID_CLASS, json!([version]), kwargs));
        r
    }

    /// Read the variable on each call. Defaults optionally go through the same
    /// TYTX type conversion as an environment string.
    ///
    /// Python `load()` reads the module-level genro_tytx registry. The
    /// resolver keeps a copy of `registry` for the dtype conversion.
    pub fn environment(
        registry: &Registry,
        variable: &str,
        default: Json,
        dtype: Option<&str>,
    ) -> Self {
        let kw = json!({"var_name":variable,"default":default,"dtype":dtype,"cache_time":0,"read_only":false});
        let mut r = env_resolver(registry.clone(), &[], kw.as_object().unwrap()).unwrap();
        r.attach_description(description(ENV_CLASS, json!([variable]), kw));
        r
    }
}

impl ResolverRegistry {
    pub fn register_uuid(&mut self) -> Result<(), String> {
        self.register(UUID_CLASS.0, UUID_CLASS.1, uuid_resolver)
    }

    /// A descriptor can choose an environment variable at read time. Register
    /// this class only for documents whose loaders the application trusts.
    ///
    /// The resolvers that the factory builds keep a copy of `registry`.
    pub fn register_environment(&mut self, registry: &Registry) -> Result<(), String> {
        let registry = registry.clone();
        self.register(ENV_CLASS.0, ENV_CLASS.1, move |args, kw| {
            env_resolver(registry.clone(), args, kw)
        })
    }
}

fn description(id: (&str, &str), args: Json, kwargs: Json) -> String {
    format!(
        "::RSLV:{}",
        json!({"resolver_module":id.0,"resolver_class":id.1,"args":args,"kwargs":kwargs})
    )
}

fn options(
    kw: &Map<String, Json>,
    default_cache: f64,
    parameters: Attrs,
) -> Result<ResolverOptions, String> {
    let seconds = kw
        .get("cache_time")
        .map(|v| v.as_f64().ok_or("cache_time must be a number"))
        .transpose()?
        .unwrap_or(default_cache);
    let cache = CachePolicy::from_seconds(seconds).map_err(|e| e.to_string())?;
    let read_only = kw
        .get("read_only")
        .filter(|v| !v.is_null())
        .map(|v| v.as_bool().ok_or("read_only must be a boolean"))
        .transpose()?
        .unwrap_or(false);
    Ok(ResolverOptions {
        cache,
        read_only,
        parameters,
    })
}

fn configure(mut resolver: Resolver, kw: &Map<String, Json>) -> Result<Resolver, String> {
    resolver.0.as_bag = !resolver.0.options.read_only;
    if let Some(v) = kw.get("as_bag").filter(|v| !v.is_null()) {
        resolver = resolver.with_as_bag(v.as_bool().ok_or("as_bag must be a boolean")?);
    }
    if let Some(p) = kw.get("retry_policy").filter(|v| !v.is_null()) {
        let policy = match p.as_str() {
            Some("network") => RetryPolicy::network(),
            Some("aggressive") => RetryPolicy::aggressive(),
            Some("gentle") => RetryPolicy::gentle(),
            _ => return Err("unsupported serialized retry policy".into()),
        };
        resolver = resolver.with_retry(policy);
    }
    Ok(resolver)
}

fn uuid_resolver(args: &[Json], kw: &Map<String, Json>) -> Result<Resolver, String> {
    if args.len() > 1 {
        return Err("UuidResolver takes at most one positional argument".into());
    }
    let version = kw
        .get("version")
        .or(args.first())
        .map(|v| v.as_str().ok_or("version must be text"))
        .transpose()?
        .unwrap_or("uuid4")
        .to_owned();
    let r = Resolver::callback(options(kw, -1.0, Attrs::new())?, move |_| {
        let kind = match version.as_str() {
            "uuid1" => UuidVersion::V1,
            "uuid4" => UuidVersion::V4,
            _ => {
                return Err(ResolverError::Load(format!(
                    "unsupported UUID version: {version}"
                )))
            }
        };
        Ok(Value::from(kind.generate()))
    });
    configure(r, kw)
}

fn env_resolver(
    registry: Registry,
    args: &[Json],
    kw: &Map<String, Json>,
) -> Result<Resolver, String> {
    if args.len() > 1 {
        return Err("EnvResolver takes at most one positional argument".into());
    }
    let var = kw
        .get("var_name")
        .or(args.first())
        .and_then(Json::as_str)
        .ok_or("EnvResolver requires a var_name string")?;
    let dtype = kw
        .get("dtype")
        .filter(|v| !v.is_null())
        .map(|v| v.as_str().ok_or("dtype must be text"))
        .transpose()?
        .map(str::to_owned);
    let default = kw.get("default").cloned().unwrap_or(Json::Null);
    let params = Attrs::from([("var_name".into(), Value::from(var))]);
    let r = Resolver::callback(options(kw, 0.0, params)?, move |p| {
        let Some(Value::Scalar(genro_tytx::Value::Str(name))) = p.get("var_name") else {
            return Err(ResolverError::Load("var_name must be a string".into()));
        };
        // std::env::var panics on invalid OS keys. A Python lookup with one
        // of those names has no matching variable and returns its default.
        let found = if name.is_empty() || name.contains(['=', '\0']) {
            None
        } else {
            std::env::var(name).ok()
        };
        let value = found.map_or_else(|| Value::from(default.clone()), Value::from);
        let Some(dtype) = dtype.as_deref().filter(|_| !value.is_null()) else {
            return Ok(value);
        };
        // Python tytx_decode(f"{value}::{dtype}"): str(value) of the value.
        let text = value.tytx_value(&registry).map_err(ResolverError::Load)?;
        crate::tytx_decode_text(&registry, &format!("{text}::{dtype}")).map_err(ResolverError::Load)
    });
    configure(r, kw)
}
