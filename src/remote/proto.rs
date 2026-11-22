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
        /// Message bytes read from the host so far, for the host's flow control.
        #[serde(default)]
        received_bytes: Option<u64>,
        /// The client's clock when it sent this, for diagnostics on one machine only.
        #[serde(default)]
        sent_ns: Option<u64>,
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

/// Deflate level: fast, since the host encodes every speculative frame.
const DEFLATE_LEVEL: u8 = 1;

/// Encodes `cells` as the deflated XOR against `base` (or zeros). Unchanged cells become
/// zero bytes, which deflate packs into almost nothing.
pub fn encode_diff(
    base: Option<&[u8]>,
    cells: &[u8],
    out: &mut Vec<u8>,
) {
    let mixed: Vec<u8> = match base {
        Some(base) if base.len() == cells.len() => {
            cells.iter().zip(base).map(|(a, b)| a ^ b).collect()
        }
        _ => cells.to_vec(),
    };
    *out = miniz_oxide::deflate::compress_to_vec(&mixed, DEFLATE_LEVEL);
}

/// Reverses `encode_diff`. Fails on a wrong size or a stream that inflates past `len`.
pub fn decode_diff(
    base: Option<&[u8]>,
    len: usize,
    diff: &[u8],
) -> Option<Vec<u8>> {
    let mut cells = miniz_oxide::inflate::decompress_to_vec_with_limit(diff, len).ok()?;
    if cells.len() != len {
        return None;
    }
    if let Some(base) = base {
        if base.len() != len {
            return None;
        }
        cells.iter_mut().zip(base).for_each(|(a, b)| *a ^= b);
    }
    return Some(cells);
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
        assert!(decode_diff(Some(&base), next.len() + 1, &diff).is_none());
        assert_eq!(decode_diff(Some(&base), next.len(), &diff).unwrap(), next);
        encode_diff(None, &next, &mut diff);
        assert_eq!(decode_diff(None, next.len(), &diff).unwrap(), next);
    }

    #[test]
    fn bad_diffs_are_rejected_not_applied() {
        assert!(decode_diff(None, 4, &[0, 9, 1, 2]).is_none());
        assert!(decode_diff(Some(&[0; 3]), 4, &[]).is_none());
        assert!(decode_diff(None, 4, &[0xff; 12]).is_none());
        // A stream that inflates past the frame size is rejected, not truncated.
        let mut big = Vec::new();
        encode_diff(None, &[7u8; 64], &mut big);
        assert!(decode_diff(None, 8, &big).is_none());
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
