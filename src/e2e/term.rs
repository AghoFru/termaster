//! Runs a program in a pseudo-terminal with Alacritty's terminal emulator core, types keys
//! at set times, and records when each frame id appears on the emulated screen.

use crate::sim::clock::mono_ns;
use crate::sim::present::FRAME_ID_DIGITS;
use alacritty_terminal::event::{VoidListener, WindowSize};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty::{self, Options, Shell};
use alacritty_terminal::vte::ansi::Processor;
use color_eyre::eyre::{WrapErr, eyre};
use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Upper bound on recorded frames, so a long run cannot grow memory without limit.
const MAX_FRAMES: usize = 1 << 18;
const READ_CHUNK: usize = 1 << 16;
/// How long to wait for the program to exit after the run ends.
const EXIT_GRACE: Duration = Duration::from_secs(10);

pub struct TermRun {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: HashMap<String, String>,
    pub columns: u16,
    pub lines: u16,
    /// Key times are offsets from this `mono_ns` reading.
    pub start_ns: u64,
    pub keys: Vec<(Duration, Vec<u8>)>,
    /// The program should exit by itself before this `mono_ns` reading plus a grace period.
    pub end_ns: u64,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct TermObservation {
    /// `mono_ns` just before each key's bytes were written to the terminal.
    pub key_ns: Vec<u64>,
    /// (`mono_ns`, frame id) each time a higher frame id appeared on the emulated screen.
    pub frames: Vec<(u64, u64)>,
    pub bytes_read: u64,
    pub exited: bool,
}

pub fn run_in_terminal(run: &TermRun) -> color_eyre::Result<TermObservation> {
    let options = Options {
        shell: Some(Shell::new(run.program.clone(), run.args.clone())),
        working_directory: Some(run.cwd.clone()),
        drain_on_exit: false,
        env: run.env.clone(),
    };
    let size = WindowSize {
        num_lines: run.lines,
        num_cols: run.columns,
        cell_width: 8,
        cell_height: 16,
    };
    let pty = tty::new(&options, size, 0).wrap_err("start program in a pty")?;
    let reader = pty.file().try_clone()?;
    let mut writer = pty.file().try_clone()?;
    let pid = pty.child().id() as libc::pid_t;
    let stop = AtomicBool::new(false);

    let mut observation = std::thread::scope(|scope| -> color_eyre::Result<TermObservation> {
        let screen = scope.spawn(|| watch_screen(reader, run.columns, run.lines, &stop));
        let key_ns = type_keys(&mut writer, run)?;
        let exited = wait_for_exit(pid, run.end_ns);
        stop.store(true, Ordering::Relaxed);
        let mut observation = screen
            .join()
            .map_err(|_| eyre!("screen reader panicked"))??;
        observation.key_ns = key_ns;
        observation.exited = exited;
        return Ok(observation);
    })?;
    drop(pty);
    observation.frames.sort_unstable();
    return Ok(observation);
}

fn type_keys(
    writer: &mut File,
    run: &TermRun,
) -> color_eyre::Result<Vec<u64>> {
    let mut key_ns = Vec::with_capacity(run.keys.len());
    for (offset, bytes) in &run.keys {
        let due = run.start_ns + offset.as_nanos() as u64;
        let now = mono_ns();
        if due > now {
            std::thread::sleep(Duration::from_nanos(due - now));
        }
        key_ns.push(mono_ns());
        write_all_nonblocking(writer, bytes)?;
    }
    return Ok(key_ns);
}

fn write_all_nonblocking(
    writer: &mut File,
    mut bytes: &[u8],
) -> color_eyre::Result<()> {
    // A full pty buffer is the program not reading. Bound the retries so a hang fails.
    for _ in 0..10_000 {
        if bytes.is_empty() {
            return Ok(());
        }
        match writer.write(bytes) {
            Ok(n) => bytes = &bytes[n..],
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_micros(100));
            }
            Err(err) => return Err(err.into()),
        }
    }
    return Err(eyre!("program did not read its keys"));
}

fn wait_for_exit(
    pid: libc::pid_t,
    end_ns: u64,
) -> bool {
    let deadline = end_ns + EXIT_GRACE.as_nanos() as u64;
    while mono_ns() < deadline {
        let mut status = 0;
        // SAFETY: waitpid only writes the status of our own child into `status`.
        let done = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if done == pid || done < 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    return false;
}

fn watch_screen(
    mut reader: File,
    columns: u16,
    lines: u16,
    stop: &AtomicBool,
) -> color_eyre::Result<TermObservation> {
    let size = TermSize::new(columns as usize, lines as usize);
    let mut term = Term::new(Config::default(), &size, VoidListener);
    let mut parser: Processor = Processor::new();
    let mut buf = vec![0u8; READ_CHUNK];
    let mut observation = TermObservation::default();
    let mut last_id = 0u64;
    let fd = reader.as_raw_fd();
    loop {
        let mut poll = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll reads one valid pollfd for a descriptor we own.
        let ready = unsafe { libc::poll(&mut poll, 1, 20) };
        if ready == 0 {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            continue;
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == ErrorKind::WouldBlock => continue,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            // EIO: the program closed the terminal.
            Err(_) => break,
        };
        parser.advance(&mut term, &buf[..n]);
        observation.bytes_read += n as u64;
        if let Some(id) = frame_id(&term, columns, lines)
            && id > last_id
            && observation.frames.len() < MAX_FRAMES
        {
            observation.frames.push((mono_ns(), id));
            last_id = id;
        }
    }
    return Ok(observation);
}

/// Reads the frame id from the last cells of the last row, if it is all digits.
fn frame_id(
    term: &Term<VoidListener>,
    columns: u16,
    lines: u16,
) -> Option<u64> {
    if (columns as usize) < FRAME_ID_DIGITS || lines == 0 {
        return None;
    }
    let row = &term.grid()[Line(lines as i32 - 1)];
    let mut id = 0u64;
    for col in columns as usize - FRAME_ID_DIGITS..columns as usize {
        let digit = row[Column(col)].c.to_digit(10)?;
        id = id * 10 + digit as u64;
    }
    return Some(id);
}
