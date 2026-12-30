//! Python `BagParser` (bag/_parse.py): from_tytx, from_tytxl,
//! read_tytxl_blocks and from_json.
//!
//! The registry is the first argument: Python reads the module-level
//! genro_tytx registry.
use super::*;
use crate::resolver_wire::{decode_attrs, decode_resolver};
use crate::subtype_wire::{get_inherited_class, get_subtype_class, BagClass, CLS_ATTRIBUTE};
use crate::tytxl_wire::{encode_tytxl_line, numbered_records, Record, META_KEY, TOTALROWS_KEY};
use genro_tytx::{
    from_tytx as tytx_decode, from_tytx_iter, get_subtype_dict, Encoded, Registry, Transport,
    Value as TytxValue,
};
use std::collections::HashMap;

type Result<T> = std::result::Result<T, String>;

/// Rust-only limit on the length of a parent path. A deeper tree overflows
/// the stack of the recursive Bag functions (drop, clone, comparison).
const MAX_PARENT_PATH: usize = 128;

/// The nodes of one Bag of `from_tytx_payload`, before the tree is built.
/// A branch node carries the index of its child Bag.
type Slot = IndexMap<String, (BagNode, Option<usize>)>;

impl Bag {
    /// Python `cls()`: a new empty Bag of a class.
    pub fn with_class(cls: BagClass) -> Self {
        Self {
            wire_class: cls,
            ..Self::default()
        }
    }

    // ==================== from_tytx ====================

    /// Read ordinary JSON or TYTX, restoring a marked Bag or converting data.
    ///
    /// Only dict/list roots and explicitly typed Bags are accepted. A marked
    /// Bag retains its original structure regardless of recursive.
    ///
    /// Python also takes sign_key.
    pub fn from_tytx(
        registry: &Registry,
        data: &Encoded,
        transport: Transport,
        recursive: bool,
    ) -> Result<Self> {
        if transport == Transport::Xml {
            return Err("Unsupported transport: xml".into());
        }
        let text;
        let data = match (transport, data) {
            (Transport::Json, Encoded::Bytes(bytes)) => {
                text = Encoded::Str(String::from_utf8(bytes.clone()).map_err(|e| e.to_string())?);
                &text
            }
            _ => data,
        };
        // Python `cls.__tytx_suffix__`: Rust reads with the Bag class.
        let cls = BagClass::default();
        let suffix = format!("::{}", cls.suffix());
        if let Encoded::Str(data) = data {
            if let Some(payload) = data.strip_suffix(&suffix) {
                return Self::from_tytx_payload(registry, &cls, payload);
            }
        }
        let decoded = tytx_decode(
            registry,
            Some(data),
            (transport != Transport::Json).then_some(transport),
        )
        .map_err(|e| e.to_string())?;
        let decoded = Value::from(decoded);
        if let Value::Bag(decoded) = decoded {
            return Ok(decoded);
        }
        if !matches!(decoded, Value::Object(_) | Value::List(_)) {
            return Err("from_tytx requires a dict, list or typed Bag root".into());
        }
        Self::from_value(decoded, recursive).map_err(|e| e.to_string())
    }

    /// Registry hook: decode only a payload explicitly identified as a Bag.
    ///
    /// cls is Python `cls`: the class whose hook reads the payload.
    pub fn from_tytx_payload(registry: &Registry, cls: &BagClass, data: &str) -> Result<Self> {
        let suffix = cls.suffix();
        let default_class = get_inherited_class(registry, None, suffix)?;
        if data.is_empty() {
            return Ok(Self::with_class(default_class));
        }
        let parsed = tytx_decode(registry, Some(&Encoded::Str(data.to_owned())), None)
            .map_err(|e| e.to_string())?;
        let TytxValue::Dict(mut parsed) = parsed else {
            return Err("Invalid TYTX Bag: expected rows".into());
        };
        let Some(TytxValue::List(rows)) = parsed.shift_remove("rows") else {
            return Err("Invalid TYTX Bag: expected rows".into());
        };

        let root_class = match parsed.get(CLS_ATTRIBUTE) {
            Some(TytxValue::Str(root_cls)) => get_subtype_class(registry, suffix, root_cls)?,
            Some(root_cls) => {
                return Err(format!(
                    "Unknown Bag class {} for TYTX type {suffix:?}",
                    root_cls.repr()
                ))
            }
            None => default_class,
        };
        let mut loader = TytxRowLoader::new(root_class);

        for row in rows {
            let TytxValue::List(row) = row else {
                return Err("Invalid TYTX Bag row".into());
            };
            let Ok([parent_ref, label, tag, value, attr]) = <[TytxValue; 5]>::try_from(row) else {
                return Err("Invalid TYTX Bag row".into());
            };
            let parent_path = match parent_ref {
                TytxValue::Null => TytxValue::Str(String::new()),
                parent_ref => parent_ref,
            };
            let parent_path: Vec<String> = match parent_path {
                TytxValue::List(items) => items
                    .into_iter()
                    .map(|item| match item {
                        TytxValue::Str(s) => Ok(s),
                        _ => Err("Invalid TYTX parent path".to_owned()),
                    })
                    .collect::<Result<_>>()?,
                TytxValue::Str(s) if s.is_empty() => Vec::new(),
                TytxValue::Str(s) => s.split('.').map(str::to_owned).collect(),
                _ => return Err("Invalid TYTX parent path".into()),
            };
            loader.add_row(registry, parent_path, label, tag, value, attr)?;
        }

        Ok(loader.bag())
    }

    // ==================== from_tytxl ====================

    /// Read ONE `.tytxl` block and return `(meta, bag)`.
    ///
    /// The class of the bag is the `__cls` of the header, looked up in the
    /// subtype dictionary of "X". meta is None when the header has no
    /// `__meta`. The reader consumes the lines up to and including
    /// `__totalrows` and reads nothing more. See genro-bag `docs/bag/tytxl.md`.
    ///
    /// lines: Iterator of text lines. Pass `lines.by_ref()` to read what
    /// follows the block. Split a text on LF only (`str::split_inclusive('\n')`
    /// or `BufRead::lines`), never on U+2028 or other characters that a
    /// string value may hold.
    ///
    /// start_line: Number of the first line of lines in the document, for
    /// error messages. A caller that read the first lines of the document
    /// itself gives the number of the next line. Python defaults it to 1.
    ///
    /// Errors: invalid block, with its line number.
    ///
    /// Python also takes sign_key and async iterables. Rust has no signing:
    /// a signed resolver token stays opaque. Rust has no async readers.
    pub fn from_tytxl<I, S>(
        registry: &Registry,
        lines: I,
        start_line: usize,
    ) -> Result<(Option<Value>, Self)>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        read_tytxl_block(registry, numbered_records(lines, start_line))
    }

    /// Read `.tytxl` blocks one after the other, yielding `(meta, bag)`.
    ///
    /// lines: Iterator of text lines (see from_tytxl).
    ///
    /// count: Number of blocks to read. The reader stops after the last one
    /// and the caller reads what follows. None reads blocks until the end of
    /// the input.
    ///
    /// start_line: As from_tytxl.
    ///
    /// Errors: invalid block, missing block, or a line that is not a header
    /// where a block must start. The iterator ends after an error.
    ///
    /// Python also takes sign_key and async iterables (see from_tytxl).
    pub fn read_tytxl_blocks<'r, I, S>(
        registry: &'r Registry,
        lines: I,
        count: Option<usize>,
        start_line: usize,
    ) -> impl Iterator<Item = Result<(Option<Value>, Self)>> + 'r
    where
        I: IntoIterator<Item = S> + 'r,
        S: AsRef<str> + 'r,
    {
        read_tytxl_blocks(registry, numbered_records(lines, start_line), count)
    }

    // ==================== from_json ====================

    /// Deprecated modern reader alias.
    ///
    /// Python also takes sign_key and the legacy options.
    #[deprecated(note = "Use from_tytx.")]
    pub fn from_json(registry: &Registry, source: &str, recursive: bool) -> Result<Self> {
        Self::from_tytx(
            registry,
            &Encoded::Str(source.to_owned()),
            Transport::Json,
            recursive,
        )
    }
}

// =============================================================================
// Internal TYTX row loading, shared by from_tytx and the .tytxl readers
// =============================================================================

/// Build a Bag from TYTX rows, parent before child.
///
/// Python keeps `bag` (the root Bag) and `path_to_bag` (path -> Bag object).
/// A Rust Bag owns its children, so the Bags wait in `bags` and
/// `path_to_bag` holds their index. `bag()` builds the tree after the last
/// row. Python also keeps `sign_key`: Rust has no signing.
struct TytxRowLoader {
    bags: Vec<(BagClass, Slot)>,
    path_to_bag: HashMap<Vec<String>, usize>,
}

impl TytxRowLoader {
    /// Python `_TytxRowLoader(root_class(), sign_key)`.
    fn new(root_class: BagClass) -> Self {
        Self {
            bags: vec![(root_class, Slot::new())],
            path_to_bag: HashMap::from([(Vec::new(), 0)]),
        }
    }

    /// Append the node of one decoded row to its parent branch.
    ///
    /// Python receives label, tag and attr as Python values. Rust checks
    /// their types here.
    fn add_row(
        &mut self,
        registry: &Registry,
        parent_path: Vec<String>,
        label: TytxValue,
        tag: TytxValue,
        value: TytxValue,
        attr: TytxValue,
    ) -> Result<()> {
        if parent_path.len() > MAX_PARENT_PATH {
            return Err("TYTX parent path exceeds depth limit".into());
        }
        let Some(&parent_bag) = self.path_to_bag.get(&parent_path) else {
            return Err(format!(
                "Missing or undecodable TYTX parent branch: {parent_path:?}"
            ));
        };
        let TytxValue::Str(label) = label else {
            return Err("Bag labels must be strings".into());
        };
        let tag = match tag {
            TytxValue::Null => None,
            TytxValue::Str(tag) => Some(tag),
            _ => return Err("Bag node tags must be strings".into()),
        };
        let mut full_path = parent_path;
        full_path.push(label.clone());
        let attr = match attr {
            TytxValue::Null => Attrs::new(),
            TytxValue::Dict(attr) => attr.into_iter().map(|(k, v)| (k, v.into())).collect(),
            _ => return Err("Invalid TYTX Bag attributes".into()),
        };
        let mut attr = decode_attrs(attr)?;

        let branch_cls = attr.shift_remove(CLS_ATTRIBUTE);
        let value = Value::from(value);
        if let Value::Bag(value) = &value {
            // Rows carry empty branches; descendants are populated by later rows.
            let branch_suffix = value.wire_class().suffix();
            let child_class = match &branch_cls {
                Some(Value::Scalar(TytxValue::Str(branch_cls))) => {
                    get_subtype_class(registry, branch_suffix, branch_cls)?
                }
                Some(branch_cls) => {
                    return Err(format!(
                        "Unknown Bag class {branch_cls:?} for TYTX type {branch_suffix:?}"
                    ))
                }
                None => {
                    get_inherited_class(registry, Some(&self.bags[parent_bag].0), branch_suffix)?
                }
            };
            let child_bag = self.bags.len();
            self.bags.push((child_class, Slot::new()));
            append_literal(
                &mut self.bags[parent_bag].1,
                label,
                Value::default(),
                attr,
                None,
                tag,
                Some(child_bag),
            );
            self.path_to_bag.insert(full_path, child_bag);
        } else if branch_cls.is_some() {
            return Err(format!(
                "node {full_path:?}: reserved {CLS_ATTRIBUTE:?} on a scalar"
            ));
        } else {
            let resolver = decode_resolver(&value)?;
            if resolver.is_some() {
                append_literal(
                    &mut self.bags[parent_bag].1,
                    label,
                    Value::default(),
                    attr,
                    resolver,
                    tag,
                    None,
                );
            } else {
                append_literal(
                    &mut self.bags[parent_bag].1,
                    label,
                    value,
                    attr,
                    None,
                    tag,
                    None,
                );
            }
        }
        Ok(())
    }

    /// Python `loader.bag`: the root Bag.
    ///
    /// Rust builds the tree here: a child Bag always has a higher index than
    /// its parent.
    fn bag(self) -> Bag {
        let mut built: Vec<Option<Bag>> = Vec::with_capacity(self.bags.len());
        built.resize_with(self.bags.len(), || None);
        for (index, (class, slot)) in self.bags.into_iter().enumerate().rev() {
            let mut bag = Bag::with_class(class);
            let mut nodes = Vec::with_capacity(slot.len());
            for (mut node, child) in slot.into_values() {
                if let Some(child) = child {
                    node.value = Value::Bag(built[child].take().expect("child Bag built"));
                }
                nodes.push(node);
            }
            bag.nodes = nodes.into();
            built[index] = Some(bag);
        }
        built[0].take().expect("root Bag built")
    }
}

// =============================================================================
// Internal .tytxl block reading
// =============================================================================

/// Read one `.tytxl` block from numbered records, one record at a time.
///
/// `read` takes each record and returns true after `__totalrows`.
/// Every error names the line of the record that caused it.
///
/// Python also keeps `sign_key`: Rust has no signing. Rust keeps the
/// registry, which Python reads from the module-level genro_tytx registry.
struct TytxlBlockReader<'r> {
    registry: &'r Registry,
    meta: Option<Value>,
    loader: Option<TytxRowLoader>,
    rowcount: usize,
}

impl<'r> TytxlBlockReader<'r> {
    fn new(registry: &'r Registry) -> Self {
        Self {
            registry,
            meta: None,
            loader: None,
            rowcount: 0,
        }
    }

    /// Read one record. Return true when the block is complete.
    fn read(&mut self, line_number: usize, record: Record) -> Result<bool> {
        let Some(record) = record else {
            // END_OF_INPUT
            let expected = if self.loader.is_none() {
                "a block header".to_owned()
            } else {
                format!("\"{TOTALROWS_KEY}\"")
            };
            return Err(format!(
                "line {line_number}: truncated input: end of input before {expected}"
            ));
        };
        if self.loader.is_none() {
            self.read_header(line_number, record)?;
            return Ok(false);
        }
        if let TytxValue::Dict(fields) = &record {
            if fields.contains_key(CLS_ATTRIBUTE) {
                return Err(format!("line {line_number}: header inside a block"));
            }
            if let Some(totalrows) = fields.get(TOTALROWS_KEY) {
                self.read_totalrows(line_number, totalrows)?;
                return Ok(true);
            }
        }
        match record {
            TytxValue::List(row) if row.len() == 5 => {
                self.read_row(line_number, row)?;
                Ok(false)
            }
            _ => Err(format!(
                "line {line_number}: row is not an array of 5 items"
            )),
        }
    }

    /// Read the header: create the root Bag and keep the metadata.
    fn read_header(&mut self, line_number: usize, record: TytxValue) -> Result<()> {
        let root_name = match &record {
            TytxValue::Dict(fields) if fields.contains_key(CLS_ATTRIBUTE) => {
                fields[CLS_ATTRIBUTE].clone()
            }
            _ => {
                return Err(format!(
                    "line {line_number}: missing block header: expected an object with \"{CLS_ATTRIBUTE}\""
                ))
            }
        };
        let subtypes = get_subtype_dict(self.registry, "X");
        let root_class = match &root_name {
            TytxValue::Str(name) if subtypes.contains_key(name) => {
                BagClass::new(subtypes[name], "X")
            }
            _ => {
                return Err(format!(
                    "line {line_number}: unknown Bag class {}",
                    encode_tytxl_line(&root_name)?.trim()
                ))
            }
        };
        self.meta = match self.decode_record(line_number, record)? {
            TytxValue::Dict(mut fields) => fields.shift_remove(META_KEY).map(Value::from),
            _ => unreachable!("the header is an object"),
        };
        self.loader = Some(TytxRowLoader::new(root_class));
        Ok(())
    }

    /// Decode one row and append its node.
    fn read_row(&mut self, line_number: usize, record: Vec<TytxValue>) -> Result<()> {
        let raw_parent_path = record[0].clone();
        let TytxValue::List(decoded) = self.decode_record(line_number, TytxValue::List(record))?
        else {
            unreachable!("a row is an array")
        };
        let [parent_path, label, tag, value, attr] =
            <[TytxValue; 5]>::try_from(decoded).expect("a row has 5 items");
        let loader = self.loader.as_mut().expect("the header is read");
        // Python `tuple(parent_path) not in path_to_bag`: a parent path that
        // holds anything else than strings is not in it.
        let parent_path = match parent_path {
            TytxValue::List(items) => items
                .into_iter()
                .map(|item| match item {
                    TytxValue::Str(s) => Some(s),
                    _ => None,
                })
                .collect::<Option<Vec<String>>>()
                .filter(|path| loader.path_to_bag.contains_key(path)),
            _ => None,
        };
        let Some(parent_path) = parent_path else {
            return Err(format!(
                "line {line_number}: unknown parent {}",
                encode_tytxl_line(&raw_parent_path)?.trim()
            ));
        };
        loader
            .add_row(self.registry, parent_path, label, tag, value, attr)
            .map_err(|err| format!("line {line_number}: {err}"))?;
        self.rowcount += 1;
        Ok(())
    }

    /// Check the closing line against the rows read.
    fn read_totalrows(&self, line_number: usize, totalrows: &TytxValue) -> Result<()> {
        // Python `isinstance(totalrows, bool) or totalrows != self.rowcount`:
        // a float equal to the count is equal to it.
        let equal = match totalrows {
            TytxValue::Int(n) => usize::try_from(*n).is_ok_and(|n| n == self.rowcount),
            TytxValue::Float(f) => *f == self.rowcount as f64,
            _ => false,
        };
        if !equal {
            return Err(format!(
                "line {line_number}: \"{TOTALROWS_KEY}\" is {}, rows read: {}",
                encode_tytxl_line(totalrows)?.trim(),
                self.rowcount
            ));
        }
        Ok(())
    }

    /// Hydrate the TYTX-typed values of one record.
    ///
    /// Python adds the line number to a BagSerializationError and lets other
    /// errors go up unchanged. A Bag hook error comes out of genro-tytx as
    /// a ValueError, so Rust adds the line number to a ValueError.
    fn decode_record(&self, line_number: usize, record: TytxValue) -> Result<TytxValue> {
        match from_tytx_iter(self.registry, [record])
            .next()
            .expect("one record gives one value")
        {
            Ok(value) => Ok(value),
            Err(err @ genro_tytx::Error::ValueError(_)) => {
                Err(format!("line {line_number}: {err}"))
            }
            Err(err) => Err(err.to_string()),
        }
    }

    /// Return (meta, bag) of the complete block.
    fn result(self) -> (Option<Value>, Bag) {
        let loader = self.loader.expect("the header is read");
        (self.meta, loader.bag())
    }
}

/// Read one block from numbered records.
fn read_tytxl_block(
    registry: &Registry,
    records: impl Iterator<Item = Result<(usize, Record)>>,
) -> Result<(Option<Value>, Bag)> {
    let mut reader = TytxlBlockReader::new(registry);
    for item in records {
        let (line_number, record) = item?;
        if reader.read(line_number, record)? {
            break;
        }
    }
    Ok(reader.result())
}

/// Read count blocks, or blocks until the end of the input when count is None.
///
/// Python is a generator. Rust gives an iterator that ends after an error.
fn read_tytxl_blocks<'r>(
    registry: &'r Registry,
    mut records: impl Iterator<Item = Result<(usize, Record)>> + 'r,
    count: Option<usize>,
) -> impl Iterator<Item = Result<(Option<Value>, Bag)>> + 'r {
    let mut blocks = 0;
    let mut done = false;
    std::iter::from_fn(move || {
        if done || count.is_some_and(|count| blocks >= count) {
            return None;
        }
        let block = (|| {
            let (line_number, record) = records.next().expect("END_OF_INPUT ends the records")?;
            if record.is_none() && count.is_none() {
                return Ok(None);
            }
            let mut reader = TytxlBlockReader::new(registry);
            reader.read(line_number, record)?;
            for item in records.by_ref() {
                let (line_number, record) = item?;
                if reader.read(line_number, record)? {
                    break;
                }
            }
            Ok(Some(reader.result()))
        })();
        match block {
            Ok(Some(block)) => {
                blocks += 1;
                Some(Ok(block))
            }
            Ok(None) => {
                done = true;
                None
            }
            Err(err) => {
                done = true;
                Some(Err(err))
            }
        }
    })
}

/// Python `Bag._append_literal(label, value, attr, resolver, node_tag)`:
/// append a node to an offline Bag without interpreting label syntax.
///
/// Python `self._nodes[label] = node` keeps the position of a label that is
/// already there and replaces its node. The IndexMap insert does the same.
/// child is the index of the child Bag of a branch node in `bags`.
fn append_literal(
    slot: &mut Slot,
    label: String,
    value: Value,
    attr: Attrs,
    resolver: Option<crate::resolver::Resolver>,
    node_tag: Option<String>,
    child: Option<usize>,
) {
    let mut node = BagNode::new(label.clone(), value);
    node.attrs = attr;
    node.node_tag = node_tag;
    node.resolver = resolver;
    slot.insert(label, (node, child));
}
