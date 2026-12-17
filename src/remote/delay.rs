//! `termaster delay-pipe --ms N [--kbps K] [--pty] -- <command>`: runs a command and delays every
//! byte between it and this process's stdin and stdout by N ms in each direction, at most K
//! KiB/s each way. With `--pty` the command gets a pseudo-terminal, and this process's stdin is
//! put in raw mode, so a full-screen app that needs a tty runs through the delay. A test aid for
//! machines without netem. The reported SSH numbers use real SSH and netem.

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::tty::{self, Options, Shell};
use color_eyre::eyre::{WrapErr, eyre};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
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
    let delay = Duration::from_millis(ms);
    if args[..split].iter().any(|a| a == "--pty") {
        return relay_on_pty(command, delay, kbps);
    }
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .wrap_err("start the delayed command")?;
    let to_child = child.stdin.take().ok_or_else(|| eyre!("no stdin"))?;
    let from_child = child.stdout.take().ok_or_else(|| eyre!("no stdout"))?;
    std::thread::spawn(move || relay(std::io::stdin(), to_child, delay, kbps));
    relay(from_child, std::io::stdout(), delay, kbps);
    let _ = child.wait();
    return Ok(());
}

/// Runs `command` on a new pty. Keys and output cross this process's own terminal, so its
/// stdin must be raw or the terminal line-edits the keys before they reach the command.
fn relay_on_pty(
    command: &[String],
    delay: Duration,
    kbps: Option<u64>,
) -> color_eyre::Result<()> {
    let size = stdin_window_size()?;
    set_stdin_raw()?;
    let options = Options {
        shell: Some(Shell::new(command[0].clone(), command[1..].to_vec())),
        working_directory: None,
        drain_on_exit: false,
        env: HashMap::from([(
            "TERM".to_string(),
            std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".to_string()),
        )]),
    };
    let pty = tty::new(&options, size, 0).wrap_err("start the delayed command in a pty")?;
    // The relay threads block on reads. A non-blocking read would look like the end of the
    // stream, so the relay would stop while the command still runs.
    set_blocking(pty.file())?;
    let to_child = pty.file().try_clone()?;
    let from_child = pty.file().try_clone()?;
    std::thread::spawn(move || relay(std::io::stdin(), to_child, delay, kbps));
    relay(from_child, std::io::stdout(), delay, kbps);
    drop(pty);
    return Ok(());
}

/// The size of this process's terminal, so the command's pty draws at the same size.
fn stdin_window_size() -> color_eyre::Result<WindowSize> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ writes one winsize struct, and `size` is a valid one.
    let status = unsafe { libc::ioctl(libc::STDIN_FILENO, libc::TIOCGWINSZ, &mut size) };
    if status != 0 {
        return Err(eyre!("--pty needs stdin to be a terminal"));
    }
    return Ok(WindowSize {
        num_lines: size.ws_row,
        num_cols: size.ws_col,
        cell_width: size.ws_xpixel,
        cell_height: size.ws_ypixel,
    });
}

fn set_blocking(file: &File) -> color_eyre::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: fcntl only reads and sets the status flags of a descriptor this file owns.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) < 0 {
            return Err(eyre!("could not make the pty blocking"));
        }
    }
    return Ok(());
}

fn set_stdin_raw() -> color_eyre::Result<()> {
    // SAFETY: termios is plain data, and tcgetattr fills it before cfmakeraw reads it.
    unsafe {
        let mut termios: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(libc::STDIN_FILENO, &mut termios) != 0 {
            return Err(eyre!("--pty needs stdin to be a terminal"));
        }
        libc::cfmakeraw(&mut termios);
        if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &termios) != 0 {
            return Err(eyre!("could not set stdin to raw mode"));
        }
    }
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
