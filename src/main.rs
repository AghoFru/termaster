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
use termaster::remote::bench::bench_remote_main;
use termaster::remote::client::client_main;
use termaster::remote::delay::delay_pipe_main;
use termaster::remote::host::serve_main;
use termaster::scene::save_scene;
use termaster::sim::bench::{bench_main, bench_trace_for, spec_config};
use termaster::sim::clock::ClockMap;
use termaster::sim::keys::key_action;
use termaster::sim::metrics::RunLog;
use termaster::sim::plain::{PlainConfig, PlainLoop, run_plain};
use termaster::sim::pool::{ENGINE_CHANNEL_CAPACITY, EngineMsg, InputEvent};
use termaster::sim::present::{Presenter, draw_frame_id, draw_into};
use termaster::sim::render::SceneStatic;
use termaster::sim::spec::{ModelKind, SpecConfig, SpecEngine};
use termaster::sim::state::FrameKey;
use termaster::sim::trace::{MAX_TRACE_EVENTS, Oracle, TraceEvent, load_trace, save_trace};
use termaster::sim::workload::{Workload, workload};

/// Set once to end the app. The engines stop when it is true.
static QUIT: AtomicBool = AtomicBool::new(false);
const DEFAULT_MAGNOLIA_MESH_PATH: &str = "assets/magnolia.obj";
const MAX_DEFAULT_WORKERS: usize = 6;
const LOG_RECORDS: usize = 1 << 16;

/// One game tick. The predictor and the planner assume this rate, so it is not a flag.
const GAME_TICK: Duration = Duration::from_millis(32);

const USAGE: &str = "\
termaster [--scene NAME] [--workers N] [--no-predict] [--hud]
    play a scene in the terminal
termaster export --video FILE.mp4|FILE.gif [--scene NAME] [--seconds N]
    render a scene, or a scripted snake game, to a video
termaster serve [--workers N]
    remote host: reads the client on stdin, writes frames on stdout
termaster connect HOST [--scene NAME] [--remote-bin PATH]
    play on a host over SSH with speculative frames
termaster client [--scene NAME] -- COMMAND...
    local side of a remote session; COMMAND starts the host, e.g. ssh -tt HOST termaster serve
termaster bench-predict | bench-e2e | bench-remote
    benchmarks, see docs/input-prediction.md

Scenes: torus-field (default), torus-field-large, donut, magnolia, snake";

/// The mode a command line asks for. The first argument picks it, and a flag keeps play mode.
#[derive(Debug, PartialEq, Eq)]
enum Mode {
    Play,
    Export,
    Serve,
    Client,
    Connect,
    DelayPipe,
    BenchPredict,
    BenchE2e,
    BenchRemote,
    Help,
}

fn mode(args: &[String]) -> color_eyre::Result<Mode> {
    let Some(word) = args.get(1) else {
        return Ok(Mode::Play);
    };
    return Ok(match word.as_str() {
        "play" => Mode::Play,
        "export" => Mode::Export,
        "serve" => Mode::Serve,
        "client" => Mode::Client,
        "connect" => Mode::Connect,
        "delay-pipe" => Mode::DelayPipe,
        "bench-predict" => Mode::BenchPredict,
        "bench-e2e" => Mode::BenchE2e,
        "bench-remote" => Mode::BenchRemote,
        "help" | "--help" | "-h" => Mode::Help,
        flag if flag.starts_with('-') => Mode::Play,
        other => {
            return Err(color_eyre::eyre::eyre!(
                "unknown command {other:?}\n\n{USAGE}"
            ));
        }
    });
}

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
    return match mode(&args)? {
        Mode::Play => play(&args),
        Mode::Export => export_video(&args),
        Mode::Serve => serve_main(&args),
        Mode::Client => client_main(&args),
        Mode::Connect => connect(&args),
        Mode::DelayPipe => delay_pipe_main(&args),
        Mode::BenchPredict => bench_main(&args),
        Mode::BenchE2e => bench_e2e_main(&args),
        Mode::BenchRemote => bench_remote_main(&args),
        Mode::Help => {
            println!("{USAGE}");
            Ok(())
        }
    };
}

/// `termaster connect HOST`: the client, with `ssh -tt HOST termaster serve` as its transport.
fn connect(args: &[String]) -> color_eyre::Result<()> {
    let host = args
        .get(2)
        .filter(|word| !word.starts_with('-'))
        .ok_or_else(|| color_eyre::eyre::eyre!("usage: termaster connect HOST\n\n{USAGE}"))?;
    let scene = arg_string(args, "--scene").unwrap_or_else(|| "snake".to_string());
    let remote_bin = arg_string(args, "--remote-bin").unwrap_or_else(|| "termaster".to_string());
    let client_args: Vec<String> = [
        args[0].as_str(),
        "client",
        "--scene",
        &scene,
        "--",
        "ssh",
        "-tt",
        host,
        &remote_bin,
        "serve",
    ]
    .iter()
    .map(|word| word.to_string())
    .collect();
    return client_main(&client_args);
}

fn play(args: &[String]) -> color_eyre::Result<()> {
    let options = AppOptions::parse(args)?;
    let loaded = workload(&options.scene, &options.mesh)?;
    save_scene(&loaded.scene)?;
    return run_interactive(&options, loaded);
}

fn export_video(args: &[String]) -> color_eyre::Result<()> {
    let options = AppOptions::parse(args)?;
    let loaded = workload(&options.scene, &options.mesh)?;
    let config = ExportConfig::from_args(args)?;
    let trace = bench_trace_for(options.trace.as_deref(), &loaded, 1, config.seconds())?;
    export_frames(&loaded, &trace, config)?;
    return Ok(());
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
            predict: !has("--no-predict"),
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
    return arg_string(args, "--scene").unwrap_or_else(|| "torus-field".to_string());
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

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<String> {
        return std::iter::once("termaster")
            .chain(words.iter().copied())
            .map(String::from)
            .collect();
    }

    #[test]
    fn first_argument_picks_the_mode() {
        assert_eq!(mode(&argv(&[])).unwrap(), Mode::Play);
        assert_eq!(mode(&argv(&["--scene", "snake"])).unwrap(), Mode::Play);
        assert_eq!(
            mode(&argv(&["export", "--video", "a.gif"])).unwrap(),
            Mode::Export
        );
        assert_eq!(
            mode(&argv(&["bench-predict", "--child"])).unwrap(),
            Mode::BenchPredict
        );
        assert_eq!(mode(&argv(&["client", "--", "ssh"])).unwrap(), Mode::Client);
        assert_eq!(mode(&argv(&["serve"])).unwrap(), Mode::Serve);
        assert_eq!(mode(&argv(&["connect", "host"])).unwrap(), Mode::Connect);
        assert_eq!(mode(&argv(&["--help"])).unwrap(), Mode::Help);
    }

    #[test]
    fn a_later_word_does_not_pick_a_mode() {
        // Before this rule, any argument named "export" or "bench-e2e" changed the mode.
        assert_eq!(mode(&argv(&["--scene", "export"])).unwrap(), Mode::Play);
        assert_eq!(
            mode(&argv(&["--label", "bench-remote"])).unwrap(),
            Mode::Play
        );
    }

    #[test]
    fn an_unknown_command_is_an_error() {
        assert!(mode(&argv(&["snake"])).is_err());
    }

    #[test]
    fn scene_comes_only_from_the_scene_flag() {
        assert_eq!(scene_name(&argv(&["snake"])), "torus-field");
        assert_eq!(scene_name(&argv(&["--scene", "snake"])), "snake");
    }
}
