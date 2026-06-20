use crossterm::event::KeyCode;
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::DefaultTerminal;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};
use termaster::captions::{SceneCaption, draw_scene_overlay};
use termaster::export::{ExportConfig, export_frames};
use termaster::geometry::{EdgePool, FrameBuffer, LightPool, TrianglePool};
use termaster::groups::{PolyGroups, update_groups_serial};
use termaster::points::PointPool;
use termaster::scene::{
    self, build_runtime_scene, cube_benchmark, magnolia_get_well_scene, save_scene,
    spinning_donut_scene,
};
use termaster::world;

static RUNNING: AtomicBool = AtomicBool::new(true);
static SCREEN_WIDTH: AtomicU16 = AtomicU16::new(80);
static SCREEN_HEIGHT: AtomicU16 = AtomicU16::new(24);
static TPS: AtomicU32 = AtomicU32::new(0);
const DEFAULT_MAGNOLIA_MESH_PATH: &str = "assets/magnolia.obj";

fn main() -> color_eyre::Result<()> {
    color_eyre::install()?;

    let args: Vec<String> = std::env::args().collect();
    let flamegraph_run = args.iter().any(|arg| arg == "flamegraph-run");
    let scene = select_scene(&args);
    let caption = scene.caption.clone();

    if args.iter().any(|arg| arg == "export") {
        export_frames(&scene, ExportConfig::from_args(&args)?)?;
        return Ok(());
    }

    save_scene(&scene)?;
    let (point_pool, edge_pool, triangle_pool, poly_groups, light_pool) =
        build_runtime_scene(&scene)?;

    enable_raw_mode()?;
    execute!(std::io::stdout(), EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;

    let render_pool = point_pool.clone();
    let (point_pool_tx, point_pool_rx) = sync_channel(1);

    let render_handle = std::thread::spawn(move || {
        render_loop(
            &mut terminal,
            edge_pool,
            triangle_pool,
            render_pool,
            point_pool_rx,
            light_pool,
            caption,
        )
    });
    let game_handle = std::thread::spawn(move || game_loop(poly_groups, point_pool, point_pool_tx));
    let input_handle = if flamegraph_run {
        None
    } else {
        Some(std::thread::spawn(move || {
            let _ = get_input();
        }))
    };
    if flamegraph_run {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(8));
            RUNNING.store(false, Ordering::Relaxed);
        });
    }

    render_handle.join().unwrap().unwrap();
    game_handle.join().unwrap();
    if let Some(input_handle) = input_handle {
        input_handle.join().unwrap();
    }

    if !flamegraph_run {
        let _ = crossterm::event::read();
    }

    disable_raw_mode()?;
    execute!(std::io::stdout(), LeaveAlternateScreen)?;
    Ok(())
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

fn render_loop(
    terminal: &mut DefaultTerminal,
    edge_pool: EdgePool,
    triangle_pool: TrianglePool,
    mut point_pool: PointPool,
    point_pool_rx: Receiver<PointPool>,
    light_pool: LightPool,
    caption: Option<SceneCaption>,
) -> std::io::Result<()> {
    let mut frame_count = 0;
    let mut fps = 0;
    let mut fps_timer = Instant::now();
    let mut frame_buffer = FrameBuffer::new();

    while RUNNING.load(Ordering::Relaxed) {
        while let Ok(new_point_pool) = point_pool_rx.try_recv() {
            point_pool = new_point_pool;
        }
        frame_count += 1;
        if fps_timer.elapsed() >= Duration::from_secs(1) {
            fps = frame_count;
            frame_count = 0;
            fps_timer = Instant::now();
        }

        terminal.draw(|frame| {
            let area = frame.area();
            SCREEN_HEIGHT.store(area.height, Ordering::Relaxed);
            SCREEN_WIDTH.store(area.width, Ordering::Relaxed);

            let camera_pos = world::CameraPos {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            };
            let screen_width = area.width as f32 * 2.0;
            let screen_height = area.height as f32 * 4.0;
            point_pool.world_to_screen(camera_pos, screen_width, screen_height);
            frame_buffer.resize(area.width, area.height);
            frame_buffer.clear();
            triangle_pool.draw(&mut frame_buffer, &point_pool, &light_pool);
            edge_pool.draw_wire(&mut frame_buffer, &point_pool);
            draw_scene_overlay(&mut frame_buffer, caption.as_ref());

            let buf = frame.buffer_mut();
            frame_buffer.flush(buf);
            buf.set_string(
                0,
                0,
                format!("FPS: {fps}"),
                ratatui::style::Style::default(),
            );
            buf.set_string(
                0,
                1,
                format!("TPS: {}", TPS.load(Ordering::Relaxed)),
                ratatui::style::Style::default(),
            );
        })?;
    }
    return Ok(());
}

fn get_input() -> std::io::Result<()> {
    while RUNNING.load(Ordering::Relaxed) {
        if let crossterm::event::Event::Key(key_event) = crossterm::event::read()? {
            if key_event.code == KeyCode::Char('q') {
                RUNNING.store(false, Ordering::Relaxed);
                break;
            }
        }
    }
    Ok(())
}

#[cfg(not(any(feature = "bench-fast", feature = "bench-real")))]
fn game_loop(
    mut poly_groups: PolyGroups,
    mut point_pool: PointPool,
    point_pool_tx: SyncSender<PointPool>,
) {
    let game_tick = Duration::from_millis(32);
    let mut last_time = Instant::now();
    let mut tick_accum = Duration::ZERO;
    let mut tick_count = 0;
    let mut tps_timer = Instant::now();
    let publish_interval = Duration::from_millis(1);
    let mut publish_timer = Instant::now();

    while RUNNING.load(Ordering::Relaxed) {
        let now = Instant::now();
        tick_accum += now - last_time;
        last_time = now;

        if game_tick == Duration::ZERO {
            update_groups_serial(&mut poly_groups, &mut point_pool);
            tick_count += 1;
        } else {
            while tick_accum >= game_tick {
                update_groups_serial(&mut poly_groups, &mut point_pool);
                tick_accum -= game_tick;
                tick_count += 1;
            }
        }

        if tps_timer.elapsed() >= Duration::from_secs(1) {
            TPS.store(tick_count, Ordering::Relaxed);
            tick_count = 0;
            tps_timer = Instant::now();
        }

        if publish_timer.elapsed() >= publish_interval {
            let _ = point_pool_tx.try_send(point_pool.clone());
            publish_timer = Instant::now();
        }
    }
}

#[cfg(feature = "bench-fast")]
fn game_loop(
    mut poly_groups: PolyGroups,
    mut point_pool: PointPool,
    point_pool_tx: SyncSender<PointPool>,
) {
    const SAMPLE_TICKS: u32 = 16_384;

    let mut tick_count = 0;
    let mut tps_timer = Instant::now();

    while RUNNING.load(Ordering::Relaxed) {
        update_groups_serial(&mut poly_groups, &mut point_pool);
        tick_count += 1;

        if tick_count % SAMPLE_TICKS != 0 {
            continue;
        }

        let _ = point_pool_tx.try_send(point_pool.clone());

        let now = Instant::now();
        if now.duration_since(tps_timer) >= Duration::from_secs(1) {
            TPS.store(tick_count, Ordering::Relaxed);
            tick_count = 0;
            tps_timer = now;
        }
    }
}

#[cfg(feature = "bench-real")]
fn game_loop(
    mut poly_groups: PolyGroups,
    mut point_pool: PointPool,
    point_pool_tx: SyncSender<PointPool>,
) {
    let mut tick_count = 0;
    let mut tps_timer = Instant::now();

    while RUNNING.load(Ordering::Relaxed) {
        update_groups_serial(&mut poly_groups, &mut point_pool);
        tick_count += 1;

        let _ = point_pool_tx.try_send(point_pool.clone());

        if tps_timer.elapsed() >= Duration::from_secs(1) {
            TPS.store(tick_count, Ordering::Relaxed);
            tick_count = 0;
            tps_timer = Instant::now();
        }
    }
}
