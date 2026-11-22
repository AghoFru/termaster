//! Wire format between the remote host and the local client.
//!
//! Each message is `[u32 total][u32 header][header JSON][blob]`, little endian. The blob
//! carries frame cells. Both sides reject messages over `MAX_MESSAGE_BYTES`.

use crate::sim::state::{Action, WorldState};
use color_eyre::eyre::eyre;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

pub const MAX_MESSAGE_BYTES: usize = 8 << 20;
/// The host writes this before its first message. Over a tty, login messages and echo can
/// come first, so the client skips bytes until it sees this marker.
pub const SYNC_MARKER: &[u8] = b"\x00TERMASTER-HOST-READY\x00";
const MAX_SYNC_SCAN: usize = 1 << 16;

/// Reads and drops bytes up to and including `SYNC_MARKER`. Fails after 64 KiB.
pub fn skip_to_marker(input: &mut impl Read) -> color_eyre::Result<()> {
    let mut window: Vec<u8> = Vec::with_capacity(SYNC_MARKER.len());
    let mut byte = [0u8; 1];
    for _ in 0..MAX_SYNC_SCAN {
        input.read_exact(&mut byte)?;
        if window.len() == SYNC_MARKER.len() {
            window.remove(0);
        }
        window.push(byte[0]);
        if window == SYNC_MARKER {
            return Ok(());
        }
    }
    return Err(eyre!("no host marker in the first {MAX_SYNC_SCAN} bytes"));
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    Hello {
        scene: String,
        width: u16,
        height: u16,
        rtt_us: u64,
        start_ns: u64,
        model: String,
    },
    Ping {
        t_ns: u64,
    },
    /// A key in tick window `window`, in the order the keys arrived.
    Input {
        window: u64,
        action: Action,
    },
    /// Window `window` is over: every input in it has been sent. `shown` is the frame id
    /// on screen, which the host may use as a diff base.
    Close {
        window: u64,
        shown: Option<u32>,
    },
    Bye,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HostMsg {
    Pong {
        t_ns: u64,
    },
    /// A rendered frame for `state`. The blob is a diff against frame `base`, or against
    /// a blank frame when `base` is `None`.
    Frame {
        id: u32,
        state: WorldState,
        base: Option<u32>,
    },
    /// The confirmed state at the start of window `window`, and a hash of a fresh render of
    /// it, so the client can check what it showed.
    Truth {
        window: u64,
        state: WorldState,
        frame_hash: u64,
    },
}

pub fn write_msg<T: Serialize>(
    out: &mut impl Write,
    msg: &T,
    blob: &[u8],
) -> color_eyre::Result<usize> {
    let header = serde_json::to_vec(msg)?;
    let total = 4 + header.len() + blob.len();
    if total > MAX_MESSAGE_BYTES {
        return Err(eyre!("message of {total} bytes is over the limit"));
    }
    out.write_all(&(total as u32).to_le_bytes())?;
    out.write_all(&(header.len() as u32).to_le_bytes())?;
    out.write_all(&header)?;
    out.write_all(blob)?;
    out.flush()?;
    return Ok(total + 4);
}

/// Reads one message. Returns `None` at a clean end of stream.
pub fn read_msg<T: for<'de> Deserialize<'de>>(
    input: &mut impl Read,
    buf: &mut Vec<u8>,
) -> color_eyre::Result<Option<(T, Vec<u8>, usize)>> {
    let mut len = [0u8; 4];
    match input.read_exact(&mut len) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(err.into()),
    }
    let total = u32::from_le_bytes(len) as usize;
    if !(4..=MAX_MESSAGE_BYTES).contains(&total) {
        return Err(eyre!("bad message length {total}"));
    }
    buf.resize(total, 0);
    input.read_exact(buf)?;
    let header_len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if 4 + header_len > total {
        return Err(eyre!("bad header length {header_len}"));
    }
    let msg = serde_json::from_slice(&buf[4..4 + header_len])?;
    return Ok(Some((msg, buf[4 + header_len..].to_vec(), total + 4)));
}

/// Encodes `cells` as runs of changed bytes against `base` (or zeros): pairs of
/// `[skip varint][count varint][count bytes]`.
pub fn encode_diff(
    base: Option<&[u8]>,
    cells: &[u8],
    out: &mut Vec<u8>,
) {
    out.clear();
    let old = |i: usize| base.map_or(0, |b| b.get(i).copied().unwrap_or(0));
    let mut i = 0;
    let mut last_end = 0;
    while i < cells.len() {
        if cells[i] == old(i) {
            i += 1;
            continue;
        }
        let start = i;
        // A run ends after four equal bytes, so short gaps stay inside one run.
        let mut same = 0;
        while i < cells.len() && same < 4 {
            same = if cells[i] == old(i) { same + 1 } else { 0 };
            i += 1;
        }
        let end = i - same;
        push_varint(out, (start - last_end) as u64);
        push_varint(out, (end - start) as u64);
        out.extend_from_slice(&cells[start..end]);
        last_end = end;
    }
}

/// Applies a diff from `encode_diff` to a copy of `base` (or zeros) of `len` bytes.
pub fn decode_diff(
    base: Option<&[u8]>,
    len: usize,
    diff: &[u8],
) -> Option<Vec<u8>> {
    let mut cells = match base {
        Some(base) if base.len() == len => base.to_vec(),
        Some(_) => return None,
        None => vec![0u8; len],
    };
    let mut pos = 0usize;
    let mut at = 0usize;
    while pos < diff.len() {
        let skip = read_varint(diff, &mut pos)? as usize;
        let count = read_varint(diff, &mut pos)? as usize;
        at = at.checked_add(skip)?;
        let run = diff.get(pos..pos.checked_add(count)?)?;
        cells.get_mut(at..at + count)?.copy_from_slice(run);
        pos += count;
        at += count;
    }
    return Some(cells);
}

fn push_varint(
    out: &mut Vec<u8>,
    mut value: u64,
) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn read_varint(
    data: &[u8],
    pos: &mut usize,
) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *data.get(*pos)?;
        *pos += 1;
        value |= ((byte & 0x7f) as u64) << shift;
        if byte < 0x80 {
            return Some(value);
        }
    }
    return None;
}

/// FNV-1a over frame cells, for the wrong-frame check.
pub fn frame_hash(cells: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in cells {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    return hash;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_round_trips_against_a_base_and_against_zeros() {
        let base: Vec<u8> = (0..400).map(|i| (i % 7) as u8).collect();
        let mut next = base.clone();
        next[3] = 200;
        next[4] = 201;
        next[150..170].fill(9);
        next[399] = 1;
        let mut diff = Vec::new();
        encode_diff(Some(&base), &next, &mut diff);
        assert!(diff.len() < 60, "diff is {} bytes", diff.len());
        assert_eq!(decode_diff(Some(&base), next.len(), &diff).unwrap(), next);
        encode_diff(None, &next, &mut diff);
        assert_eq!(decode_diff(None, next.len(), &diff).unwrap(), next);
    }

    #[test]
    fn bad_diffs_are_rejected_not_applied() {
        assert!(decode_diff(None, 4, &[0, 9, 1, 2]).is_none());
        assert!(decode_diff(Some(&[0; 3]), 4, &[]).is_none());
        assert!(decode_diff(None, 4, &[0xff; 12]).is_none());
    }

    #[test]
    fn marker_skips_login_noise() {
        let mut stream = b"Could not chdir to home directory\r\n".to_vec();
        stream.extend_from_slice(SYNC_MARKER);
        stream.extend_from_slice(b"rest");
        let mut reader = stream.as_slice();
        skip_to_marker(&mut reader).unwrap();
        assert_eq!(reader, b"rest");
        assert!(skip_to_marker(&mut b"no marker here".as_slice()).is_err());
    }

    #[test]
    fn messages_round_trip_and_oversize_fails() {
        let mut wire = Vec::new();
        let msg = ClientMsg::Input {
            window: 7,
            action: Action::TurnLeft,
        };
        write_msg(&mut wire, &msg, b"blob").unwrap();
        let mut buf = Vec::new();
        let (back, blob, _): (ClientMsg, Vec<u8>, usize) =
            read_msg(&mut wire.as_slice(), &mut buf).unwrap().unwrap();
        assert_eq!(back, msg);
        assert_eq!(blob, b"blob");
        let huge = vec![0u8; MAX_MESSAGE_BYTES];
        assert!(write_msg(&mut Vec::new(), &msg, &huge).is_err());
        let mut bad = (u32::MAX).to_le_bytes().to_vec();
        bad.extend_from_slice(&[0; 8]);
        assert!(read_msg::<ClientMsg>(&mut bad.as_slice(), &mut buf).is_err());
    }
}
