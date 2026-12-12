//! Line framing of `.tytxl`, shared by `Bag::to_tytxl` and the `.tytxl` readers.
//!
//! Python `genro_bag/_tytxl_wire.py`.
//!
//! A `.tytxl` block is JSON Lines: a header `{"__cls":...}`, one row per
//! node, a closing `{"__totalrows":N}`. The specification is in
//! genro-bag `docs/bag/tytxl.md`.
//!
//! Writing
//!     One JSON value per line, without spaces, non-ASCII as UTF-8, object keys
//!     in insertion order, every line closed by LF. A float is the shortest text
//!     that reads back to the same value (Python `repr`).
//!
//! Reading
//!     A reader accepts LF, CRLF and a last line without LF. A line that holds
//!     only JSON whitespace (space, tab, CR, LF) is ignored. Line numbers count
//!     from line 1 of the document, ignored lines included. A caller that read the
//!     first lines itself gives the number of the first line it passes. At the end
//!     of the input the reader gets `END_OF_INPUT`, numbered as the line after
//!     the last one.
//!
//! Python also has `numbered_records_async`. Rust has no async readers.
use genro_tytx::{json_loads, Value as TytxValue};

use crate::bag::json_dumps;

pub const META_KEY: &str = "__meta";
pub const TOTALROWS_KEY: &str = "__totalrows";
pub const JSON_WHITESPACE: &str = " \t\r\n";

/// A record of `numbered_records`: the JSON value of a line, or `END_OF_INPUT`.
///
/// Python yields the JSON value or the `END_OF_INPUT` object. Rust has no
/// such object: a record is an `Option`, and `END_OF_INPUT` is `None`.
pub type Record = Option<TytxValue>;

pub const END_OF_INPUT: Record = None;

/// Return one record as a canonical `.tytxl` line, LF included.
pub fn encode_tytxl_line(record: &TytxValue) -> Result<String, String> {
    Ok(json_dumps(record, false, (",", ":"))? + "\n")
}

/// Return the JSON value of one line.
///
/// Errors: the line is not one JSON value.
pub fn decode_tytxl_line(line_number: usize, line: &str) -> Result<TytxValue, String> {
    json_loads(line).map_err(|_| format!("line {line_number}: invalid JSON"))
}

/// Yield (line number, JSON value) for each line that is not ignored, then END_OF_INPUT.
///
/// The first line has the number start_line. The source is read one line at a
/// time: nothing after the line in use is read.
///
/// Python yields the tuples from a generator and raises at the first invalid
/// line. Rust gives an iterator of results; it ends after an error.
pub fn numbered_records<I, S>(
    lines: I,
    start_line: usize,
) -> impl Iterator<Item = Result<(usize, Record), String>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut lines = lines.into_iter();
    let mut line_number = start_line - 1;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        for line in lines.by_ref() {
            let line = line.as_ref();
            line_number += 1;
            if !line
                .trim_matches(|c| JSON_WHITESPACE.contains(c))
                .is_empty()
            {
                let record = decode_tytxl_line(line_number, line);
                done = record.is_err();
                return Some(record.map(|record| (line_number, Some(record))));
            }
        }
        done = true;
        Some(Ok((line_number + 1, END_OF_INPUT)))
    })
}
