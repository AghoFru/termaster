use crossterm::event::{Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::DefaultTerminal;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant};
use termaster::e2e::bench::bench_e2e_main;
use termaster::export::{ExportConfig, export_frames};
use termaster::geometry::FrameBuffer;
use termaster::scene::save_scene;
use termaster::sim::bench::{bench_main, bench_trace_for, spec_config};
use termaster::sim::clock::ClockMap;
use termaster::sim::metrics::RunLog;
use termaster::sim::plain::{PlainConfig, PlainLoop, run_plain};
use termaster::sim::pool::{ENGINE_CHANNEL_CAPACITY, EngineMsg, InputEvent};
use termaster::sim::present::{Presenter, draw_frame_id, draw_into};
use termaster::sim::render::SceneStatic;
use termaster::sim::spec::{ModelKind, SpecConfig, SpecEngine};
use termaster::sim::state::{Action, FrameKey};
use termaster::sim::trace::{MAX_TRACE_EVENTS, Oracle, TraceEvent, load_trace, save_trace};
use termaster::sim::workload::{Workload, workload};

/// Set once to end the app. The engines stop when it is true.
static QUIT: AtomicBool = AtomicBool::new(false);
const DEFAULT_MAGNOLIA_MESH_PATH: &str = "assets/magnolia.obj";
const MAX_DEFAULT_WORKERS: usize = 6;
const LOG_RECORDS: usize = 1 << 16;

// The bench features tick as fast as the loop allows, as their old game loops did.
#[cfg(any(feature = "bench-fast", feature = "bench-real"))]
const GAME_TICK: Duration = Duration::ZERO;
#[cfg(not(any(feature = "bench-fast", feature = "bench-real")))]
const GAME_TICK: Duration = Duration::from_millis(32);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModelChoice {
    Predict,
    Perfect,
    Forced(u32),
}

struct AppOptions {
    scene: String,
    mesh: String,
    predict: bool,
    plain_loop: PlainLoop,
    model: ModelChoice,
    trace: Option<String>,
    hud: bool,
    workers: usize,
    frame_id: bool,
    log_json: Option<PathBuf>,
    start_ns: Option<u64>,
    record: Option<PathBuf>,
    seconds: Option<u64>,
    flamegraph: bool,
}

fn main() -> color_eyre::Result<()> {
    color_eyre::install()?;

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "bench-predict") {
        return bench_main(&args);
    }
    if args.iter().any(|arg| arg == "bench-e2e") {
        return bench_e2e_main(&args);
    }
    let options = AppOptions::parse(&args)?;
    let loaded = workload(&options.scene, &options.mesh)?;

    if args.iter().any(|arg| arg == "export") {
        let config = ExportConfig::from_args(&args)?;
        let trace = bench_trace_for(options.trace.as_deref(), &loaded, 1, config.seconds())?;
        export_frames(&loaded, &trace, config)?;
        return Ok(());
    }

    save_scene(&loaded.scene)?;
    return run_interactive(&options, loaded);
}

impl AppOptions {
    fn parse(args: &[String]) -> color_eyre::Result<Self> {
        let has = |flag: &str| args.iter().any(|arg| arg == flag);
        let model = match arg_string(args, "--model").as_deref() {
            None | Some("predict") => ModelChoice::Predict,
            Some("perfect") => ModelChoice::Perfect,
            Some(other) => other
                .strip_prefix("forced-")
                .and_then(|p| p.parse().ok())
                .filter(|p| *p <= 100)
                .map(ModelChoice::Forced)
                .ok_or_else(|| color_eyre::eyre::eyre!("unknown --model {other:?}"))?,
        };
        let plain_loop = match arg_string(args, "--plain-loop").as_deref() {
            None | Some("spin") => PlainLoop::Spin,
            Some("on-change") => PlainLoop::OnChange,
            Some(other) => return Err(color_eyre::eyre::eyre!("unknown --plain-loop {other:?}")),
        };
        let parse_u64 = |flag: &str| -> color_eyre::Result<Option<u64>> {
            arg_string(args, flag)
                .map(|v| {
                    v.parse()
                        .map_err(|_| color_eyre::eyre::eyre!("bad {flag} {v:?}"))
                })
                .transpose()
        };
        return Ok(Self {
            scene: scene_name(args),
            mesh: arg_string(args, "--mesh")
                .unwrap_or_else(|| DEFAULT_MAGNOLIA_MESH_PATH.to_string()),
            predict: !has("--no-predict") && GAME_TICK > Duration::ZERO,
            plain_loop,
            model,
            trace: arg_string(args, "--trace"),
            hud: has("--hud"),
            workers: worker_count(args),
            frame_id: has("--frame-id"),
            log_json: arg_string(args, "--log-json").map(PathBuf::from),
            start_ns: parse_u64("--start-ns")?,
            record: arg_string(args, "--record").map(PathBuf::from),
            seconds: parse_u64("--seconds")?,
            flamegraph: has("flamegraph-run"),
        });
    }
}

fn scene_name(args: &[String]) -> String {
    if let Some(name) = arg_string(args, "--select_scene").or_else(|| arg_string(args, "--scene")) {
        return name;
    }
    for name in ["magnolia", "donut", "snake"] {
        if args.iter().any(|arg| arg == name) {
            return name.to_string();
        }
    }
    return "torus-field".to_string();
}

fn run_interactive(
    options: &AppOptions,
    loaded: Workload,
) -> color_eyre::Result<()> {
    let static_scene = SceneStatic::from_scene_file(&loaded.scene)?;
    let model = model_kind(options)?;
    let (tx, rx) = sync_channel(ENGINE_CHANNEL_CAPACITY);
    let clock = ClockMap::now();
    let start = options
        .start_ns
        .map(|ns| clock.to_instant(ns))
        .unwrap_or_else(Instant::now);

    enable_raw_mode()?;
    execute!(std::io::stdout(), EnterAlternateScreen)?;
    let terminal = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;
    let presenter = TerminalPresenter {
        terminal,
        frame_id: options.frame_id,
    };

    let stop_after = match (options.flamegraph, options.seconds) {
        (true, _) => Some(8),
        (false, seconds) => seconds,
    };
    if let Some(seconds) = stop_after {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(seconds));
            QUIT.store(true, Ordering::Relaxed);
        });
    }
    let input_handle = (!options.flamegraph).then(|| {
        let input_tx = tx.clone();
        let game = loaded.is_game;
        std::thread::spawn(move || get_input(&input_tx, game, start))
    });

    let log = run_engine(
        options,
        static_scene,
        loaded,
        model,
        presenter,
        rx,
        tx,
        start,
    )?;
    let recorded = match input_handle {
        Some(handle) => handle
            .join()
            .map_err(|_| color_eyre::eyre::eyre!("input thread panicked"))??,
        None => Vec::new(),
    };
    if stop_after.is_none() && !options.flamegraph {
        let _ = crossterm::event::read();
    }
    disable_raw_mode()?;
    execute!(std::io::stdout(), LeaveAlternateScreen)?;

    if let Some(path) = &options.log_json {
        std::fs::write(path, serde_json::to_string(&log.to_json(&clock))?)?;
    }
    if let Some(path) = &options.record {
        save_trace(path, &recorded)?;
    }
    Ok(())
}

fn model_kind(options: &AppOptions) -> color_eyre::Result<ModelKind> {
    if options.model == ModelChoice::Predict {
        return Ok(ModelKind::Predictor);
    }
    let path = options
        .trace
        .as_deref()
        .ok_or_else(|| color_eyre::eyre::eyre!("--model perfect and forced-N need --trace"))?;
    let oracle = Arc::new(Oracle::from_trace(&load_trace(path.as_ref())?, GAME_TICK));
    return Ok(match options.model {
        ModelChoice::Forced(percent) => ModelKind::Forced {
            oracle,
            keep_permille: percent * 10,
            seed: 1,
        },
        _ => ModelKind::Oracle(oracle),
    });
}

fn run_engine(
    options: &AppOptions,
    scene: Arc<SceneStatic>,
    loaded: Workload,
    model: ModelKind,
    presenter: TerminalPresenter,
    rx: std::sync::mpsc::Receiver<EngineMsg>,
    tx: SyncSender<EngineMsg>,
    start: Instant,
) -> color_eyre::Result<RunLog> {
    if options.predict {
        let config = SpecConfig {
            hud: options.hud,
            log_records: LOG_RECORDS,
            ..spec_config(options.workers, model, start, loaded.initial)
        };
        let (log, _) = SpecEngine::new(scene, presenter, rx, tx, config).run(&QUIT)?;
        return Ok(log);
    }
    let config = PlainConfig {
        tick: GAME_TICK,
        render_loop: options.plain_loop,
        start,
        log_records: LOG_RECORDS,
        initial: loaded.initial,
    };
    drop(tx);
    let (log, _) = run_plain(scene, presenter, rx, config, &QUIT)?;
    return Ok(log);
}

struct TerminalPresenter {
    terminal: DefaultTerminal,
    frame_id: bool,
}

impl Presenter for TerminalPresenter {
    fn viewport(&mut self) -> (u16, u16) {
        return self
            .terminal
            .size()
            .map(|size| (size.width, size.height))
            .unwrap_or((80, 24));
    }

    fn present(
        &mut self,
        _key: &FrameKey,
        frame: &FrameBuffer,
        hud: &str,
        version: u64,
    ) -> std::io::Result<()> {
        let frame_id = self.frame_id;
        self.terminal.draw(|out| {
            draw_into(out.buffer_mut(), frame, hud);
            if frame_id {
                draw_frame_id(out.buffer_mut(), version);
            }
        })?;
        return Ok(());
    }
}

fn worker_count(args: &[String]) -> usize {
    let spare = std::thread::available_parallelism()
        .map(|cores| cores.get().saturating_sub(2))
        .unwrap_or(1);
    let default = spare.clamp(1, MAX_DEFAULT_WORKERS);
    return arg_string(args, "--workers")
        .and_then(|value| value.parse().ok())
        .unwrap_or(default);
}

fn arg_string(
    args: &[String],
    flag: &str,
) -> Option<String> {
    let index = args.iter().position(|arg| arg == flag)?;
    return args.get(index + 1).cloned();
}

/// Scene keys: arrows turn the scene, w and s move it nearer and farther, a and d move it
/// sideways. Snake keys: left and right (or a and d) turn. Space pauses, q quits.
fn key_action(
    code: KeyCode,
    game: bool,
) -> Option<Action> {
    if game {
        return match code {
            KeyCode::Left | KeyCode::Char('a') => Some(Action::TurnLeft),
            KeyCode::Right | KeyCode::Char('d') => Some(Action::TurnRight),
            KeyCode::Char(' ') => Some(Action::TogglePause),
            _ => None,
        };
    }
    return match code {
        KeyCode::Left => Some(Action::YawLeft),
        KeyCode::Right => Some(Action::YawRight),
        KeyCode::Up => Some(Action::PitchUp),
        KeyCode::Down => Some(Action::PitchDown),
        KeyCode::Char('w') => Some(Action::DollyIn),
        KeyCode::Char('s') => Some(Action::DollyOut),
        KeyCode::Char('a') => Some(Action::PanLeft),
        KeyCode::Char('d') => Some(Action::PanRight),
        KeyCode::Char(' ') => Some(Action::TogglePause),
        _ => None,
    };
}

/// Reads keys until quit. Returns the keys with their times from `start`, for `--record`.
fn get_input(
    tx: &SyncSender<EngineMsg>,
    game: bool,
    start: Instant,
) -> std::io::Result<Vec<TraceEvent>> {
    let mut recorded = Vec::new();
    while !QUIT.load(Ordering::Relaxed) {
        // The poll only bounds how long a quit can go unseen. A ready key returns at once.
        if !crossterm::event::poll(Duration::from_millis(50))? {
            continue;
        }
        let Event::Key(key_event) = crossterm::event::read()? else {
            continue;
        };
        if key_event.kind == KeyEventKind::Release {
            continue;
        }
        if key_event.code == KeyCode::Char('q') {
            QUIT.store(true, Ordering::Relaxed);
            break;
        }
        let Some(action) = key_action(key_event.code, game) else {
            continue;
        };
        let at = Instant::now();
        if recorded.len() < MAX_TRACE_EVENTS {
            recorded.push(TraceEvent {
                offset: at.saturating_duration_since(start),
                action,
            });
        }
        if tx
            .send(EngineMsg::Input(InputEvent { action, at }))
            .is_err()
        {
            break;
        }
    }
    Ok(recorded)
}
