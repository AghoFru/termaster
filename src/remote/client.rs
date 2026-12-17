//! `termaster client -- <transport command>`: the local half. It runs next to the terminal,
//! keeps the game clock and state, and draws a stored host frame the moment its state
//! becomes real. With no such frame it waits for the host, as plain SSH does.

use crate::geometry::FrameBuffer;
use crate::remote::proto::{
    ClientMsg, HostMsg, decode_diff, frame_hash, read_msg, skip_to_marker, write_msg,
};
use crate::remote::store::FrameStore;
use crate::sim::clock::{ClockMap, mono_ns};
use crate::sim::keys::key_action;
use crate::sim::metrics::{Cause, FrameSource, InputRecord, PresentRecord, RunLog};
use crate::sim::present::{draw_frame_id, draw_into};
use crate::sim::state::{Action, WorldState};
use crate::sim::workload::workload;
use color_eyre::eyre::{WrapErr, eyre};
use crossterm::event::{Event, KeyCode, KeyEventKind};
use ratatui::DefaultTerminal;
use std::collections::{HashMap, VecDeque};
use std::io::{BufReader, BufWriter, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(32);
/// Frames the client keeps. Past ticks are pruned every tick, so this bounds a burst.
const STORE_FRAMES: usize = 8192;
/// Ticks of past frames kept, for a late base or a paused state.
const KEEP_PAST_TICKS: u64 = 8;
const HISTORY_WINDOWS: usize = 1024;
const DISPLAYED_STATES: usize = 1024;
const EVENT_QUEUE: usize = 1024;
const PINGS: usize = 5;
/// Recently shown frames stay in the store: the host names one as a diff base up to a round
/// trip later, and the client may have shown many frames since.
const PINNED_SHOWN: usize = 16;

enum ClientEvent {
    Key(Action, Instant),
    Host(HostMsg, Vec<u8>),
    HostGone,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ClientStats {
    pub rtt_ms: f64,
    pub frames_received: u64,
    pub bytes_received: u64,
    pub bytes_sent: u64,
    pub undecodable: u64,
    pub truths: u64,
    /// Truth messages for a state the client showed. Each compares the shown cells.
    pub verified: u64,
    /// Shown frames whose cells differ from the host's fresh render of that state.
    pub wrong_frames: u64,
    /// Windows where the client's state differs from the host's confirmed state.
    pub desyncs: u64,
    /// Frames that arrived for a tick the client had already passed.
    #[serde(default)]
    pub frames_late: u64,
    /// Mean ticks between a frame's state and the client's state when the frame arrived.
    #[serde(default)]
    pub mean_ticks_ahead: f64,
}

struct Options {
    frames_dir: Option<std::path::PathBuf>,
    scene: String,
    seconds: u64,
    start_ns: Option<u64>,
    log_json: Option<String>,
    stats_json: Option<String>,
    frame_id: bool,
    model: String,
    command: Vec<String>,
}

pub fn client_main(args: &[String]) -> color_eyre::Result<()> {
    let options = parse(args)?;
    let loaded = workload(&options.scene, "assets/magnolia.obj")?;
    let (mut child, mut to_host, mut from_host, rtt, probe_bytes) = connect(&options.command)?;

    crossterm::terminal::enable_raw_mode()?;
    crossterm::execute!(std::io::stdout(), crossterm::terminal::EnterAlternateScreen)?;
    let mut terminal =
        ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(std::io::stdout()))?;
    let size = terminal.size()?;
    let clock = ClockMap::now();
    let start_ns = options.start_ns.unwrap_or_else(mono_ns);
    let hello = ClientMsg::Hello {
        scene: options.scene.clone(),
        width: size.width,
        height: size.height,
        rtt_us: rtt.as_micros() as u64,
        start_ns,
        model: options.model.clone(),
    };
    let mut sent = write_msg(&mut to_host, &hello, &[])? as u64;

    let (events_tx, events) = sync_channel::<ClientEvent>(EVENT_QUEUE);
    let stop = AtomicBool::new(false);
    // The pong bytes count too: the host counts every message it writes.
    let received = AtomicU64::new(probe_bytes);
    let stop_ref = &stop;
    let received_ref = &received;
    let child_ref = &mut child;
    let from_host_ref = &mut from_host;
    let result = std::thread::scope(|scope| {
        let keys_tx = events_tx.clone();
        let game = loaded.is_game;
        scope.spawn(move || read_keys(&keys_tx, game, stop_ref));
        let host_tx = events_tx.clone();
        scope.spawn(move || read_host(from_host_ref, &host_tx, received_ref));
        let mut session = Session::new(
            loaded.initial,
            size.width,
            size.height,
            &mut terminal,
            options.frame_id,
        );
        session.frames_dir = options.frames_dir.clone();
        session.stats.rtt_ms = rtt.as_secs_f64() * 1e3;
        let start = clock.to_instant(start_ns);
        let end = start + Duration::from_secs(options.seconds);
        let outcome = session.run(&events, &mut to_host, start, end, &mut sent, received_ref);
        stop_ref.store(true, Ordering::Relaxed);
        // Nobody reads events from here on. Dropping the queue lets a reader blocked on a
        // full queue fail its send and end, so the scope can join it.
        drop(events);
        let _ = write_msg(&mut to_host, &ClientMsg::Bye, &[]);
        drop(to_host);
        // The host exits after Bye, which ends the reader thread.
        finish_child(child_ref);
        // Count only the run window: frames sent before tick 0 are not part of the rate.
        let (sent_at_start, received_at_start) = session.bytes_at_start.unwrap_or((sent, 0));
        session.stats.bytes_sent = sent - sent_at_start;
        session.stats.bytes_received = received_ref.load(Ordering::Relaxed) - received_at_start;
        outcome.map(|()| (session.log, session.stats))
    });
    crossterm::execute!(std::io::stdout(), crossterm::terminal::LeaveAlternateScreen)?;
    crossterm::terminal::disable_raw_mode()?;
    let (log, stats) = result?;
    if let Some(path) = &options.log_json {
        std::fs::write(path, serde_json::to_string(&log.to_json(&clock))?)?;
    }
    if let Some(path) = &options.stats_json {
        std::fs::write(path, serde_json::to_string(&stats)?)?;
    }
    return Ok(());
}

type HostWriter = BufWriter<ChildStdin>;
type HostReader = BufReader<std::process::ChildStdout>;

/// Starts the transport, waits for the host's marker, and measures the round trip.
fn connect(
    command: &[String]
) -> color_eyre::Result<(Child, HostWriter, HostReader, Duration, u64)> {
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .wrap_err("start the transport command")?;
    let mut to_host = BufWriter::new(child.stdin.take().ok_or_else(|| eyre!("no stdin"))?);
    let mut from_host = BufReader::new(child.stdout.take().ok_or_else(|| eyre!("no stdout"))?);
    // Send nothing before the marker: over a tty the host may still echo input.
    skip_to_marker(&mut from_host).wrap_err("wait for the host")?;
    let (rtt, probe_bytes) = measure_rtt(&mut to_host, &mut from_host)?;
    return Ok((child, to_host, from_host, rtt, probe_bytes));
}

fn finish_child(child: &mut Child) {
    // The host exits after Bye. Bound the wait, then stop it.
    for _ in 0..100 {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn parse(args: &[String]) -> color_eyre::Result<Options> {
    let split = args
        .iter()
        .position(|a| a == "--")
        .ok_or_else(|| eyre!("usage: termaster client [options] -- <transport command>"))?;
    let (own, command) = (&args[..split], &args[split + 1..]);
    if command.is_empty() {
        return Err(eyre!("missing transport command after --"));
    }
    let value = |flag: &str| {
        own.iter()
            .position(|a| a == flag)
            .and_then(|i| own.get(i + 1).cloned())
    };
    let number = |flag: &str| -> color_eyre::Result<Option<u64>> {
        value(flag)
            .map(|v| v.parse().map_err(|_| eyre!("bad {flag} {v:?}")))
            .transpose()
    };
    return Ok(Options {
        frames_dir: value("--frames-dir").map(std::path::PathBuf::from),
        scene: value("--scene").unwrap_or_else(|| "snake".to_string()),
        seconds: number("--seconds")?.unwrap_or(60).clamp(1, 3600),
        start_ns: number("--start-ns")?,
        log_json: value("--log-json"),
        stats_json: value("--stats-json"),
        frame_id: own.iter().any(|a| a == "--frame-id"),
        model: value("--host-model").unwrap_or_else(|| "predict".to_string()),
        command: command.to_vec(),
    });
}

fn measure_rtt(
    to_host: &mut BufWriter<ChildStdin>,
    from_host: &mut impl std::io::Read,
) -> color_eyre::Result<(Duration, u64)> {
    let mut samples = Vec::with_capacity(PINGS);
    let mut buf = Vec::new();
    let mut bytes = 0u64;
    for _ in 0..PINGS {
        let sent_ns = mono_ns();
        write_msg(to_host, &ClientMsg::Ping { t_ns: sent_ns }, &[])?;
        match read_msg::<HostMsg>(from_host, &mut buf)? {
            Some((HostMsg::Pong { t_ns }, _, read)) if t_ns == sent_ns => {
                bytes += read as u64;
                samples.push(Duration::from_nanos(mono_ns() - sent_ns));
            }
            _ => return Err(eyre!("host did not answer the ping")),
        }
    }
    samples.sort();
    return Ok((samples[PINGS / 2], bytes));
}

fn read_keys(
    events: &SyncSender<ClientEvent>,
    game: bool,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::Relaxed) {
        if !crossterm::event::poll(Duration::from_millis(50)).unwrap_or(false) {
            continue;
        }
        let Ok(Event::Key(key)) = crossterm::event::read() else {
            continue;
        };
        if key.kind == KeyEventKind::Release || key.code == KeyCode::Char('q') {
            continue;
        }
        if let Some(action) = key_action(key.code, game)
            && events
                .send(ClientEvent::Key(action, Instant::now()))
                .is_err()
        {
            return;
        }
    }
}

fn read_host(
    from_host: &mut impl std::io::Read,
    events: &SyncSender<ClientEvent>,
    received: &AtomicU64,
) {
    let mut buf = Vec::new();
    loop {
        match read_msg::<HostMsg>(from_host, &mut buf) {
            Ok(Some((msg, blob, bytes))) => {
                received.fetch_add(bytes as u64, Ordering::Relaxed);
                if events.send(ClientEvent::Host(msg, blob)).is_err() {
                    return;
                }
            }
            _ => {
                let _ = events.send(ClientEvent::HostGone);
                return;
            }
        }
    }
}

struct Session<'t> {
    terminal: &'t mut DefaultTerminal,
    width: u16,
    height: u16,
    state: WorldState,
    window: u64,
    version: u64,
    shown_version: u64,
    shown_frame: Option<u32>,
    recent_shown: VecDeque<u32>,
    /// Cause of a state change still waiting for its frame.
    waiting: Option<Cause>,
    store: FrameStore,
    history: VecDeque<(u64, WorldState)>,
    displayed: HashMap<WorldState, u64>,
    displayed_order: VecDeque<WorldState>,
    log: RunLog,
    stats: ClientStats,
    frame_id: bool,
    /// When set, every frame the client draws is saved here as a PPM named by its time.
    frames_dir: Option<std::path::PathBuf>,
    /// Bytes sent and received when tick 0 started.
    bytes_at_start: Option<(u64, u64)>,
}

impl<'t> Session<'t> {
    fn new(
        initial: WorldState,
        width: u16,
        height: u16,
        terminal: &'t mut DefaultTerminal,
        frame_id: bool,
    ) -> Self {
        return Self {
            terminal,
            width,
            height,
            state: initial,
            window: 0,
            version: 0,
            shown_version: 0,
            shown_frame: None,
            recent_shown: VecDeque::with_capacity(PINNED_SHOWN),
            waiting: Some(Cause::Tick),
            store: FrameStore::new(STORE_FRAMES, width as usize * height as usize * 2),
            history: VecDeque::from([(0, initial)]),
            displayed: HashMap::with_capacity(DISPLAYED_STATES),
            displayed_order: VecDeque::with_capacity(DISPLAYED_STATES),
            log: RunLog::with_capacity(1 << 16),
            stats: ClientStats::default(),
            frame_id,
            frames_dir: None,
            bytes_at_start: None,
        };
    }

    fn run(
        &mut self,
        events: &Receiver<ClientEvent>,
        to_host: &mut impl Write,
        start: Instant,
        end: Instant,
        sent: &mut u64,
        received: &AtomicU64,
    ) -> color_eyre::Result<()> {
        let mut next_tick = start + TICK;
        loop {
            let now = Instant::now();
            if now >= end {
                return Ok(());
            }
            if now >= start && self.bytes_at_start.is_none() {
                self.bytes_at_start = Some((*sent, received.load(Ordering::Relaxed)));
            }
            if now >= next_tick {
                self.on_tick(to_host, sent, received)?;
                next_tick += TICK;
                continue;
            }
            match events.recv_timeout(next_tick.min(end) - now) {
                Ok(ClientEvent::Key(action, at)) if now >= start => {
                    self.on_key(action, at, to_host, sent)?;
                }
                Ok(ClientEvent::Key(..)) => {}
                Ok(ClientEvent::Host(msg, blob)) => self.on_host(msg, &blob)?,
                Ok(ClientEvent::HostGone) => return Err(eyre!("the host closed the link")),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(eyre!("event channel closed"));
                }
            }
        }
    }

    fn on_key(
        &mut self,
        action: Action,
        at: Instant,
        to_host: &mut impl Write,
        sent: &mut u64,
    ) -> color_eyre::Result<()> {
        let msg = ClientMsg::Input {
            window: self.window,
            action,
        };
        *sent += write_msg(to_host, &msg, &[])? as u64;
        let next = self.state.apply(action);
        if next == self.state {
            self.log.input(InputRecord { at, version: None });
            return Ok(());
        }
        self.state = next;
        self.version += 1;
        self.log.input(InputRecord {
            at,
            version: Some(self.version),
        });
        return self.show(Cause::Input);
    }

    fn on_tick(
        &mut self,
        to_host: &mut impl Write,
        sent: &mut u64,
        received: &AtomicU64,
    ) -> color_eyre::Result<()> {
        let msg = ClientMsg::Close {
            window: self.window,
            shown: self.shown_frame,
            received_bytes: Some(received.load(Ordering::Relaxed)),
            sent_ns: Some(mono_ns()),
        };
        *sent += write_msg(to_host, &msg, &[])? as u64;
        self.window += 1;
        let next = self.state.tick();
        if self.history.len() >= HISTORY_WINDOWS {
            self.history.pop_front();
        }
        self.history.push_back((self.window, next));
        let pinned: Vec<u32> = self.recent_shown.iter().copied().collect();
        let min_tick = next.anim_tick.saturating_sub(KEEP_PAST_TICKS);
        self.store.prune_before(min_tick, &pinned);
        if next == self.state {
            return Ok(());
        }
        self.state = next;
        self.version += 1;
        return self.show(Cause::Tick);
    }

    /// Draws the stored frame for the current state, or waits for the host to send it.
    fn show(
        &mut self,
        cause: Cause,
    ) -> color_eyre::Result<()> {
        match self.store.find_state(&self.state) {
            Some(id) => self.draw(id, FrameSource::Hit, cause),
            None => {
                self.waiting = Some(cause);
                return Ok(());
            }
        }
    }

    fn on_host(
        &mut self,
        msg: HostMsg,
        blob: &[u8],
    ) -> color_eyre::Result<()> {
        match msg {
            HostMsg::Pong { .. } => {}
            HostMsg::Frame { id, state, base } => {
                let len = self.width as usize * self.height as usize * 2;
                let base_cells = match base {
                    Some(base) => match self.store.cells(base) {
                        Some(cells) => Some(cells),
                        None => {
                            self.stats.undecodable += 1;
                            return Ok(());
                        }
                    },
                    None => None,
                };
                // Decoded on arrival, so a bad frame is dropped here and never drawn.
                let Some(cells) = decode_diff(base_cells.as_deref(), len, blob) else {
                    self.stats.undecodable += 1;
                    return Ok(());
                };
                self.stats.frames_received += 1;
                let ahead = state.anim_tick as f64 - self.state.anim_tick as f64;
                let n = self.stats.frames_received as f64;
                self.stats.mean_ticks_ahead += (ahead - self.stats.mean_ticks_ahead) / n;
                self.stats.frames_late += (ahead < 0.0) as u64;
                let pinned: Vec<u32> = self.recent_shown.iter().copied().collect();
                let packed = base.is_none().then(|| blob.to_vec());
                self.store.insert_cells(id, state, &cells, packed, &pinned);
                if let Some(cause) = self.waiting
                    && state == self.state
                {
                    return self.draw(id, FrameSource::Miss, cause);
                }
            }
            HostMsg::Truth {
                window,
                state,
                frame_hash,
            } => self.check_truth(window, state, frame_hash),
        }
        return Ok(());
    }

    fn check_truth(
        &mut self,
        window: u64,
        state: WorldState,
        hash: u64,
    ) {
        self.stats.truths += 1;
        if let Some((_, mine)) = self.history.iter().find(|(w, _)| *w == window)
            && *mine != state
        {
            self.stats.desyncs += 1;
        }
        if let Some(&shown) = self.displayed.get(&state) {
            self.stats.verified += 1;
            if shown != hash {
                self.stats.wrong_frames += 1;
            }
        }
    }

    fn draw(
        &mut self,
        id: u32,
        source: FrameSource,
        cause: Cause,
    ) -> color_eyre::Result<()> {
        let Some(cells) = self.store.cells(id) else {
            return Err(eyre!("frame {id} left the store before drawing"));
        };
        let hash = frame_hash(&cells);
        let frame = FrameBuffer::from_cells(self.width, self.height, &cells)
            .ok_or_else(|| eyre!("frame {id} has the wrong size"))?;
        if let Some(dir) = &self.frames_dir {
            let path = dir.join(format!("{:020}.ppm", mono_ns()));
            frame
                .write_ppm(&path, 2)
                .map_err(|err| eyre!("write {}: {err}", path.display()))?;
        }
        let ready_at = Instant::now();
        let version = self.version;
        let frame_id = self.frame_id;
        self.terminal.draw(|out| {
            draw_into(out.buffer_mut(), &frame, "");
            if frame_id {
                draw_frame_id(out.buffer_mut(), version);
            }
        })?;
        self.log.present(PresentRecord {
            ready_at,
            at: Instant::now(),
            version,
            anim_tick: self.state.anim_tick,
            paused: self.state.paused,
            source,
            cause,
        });
        self.shown_frame = Some(id);
        if self.recent_shown.back() != Some(&id) {
            if self.recent_shown.len() >= PINNED_SHOWN {
                self.recent_shown.pop_front();
            }
            self.recent_shown.push_back(id);
        }
        self.shown_version = version;
        self.waiting = None;
        self.remember_displayed(hash);
        return Ok(());
    }

    fn remember_displayed(
        &mut self,
        hash: u64,
    ) {
        if self.displayed.insert(self.state, hash).is_none() {
            if self.displayed_order.len() >= DISPLAYED_STATES
                && let Some(old) = self.displayed_order.pop_front()
            {
                self.displayed.remove(&old);
            }
            self.displayed_order.push_back(self.state);
        }
    }
}
