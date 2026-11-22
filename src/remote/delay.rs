//! `termaster delay-pipe --ms N [--kbps K] -- <command>`: runs a command and delays every
//! byte between it and this process's stdin and stdout by N ms in each direction, at most K
//! KiB/s each way. A test aid for machines without netem. The reported SSH numbers use real
//! SSH and netem.

use color_eyre::eyre::{WrapErr, eyre};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

const CHUNK: usize = 1 << 16;
/// Chunks in flight per direction. A full queue slows the sender, as a full link would.
const QUEUE: usize = 4096;

pub fn delay_pipe_main(args: &[String]) -> color_eyre::Result<()> {
    let split = args
        .iter()
        .position(|a| a == "--")
        .ok_or_else(|| eyre!("usage: termaster delay-pipe --ms N -- <command>"))?;
    let ms: u64 = args[..split]
        .iter()
        .position(|a| a == "--ms")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .filter(|ms| *ms <= 5_000)
        .ok_or_else(|| eyre!("--ms must be 0 to 5000"))?;
    let kbps: Option<u64> = args[..split]
        .iter()
        .position(|a| a == "--kbps")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .filter(|k| *k > 0);
    let command = &args[split + 1..];
    if command.is_empty() {
        return Err(eyre!("missing command after --"));
    }
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .wrap_err("start the delayed command")?;
    let to_child = child.stdin.take().ok_or_else(|| eyre!("no stdin"))?;
    let from_child = child.stdout.take().ok_or_else(|| eyre!("no stdout"))?;
    let delay = Duration::from_millis(ms);
    std::thread::spawn(move || relay(std::io::stdin(), to_child, delay, kbps));
    relay(from_child, std::io::stdout(), delay, kbps);
    let _ = child.wait();
    return Ok(());
}

fn relay(
    mut input: impl Read + Send + 'static,
    mut output: impl Write,
    delay: Duration,
    kbps: Option<u64>,
) {
    let (tx, rx) = sync_channel::<(Instant, Vec<u8>)>(QUEUE);
    std::thread::spawn(move || {
        let mut buf = vec![0u8; CHUNK];
        // With a rate limit, a chunk leaves the "wire" only after the chunks before it.
        let mut wire_free = Instant::now();
        while let Ok(n) = input.read(&mut buf) {
            let serialize = kbps.map_or(Duration::ZERO, |k| {
                Duration::from_secs_f64(n as f64 / (k as f64 * 1024.0))
            });
            wire_free = wire_free.max(Instant::now()) + serialize;
            if n == 0 || tx.send((wire_free + delay, buf[..n].to_vec())).is_err() {
                return;
            }
        }
    });
    for (due, bytes) in rx {
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        }
        if output
            .write_all(&bytes)
            .and_then(|()| output.flush())
            .is_err()
        {
            return;
        }
    }
}
