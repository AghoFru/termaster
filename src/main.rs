use crossterm::event::{Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::DefaultTerminal;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant};
use termaster::export::{ExportConfig, export_frames};
use termaster::geometry::FrameBuffer;
use termaster::scene::{
    self, cube_benchmark, magnolia_get_well_scene, save_scene, spinning_donut_scene,
};
use termaster::sim::bench::{bench_main, spec_config};
use termaster::sim::plain::{PlainConfig, PlainLoop, run_plain};
use termaster::sim::pool::{ENGINE_CHANNEL_CAPACITY, EngineMsg, InputEvent};
use termaster::sim::present::{Presenter, draw_into};
use termaster::sim::render::SceneStatic;
use termaster::sim::spec::{ModelKind, SpecConfig, SpecEngine};
use termaster::sim::state::{Action, FrameKey};

/// Set once to end the app. The engines stop when it is true.
static QUIT: AtomicBool = AtomicBool::new(false);
const DEFAULT_MAGNOLIA_MESH_PATH: &str = "assets/magnolia.obj";
const MAX_DEFAULT_WORKERS: usize = 6;
const LOG_RECORDS: usize = 4096;

// The bench features tick as fast as the loop allows, as their old game loops did.
#[cfg(any(feature = "bench-fast", feature = "bench-real"))]
const GAME_TICK: Duration = Duration::ZERO;
#[cfg(not(any(feature = "bench-fast", feature = "bench-real")))]
const GAME_TICK: Duration = Duration::from_millis(32);

fn main() -> color_eyre::Result<()> {
    color_eyre::install()?;

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "bench-predict") {
        return bench_main(&args);
    }
    let flamegraph_run = args.iter().any(|arg| arg == "flamegraph-run");
    let scene = select_scene(&args);

    if args.iter().any(|arg| arg == "export") {
        export_frames(&scene, ExportConfig::from_args(&args)?)?;
        return Ok(());
    }

    save_scene(&scene)?;
    let static_scene = SceneStatic::from_scene_file(&scene)?;
    let (tx, rx) = sync_channel(ENGINE_CHANNEL_CAPACITY);

    enable_raw_mode()?;
    execute!(std::io::stdout(), EnterAlternateScreen)?;
    let terminal = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;
    let presenter = TerminalPresenter { terminal };

    let input_handle = if flamegraph_run {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(8));
            QUIT.store(true, Ordering::Relaxed);
        });
        None
    } else {
        let input_tx = tx.clone();
        Some(std::thread::spawn(move || {
            let _ = get_input(&input_tx);
        }))
    };

    let start = Instant::now();
    let predict = !args.iter().any(|arg| arg == "--no-predict") && GAME_TICK > Duration::ZERO;
    if predict {
        let config = SpecConfig {
            hud: args.iter().any(|arg| arg == "--hud"),
            log_records: LOG_RECORDS,
            ..spec_config(worker_count(&args), ModelKind::Predictor, start)
        };
        SpecEngine::new(static_scene, presenter, rx, tx, config).run(&QUIT)?;
    } else {
        let config = PlainConfig {
            tick: GAME_TICK,
            render_loop: PlainLoop::Spin,
            start,
            log_records: LOG_RECORDS,
        };
        drop(tx);
        run_plain(static_scene, presenter, rx, config, &QUIT)?;
    }

    if let Some(input_handle) = input_handle {
        input_handle.join().unwrap();
        let _ = crossterm::event::read();
    }

    disable_raw_mode()?;
    execute!(std::io::stdout(), LeaveAlternateScreen)?;
    Ok(())
}

struct TerminalPresenter {
    terminal: DefaultTerminal,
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
    ) -> std::io::Result<()> {
        self.terminal
            .draw(|out| draw_into(out.buffer_mut(), frame, hud))?;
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

fn select_scene(args: &[String]) -> scene::SceneFile {
    let selected_scene = arg_string(args, "--select_scene").or_else(|| arg_string(args, "--scene"));

    if selected_scene.as_deref() == Some("magnolia") || args.iter().any(|arg| arg == "magnolia") {
        let mesh_path =
            arg_string(args, "--mesh").unwrap_or_else(|| DEFAULT_MAGNOLIA_MESH_PATH.to_string());
        return magnolia_get_well_scene(mesh_path);
    }

    if selected_scene.as_deref() == Some("donut") || args.iter().any(|arg| arg == "donut") {
        return spinning_donut_scene();
    }

    return demo_scene();
}

fn demo_scene() -> scene::SceneFile {
    //let scene = load_or_create_scene()?;
    return cube_benchmark();
}

fn arg_string(
    args: &[String],
    flag: &str,
) -> Option<String> {
    let index = args.iter().position(|arg| arg == flag)?;
    return args.get(index + 1).cloned();
}

/// Keys: arrows turn the scene, w and s move it nearer and farther, a and d move it
/// sideways, space pauses the animation, q quits.
fn key_action(code: KeyCode) -> Option<Action> {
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

fn get_input(tx: &SyncSender<EngineMsg>) -> std::io::Result<()> {
    while !QUIT.load(Ordering::Relaxed) {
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
        if let Some(action) = key_action(key_event.code) {
            let input = InputEvent {
                action,
                at: Instant::now(),
            };
            if tx.send(EngineMsg::Input(input)).is_err() {
                break;
            }
        }
    }
    Ok(())
}
