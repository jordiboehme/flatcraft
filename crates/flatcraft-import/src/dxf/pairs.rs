//! The pairs of a DXF: a number that says what a value is (the group code)
//! and the value, in a text file each on its own line.

use std::fmt;

use crate::ImportError;

/// A detail for `ImportError::Parse`.
pub(super) const NOT_A_DXF: &str = "it is not a DXF drawing FlatCraft can read";
const CUT_OFF: &str = "it ends in the middle, so a part of it is missing. Save it again as DXF in the app it comes from";

/// How a binary file starts.
const SENTINEL: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0";

/// The largest number a drawing may use. Real ones stay far below, and
/// numbers up to this can be multiplied without a second thought.
pub(super) const MAX_NUMBER: f64 = 1e15;

/// Where a pair is in the file, for the messages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Place {
    Line(usize),
    Byte(usize),
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Place::Line(n) => write!(f, "line {n}"),
            Place::Byte(n) => write!(f, "byte {n}"),
        }
    }
}

pub(super) fn damaged(detail: impl Into<String>) -> ImportError {
    ImportError::Parse(detail.into())
}

/// [`damaged`] for a file that has lost something, with what to do.
pub(super) fn broken(detail: String) -> ImportError {
    damaged(detail + ". Save it again as DXF in the app it comes from")
}

#[derive(Debug, Clone, Copy)]
enum Value<'a> {
    Text(&'a [u8]),
    Number(f64),
    /// Bytes of a picture and the like, never looked at.
    Bytes,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Pair<'a> {
    pub code: i32,
    value: Value<'a>,
    /// Where the value is.
    pub at: Place,
}

impl<'a> Pair<'a> {
    /// The value as text without spaces around it; empty for a number.
    pub fn text(&self) -> &'a [u8] {
        match self.value {
            Value::Text(t) => t.trim_ascii(),
            _ => b"",
        }
    }

    pub fn is(&self, code: i32, text: &[u8]) -> bool {
        self.code == code && self.text() == text
    }

    pub fn number(&self) -> Result<f64, ImportError> {
        let number = match self.value {
            Value::Number(n) => Some(n),
            Value::Text(t) => std::str::from_utf8(t)
                .ok()
                .and_then(|t| t.trim().parse().ok()),
            Value::Bytes => None,
        };
        match number {
            Some(n) if n.abs() <= MAX_NUMBER => Ok(n),
            Some(n) if !n.is_nan() => Err(broken(format!(
                "the number at {} is far too large",
                self.at
            ))),
            _ => Err(broken(format!(
                "{} holds no number, but one belongs there",
                self.at
            ))),
        }
    }

    /// A number without a fraction: a count, a colour or a set of flags.
    pub fn whole(&self) -> Result<i64, ImportError> {
        let n = self.number()?;
        if n.fract() != 0.0 {
            return Err(broken(format!(
                "{} holds a fraction where a whole number belongs",
                self.at
            )));
        }
        // At most MAX_NUMBER, so nothing is lost.
        Ok(n as i64)
    }
}

enum Format {
    /// The byte a line ends with.
    Text(u8),
    /// Whether the codes have two bytes (R13 and later) or one (R12).
    Binary { wide: bool },
}

/// Reads the pairs once from start to end and keeps none of them.
pub(super) struct Pairs<'a> {
    bytes: &'a [u8],
    at: usize,
    line: usize,
    format: Format,
    back: Option<Pair<'a>>,
}

impl<'a> Pairs<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        let mut pairs = Pairs {
            bytes,
            at: 0,
            line: 0,
            format: Format::Text(b'\n'),
            back: None,
        };
        if bytes.starts_with(SENTINEL) {
            pairs.at = SENTINEL.len();
            // The first code is 0, or 999 for a comment. As one byte, 0 is
            // followed by the name of the pair and 999 starts with 255.
            let wide = matches!(bytes.get(pairs.at..pairs.at + 2), Some([0, 0] | [0xe7, 3]));
            pairs.format = Format::Binary { wide };
        } else {
            if bytes.starts_with(b"\xef\xbb\xbf") {
                pairs.at = 3;
            }
            if !bytes.contains(&b'\n') {
                pairs.format = Format::Text(b'\r');
            }
        }
        pairs
    }

    /// The next pair, comments skipped. A file ends with a pair of its own,
    /// so one that has no more was cut off.
    pub fn next(&mut self) -> Result<Pair<'a>, ImportError> {
        if let Some(pair) = self.back.take() {
            return Ok(pair);
        }
        loop {
            let pair = match self.format {
                Format::Text(end) => self.text_pair(end)?,
                Format::Binary { wide } => self.binary_pair(wide)?,
            };
            if pair.code != 999 {
                return Ok(pair);
            }
        }
    }

    /// Gives `pair` back, so it is the next one again.
    pub fn put_back(&mut self, pair: Pair<'a>) {
        self.back = Some(pair);
    }

    fn line(&mut self, end: u8) -> Result<&'a [u8], ImportError> {
        let rest = &self.bytes[self.at..];
        if rest.is_empty() {
            return Err(damaged(CUT_OFF));
        }
        let len = rest.iter().position(|b| *b == end).unwrap_or(rest.len());
        self.at += (len + 1).min(rest.len());
        self.line += 1;
        Ok(&rest[..len])
    }

    fn text_pair(&mut self, end: u8) -> Result<Pair<'a>, ImportError> {
        let code = std::str::from_utf8(self.line(end)?)
            .ok()
            .and_then(|t| t.trim().parse().ok());
        let Some(code) = code else {
            return Err(broken(format!(
                "line {} does not say what comes next",
                self.line
            )));
        };
        let value = Value::Text(self.line(end)?);
        Ok(Pair {
            code,
            value,
            at: Place::Line(self.line),
        })
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], ImportError> {
        let taken = self.bytes.get(self.at..).and_then(|b| b.first_chunk::<N>());
        self.at += N;
        taken.copied().ok_or_else(|| damaged(CUT_OFF))
    }

    fn binary_pair(&mut self, wide: bool) -> Result<Pair<'a>, ImportError> {
        let start = self.at;
        let code = if wide {
            i32::from(u16::from_le_bytes(self.take()?))
        } else {
            match self.take()? {
                [255] => i32::from(u16::from_le_bytes(self.take()?)),
                [code] => i32::from(code),
            }
        };
        let at = Place::Byte(self.at);
        // The kind of value every group code has.
        let value = match code {
            0..=9
            | 100..=102
            | 105
            | 300..=309
            | 320..=369
            | 390..=399
            | 410..=419
            | 430..=439
            | 470..=481
            | 999..=1003
            | 1005..=1009 => {
                let rest = self.bytes.get(self.at..).unwrap_or_default();
                let len = rest.iter().position(|b| *b == 0);
                let len = len.ok_or_else(|| damaged(CUT_OFF))?;
                self.at += len + 1;
                Value::Text(&rest[..len])
            }
            10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => {
                Value::Number(f64::from_le_bytes(self.take()?))
            }
            60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => {
                Value::Number(i16::from_le_bytes(self.take()?).into())
            }
            90..=99 | 420..=429 | 440..=459 | 1071 => {
                Value::Number(i32::from_le_bytes(self.take()?).into())
            }
            160..=169 => {
                self.take::<8>()?;
                Value::Bytes
            }
            290..=299 => {
                self.take::<1>()?;
                Value::Bytes
            }
            310..=319 | 1004 => {
                let [len] = self.take()?;
                self.at += usize::from(len);
                Value::Bytes
            }
            _ => {
                return Err(broken(format!("byte {start} does not say what comes next")));
            }
        };
        Ok(Pair { code, value, at })
    }
}
