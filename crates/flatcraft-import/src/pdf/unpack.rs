//! What a content stream of a PDF unpacks to, with a limit.
//!
//! hayro unpacks a stream whole and has no limit, so a small file could
//! fill the memory. This unpacks it a first time and stops at the limit;
//! only a stream that stays below is given to hayro.

use flate2::{Decompress, FlushDecompress, Status};
use hayro_svg::hayro_syntax::object::dict::keys::{
    ASCII_HEX_DECODE, ASCII_HEX_DECODE_ABBREVIATION, ASCII85_DECODE, ASCII85_DECODE_ABBREVIATION,
    CCITTFAX_DECODE, CCITTFAX_DECODE_ABBREVIATION, CRYPT, DCT_DECODE, DCT_DECODE_ABBREVIATION,
    DECODE_PARMS, DP, EARLY_CHANGE, F, FILTER, FLATE_DECODE, FLATE_DECODE_ABBREVIATION,
    JBIG2_DECODE, JPX_DECODE, LZW_DECODE, LZW_DECODE_ABBREVIATION, RUN_LENGTH_DECODE,
    RUN_LENGTH_DECODE_ABBREVIATION,
};
use hayro_svg::hayro_syntax::object::{Array, Dict, Name, Object, Stream};

/// A stream that unpacks to more than the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TooLarge;

/// How many bytes the content stream `s` unpacks to, after every one of
/// its filters. No filter gives more than `limit` bytes before it is
/// stopped. A stream with a picture filter counts 0: hayro does not take
/// it as content, and a picture counts by its width and height then.
pub(super) fn unpacked_len(s: &Stream<'_>, limit: usize) -> Result<usize, TooLarge> {
    let mut data = s.raw_data();
    for (filter, params) in filters(s.dict()) {
        data = match &*filter {
            FLATE_DECODE | FLATE_DECODE_ABBREVIATION => inflate(&data, limit)?,
            LZW_DECODE | LZW_DECODE_ABBREVIATION => {
                let early = params.and_then(|p| p.get::<u8>(EARLY_CHANGE));
                lzw(&data, limit, early.is_none_or(|e| e != 0))?
            }
            RUN_LENGTH_DECODE | RUN_LENGTH_DECODE_ABBREVIATION => run_length(&data, limit)?,
            ASCII_HEX_DECODE | ASCII_HEX_DECODE_ABBREVIATION => ascii_hex(&data),
            ASCII85_DECODE | ASCII85_DECODE_ABBREVIATION => ascii_85(&data, limit)?,
            DCT_DECODE
            | DCT_DECODE_ABBREVIATION
            | CCITTFAX_DECODE
            | CCITTFAX_DECODE_ABBREVIATION
            | JBIG2_DECODE
            | JPX_DECODE => return Ok(0),
            _ => continue,
        }
        .into();
    }
    if data.len() > limit {
        return Err(TooLarge);
    }
    Ok(data.len())
}

/// The filters of a stream, first to last, each with its parameters: one
/// name, or an array of them, also under the short keys.
fn filters<'a>(dict: &Dict<'a>) -> Vec<(Name<'a>, Option<Dict<'a>>)> {
    // A single name hayro does not know leads on to the arrays, as there.
    let name = dict.get::<Name<'_>>(F).or_else(|| dict.get(FILTER));
    if let Some(name) = name.filter(|n| known(n)) {
        let params = dict.get::<Dict<'_>>(DP).or_else(|| dict.get(DECODE_PARMS));
        return vec![(name, params)];
    }
    let array = |short, long| dict.get::<Array<'_>>(short).or_else(|| dict.get(long));
    let mut params = array(DP, DECODE_PARMS).map(|a| a.iter::<Object<'_>>());
    let names = array(F, FILTER).map(|a| a.iter::<Name<'_>>());
    names
        .into_iter()
        .flatten()
        .map(|name| {
            let params = params.as_mut().and_then(Iterator::next);
            (name, params.and_then(Object::into_dict))
        })
        .collect()
}

/// Whether hayro has a filter of this name.
fn known(name: &[u8]) -> bool {
    matches!(
        name,
        ASCII_HEX_DECODE
            | ASCII_HEX_DECODE_ABBREVIATION
            | ASCII85_DECODE
            | ASCII85_DECODE_ABBREVIATION
            | LZW_DECODE
            | LZW_DECODE_ABBREVIATION
            | FLATE_DECODE
            | FLATE_DECODE_ABBREVIATION
            | RUN_LENGTH_DECODE
            | RUN_LENGTH_DECODE_ABBREVIATION
            | CCITTFAX_DECODE
            | CCITTFAX_DECODE_ABBREVIATION
            | JBIG2_DECODE
            | DCT_DECODE
            | DCT_DECODE_ABBREVIATION
            | JPX_DECODE
            | CRYPT
    )
}

/// Deflate looks back this far.
const WINDOW: usize = 32 * 1024;

/// Flate data unpacked, up to where it is broken. Like hayro it takes data
/// with and without the zlib header, and a look back to before the start
/// reads zeros: a stored block of zeros in front does that.
fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, TooLarge> {
    let body = match data {
        [cmf, flg, body @ ..]
            if cmf & 0x0f == 8
                && (u16::from(*cmf) << 8 | u16::from(*flg)).is_multiple_of(31)
                && flg & 0x20 == 0 =>
        {
            body
        }
        _ => data,
    };
    let mut zeros = vec![0u8; WINDOW + 5];
    let size = (WINDOW as u16).to_le_bytes();
    zeros[1..5].copy_from_slice(&[size[0], size[1], !size[0], !size[1]]);

    let max = WINDOW.saturating_add(limit);
    let mut z = Decompress::new(false);
    let mut out: Vec<u8> = Vec::new();
    'parts: for part in [&zeros[..], body] {
        let start = z.total_in();
        loop {
            if out.len() == out.capacity() {
                // One byte more than allowed, to see that there is more.
                let room = (max - out.len()).saturating_add(1);
                out.reserve_exact(out.len().max(2 * WINDOW).min(room));
            }
            let (used, had) = ((z.total_in() - start) as usize, out.len());
            let status = z.decompress_vec(&part[used..], &mut out, FlushDecompress::None);
            if out.len() > max {
                return Err(TooLarge);
            }
            let moved = (z.total_in() - start) as usize != used || out.len() != had;
            match status {
                Ok(Status::StreamEnd) | Err(_) => break 'parts,
                _ if !moved => break,
                _ => {}
            }
        }
    }
    out.drain(..WINDOW.min(out.len()));
    Ok(out)
}

/// LZW data unpacked, up to where it is broken.
fn lzw(data: &[u8], limit: usize, early_change: bool) -> Result<Vec<u8>, TooLarge> {
    const CLEAR: usize = 256;
    const END: usize = 257;
    const FIRST: usize = 258;
    const MOST: usize = 4096;
    let mut out: Vec<u8> = Vec::new();
    // Every string of the table was written before: its start and length
    // in `out`.
    let mut table: Vec<(usize, usize)> = Vec::new();
    let mut last: Option<(usize, usize)> = None;
    let mut at = 0;
    loop {
        let width = match FIRST + table.len() + usize::from(early_change) {
            2048.. => 12,
            1024.. => 11,
            512.. => 10,
            _ => 9,
        };
        if at + width > data.len() * 8 {
            return Ok(out);
        }
        let code = (at..at + width).fold(0, |code, bit| {
            code << 1 | usize::from(data[bit / 8] >> (7 - bit % 8) & 1)
        });
        at += width;
        let start = out.len();
        match code {
            CLEAR => {
                table.clear();
                last = None;
                continue;
            }
            END => return Ok(out),
            0..CLEAR => out.push(code as u8),
            _ => {
                let known = table.get(code - FIRST).copied();
                // The next string of the table is the last one and its own
                // first byte.
                let next = last
                    .filter(|_| code == FIRST + table.len())
                    .map(|(s, len)| (s, len + 1));
                let Some((s, len)) = known.or(next) else {
                    return Ok(out);
                };
                for i in s..s + len {
                    out.push(out[i]);
                }
            }
        }
        if out.len() > limit {
            return Err(TooLarge);
        }
        if let Some((s, len)) = last
            && FIRST + table.len() < MOST
        {
            table.push((s, len + 1));
        }
        last = Some((start, out.len() - start));
    }
}

/// Run length data unpacked, up to where it is broken.
fn run_length(data: &[u8], limit: usize) -> Result<Vec<u8>, TooLarge> {
    let mut out = Vec::new();
    let mut rest = data;
    while let [n, tail @ ..] = rest {
        let n = usize::from(*n);
        rest = match (n, tail) {
            (0..=127, _) if tail.len() > n => {
                out.extend_from_slice(&tail[..=n]);
                &tail[n + 1..]
            }
            (129.., [byte, tail @ ..]) => {
                out.resize(out.len() + 257 - n, *byte);
                tail
            }
            _ => break,
        };
        if out.len() > limit {
            return Err(TooLarge);
        }
    }
    Ok(out)
}

/// Hex digits unpacked; never more than half of `data`.
fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let digits: Vec<u8> = data
        .iter()
        .take_while(|b| **b != b'>')
        .filter_map(|b| char::from(*b).to_digit(16).map(|d| d as u8))
        .collect();
    digits
        .chunks(2)
        .map(|d| d[0] << 4 | d.get(1).copied().unwrap_or(0))
        .collect()
}

/// Base 85 unpacked; `z` stands for four zeros.
fn ascii_85(data: &[u8], limit: usize) -> Result<Vec<u8>, TooLarge> {
    let mut out = Vec::new();
    let mut group = Vec::with_capacity(5);
    let flush = |group: &mut Vec<u8>, out: &mut Vec<u8>| {
        let keep = group.len().saturating_sub(1);
        group.resize(5, 84);
        let v = group
            .iter()
            .fold(0u32, |v, d| v.wrapping_mul(85).wrapping_add(u32::from(*d)));
        out.extend_from_slice(&v.to_be_bytes()[..keep]);
        group.clear();
    };
    for b in data {
        match b {
            b'z' if group.is_empty() => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => group.push(b - b'!'),
            b'~' => break,
            _ => {}
        }
        if group.len() == 5 {
            flush(&mut group, &mut out);
        }
        if out.len() > limit {
            return Err(TooLarge);
        }
    }
    if !group.is_empty() {
        flush(&mut group, &mut out);
    }
    Ok(out)
}
