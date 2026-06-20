use crossterm::event::KeyCode;
use ratatui::DefaultTerminal;

mod world;

mod points;
use points::PointPool;

mod shapes;

mod groups;
use groups::{PolyGroups, update_groups_serial};

mod scene;
use scene::{
    CaptionAnchor, SceneCaption, build_runtime_scene, cube_benchmark, magnolia_get_well_scene,
    save_scene, spinning_donut_scene,
};

mod geometry;
use geometry::{EdgePool, FrameBuffer, LightPool, TrianglePool};

use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use indicatif::{ProgressBar, ProgressStyle};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

#[cfg(all(feature = "bench-fast", feature = "bench-real"))]
compile_error!("bench-fast and bench-real are separate benchmark modes; enable only one");

static RUNNING: AtomicBool = AtomicBool::new(true);
static SCREEN_WIDTH: AtomicU16 = AtomicU16::new(80);
static SCREEN_HEIGHT: AtomicU16 = AtomicU16::new(24);
static TPS: AtomicU32 = AtomicU32::new(0);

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
            arg_string(args, "--mesh").unwrap_or_else(|| "assets/magnolia.obj".to_string());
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

struct ExportConfig {
    seconds: u32,
    fps: u32,
    width: u16,
    height: u16,
    pixel_scale: usize,
    render_threads: usize,
    output_dir: PathBuf,
    video_path: PathBuf,
    format: ExportFormat,
    keep_frames: bool,
}

#[derive(Clone, Copy)]
enum ExportFormat {
    Mp4,
    Gif,
}

impl ExportConfig {
    fn from_args(args: &[String]) -> color_eyre::Result<Self> {
        let video_path =
            PathBuf::from(arg_string(args, "--video").unwrap_or_else(|| "out.mp4".to_string()));
        let format = ExportFormat::from_path(&video_path)?;
        let output_dir = arg_string(args, "--out")
            .map(PathBuf::from)
            .unwrap_or_else(|| default_export_frame_dir(&video_path));

        return Ok(Self {
            seconds: arg_value(args, "--seconds")?.unwrap_or(5),
            fps: arg_value(args, "--fps")?.unwrap_or(30),
            width: arg_value(args, "--width")?.unwrap_or(160),
            height: arg_value(args, "--height")?.unwrap_or(48),
            pixel_scale: arg_value(args, "--scale")?.unwrap_or(3),
            render_threads: arg_value(args, "--threads")?
                .unwrap_or_else(default_export_thread_count)
                .max(1),
            output_dir,
            video_path,
            format,
            keep_frames: args.iter().any(|arg| arg == "--keep-frames"),
        });
    }
}

impl ExportFormat {
    fn from_path(path: &Path) -> color_eyre::Result<Self> {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        return match extension.as_str() {
            "mp4" => Ok(Self::Mp4),
            "gif" => Ok(Self::Gif),
            _ => Err(color_eyre::eyre::eyre!(
                "unsupported export extension for {}; use .mp4 or .gif",
                path.display()
            )),
        };
    }
}

fn default_export_thread_count() -> usize {
    return std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
}

fn default_export_frame_dir(video_path: &Path) -> PathBuf {
    let file_stem = video_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("termaster");
    let base_dir = video_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    return base_dir.join(format!("{file_stem}-termaster-frames"));
}

fn arg_value<T>(
    args: &[String],
    flag: &str,
) -> color_eyre::Result<Option<T>>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    let Some(index) = args.iter().position(|arg| arg == flag) else {
        return Ok(None);
    };
    let Some(value) = args.get(index + 1) else {
        return Err(color_eyre::eyre::eyre!("missing value after {flag}"));
    };

    return value
        .parse::<T>()
        .map(Some)
        .map_err(|err| color_eyre::eyre::eyre!("invalid value for {flag}: {err}"));
}

fn arg_string(
    args: &[String],
    flag: &str,
) -> Option<String> {
    let index = args.iter().position(|arg| arg == flag)?;
    return args.get(index + 1).cloned();
}

fn export_frames(
    scene: &scene::SceneFile,
    config: ExportConfig,
) -> color_eyre::Result<()> {
    validate_frame_dir(&config.output_dir)?;
    std::fs::create_dir_all(&config.output_dir)?;

    let (point_pool, edge_pool, triangle_pool, poly_groups, light_pool) =
        build_runtime_scene(scene)?;
    let total_frames = config.seconds * config.fps;
    let render_progress = export_progress_bar(total_frames, "rendering frames")?;
    let render_threads = config.render_threads.min(total_frames.max(1) as usize);

    println!("rendering {total_frames} frames with {render_threads} thread(s)");

    render_export_frame_chunks(
        scene.caption.as_ref(),
        &config,
        total_frames,
        render_threads,
        &point_pool,
        &edge_pool,
        &triangle_pool,
        &poly_groups,
        &light_pool,
        &render_progress,
    )?;

    render_progress.finish_with_message("rendered frames");
    println!(
        "wrote {total_frames} PPM frames to {} at {} fps",
        config.output_dir.display(),
        config.fps
    );
    encode_export_video(&config)?;

    if config.keep_frames {
        println!("kept PPM frames in {}", config.output_dir.display());
    } else {
        cleanup_export_frames(&config.output_dir)?;
    }

    println!("video written to {}", config.video_path.display());

    return Ok(());
}

fn render_export_frame_chunks(
    caption: Option<&SceneCaption>,
    config: &ExportConfig,
    total_frames: u32,
    render_threads: usize,
    point_pool: &PointPool,
    edge_pool: &EdgePool,
    triangle_pool: &TrianglePool,
    poly_groups: &PolyGroups,
    light_pool: &LightPool,
    render_progress: &ProgressBar,
) -> color_eyre::Result<()> {
    std::thread::scope(|scope| -> color_eyre::Result<()> {
        let mut handles = Vec::with_capacity(render_threads);

        for thread_index in 0..render_threads {
            let start_frame = thread_index as u32 * total_frames / render_threads as u32;
            let end_frame = (thread_index as u32 + 1) * total_frames / render_threads as u32;
            let progress = render_progress.clone();

            handles.push(scope.spawn(move || {
                render_export_frame_range(
                    caption,
                    config,
                    start_frame,
                    end_frame,
                    point_pool,
                    edge_pool,
                    triangle_pool,
                    poly_groups,
                    light_pool,
                    &progress,
                )
            }));
        }

        for handle in handles {
            handle
                .join()
                .map_err(|_| color_eyre::eyre::eyre!("export render worker panicked"))??;
        }

        return Ok(());
    })
}

fn render_export_frame_range(
    caption: Option<&SceneCaption>,
    config: &ExportConfig,
    start_frame: u32,
    end_frame: u32,
    point_pool: &PointPool,
    edge_pool: &EdgePool,
    triangle_pool: &TrianglePool,
    poly_groups: &PolyGroups,
    light_pool: &LightPool,
    render_progress: &ProgressBar,
) -> color_eyre::Result<()> {
    let mut point_pool = point_pool.clone();
    let mut poly_groups = poly_groups.clone();
    let mut frame_buffer = FrameBuffer::new();
    frame_buffer.resize(config.width, config.height);

    let camera_pos = world::CameraPos {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    let screen_width = config.width as f32 * 2.0;
    let screen_height = config.height as f32 * 4.0;

    for _ in 0..start_frame {
        update_groups_serial(&mut poly_groups, &mut point_pool);
    }

    for frame in start_frame..end_frame {
        update_groups_serial(&mut poly_groups, &mut point_pool);
        point_pool.world_to_screen(camera_pos, screen_width, screen_height);
        frame_buffer.clear();
        triangle_pool.draw(&mut frame_buffer, &point_pool, light_pool);
        edge_pool.draw_wire(&mut frame_buffer, &point_pool);
        draw_scene_overlay(&mut frame_buffer, caption);

        let path = config.output_dir.join(format!("frame_{frame:06}.ppm"));
        frame_buffer.write_ppm(path, config.pixel_scale)?;
        render_progress.inc(1);
    }

    return Ok(());
}

fn cleanup_export_frames(path: &Path) -> color_eyre::Result<()> {
    std::fs::remove_dir_all(path).map_err(|err| {
        color_eyre::eyre::eyre!(
            "ffmpeg finished, but failed to delete PPM frame directory {}: {err}",
            path.display()
        )
    })?;
    println!("deleted PPM frame directory {}", path.display());
    return Ok(());
}

fn export_progress_bar(
    total: u32,
    label: &'static str,
) -> color_eyre::Result<ProgressBar> {
    let progress = ProgressBar::new(total as u64);
    progress.set_style(
        ProgressStyle::with_template(
            "{msg:>16} [{elapsed_precise}] [{wide_bar:.cyan/blue}] {pos}/{len} ({eta})",
        )?
        .progress_chars("#>-"),
    );
    progress.set_message(label);
    return Ok(progress);
}

fn validate_frame_dir(path: &Path) -> color_eyre::Result<()> {
    if path.as_os_str().is_empty() || path == Path::new("/") || path == Path::new(".") {
        return Err(color_eyre::eyre::eyre!(
            "refusing to use unsafe frame output directory: {}",
            path.display()
        ));
    }

    return Ok(());
}

fn encode_export_video(config: &ExportConfig) -> color_eyre::Result<()> {
    match config.format {
        ExportFormat::Mp4 => encode_mp4(config),
        ExportFormat::Gif => encode_gif(config),
    }
}

fn encode_mp4(config: &ExportConfig) -> color_eyre::Result<()> {
    let input_pattern = config.output_dir.join("frame_%06d.ppm");
    let total_frames = config.seconds * config.fps;
    let encode_progress = export_progress_bar(total_frames, "encoding video")?;
    let mut child = Command::new("ffmpeg")
        .arg("-y")
        .arg("-v")
        .arg("error")
        .arg("-nostats")
        .arg("-framerate")
        .arg(config.fps.to_string())
        .arg("-i")
        .arg(input_pattern)
        .arg("-pix_fmt")
        .arg("yuv420p")
        .arg("-progress")
        .arg("pipe:1")
        .arg(&config.video_path)
        .stdout(Stdio::piped())
        .spawn()?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| color_eyre::eyre::eyre!("failed to capture ffmpeg progress output"))?;
    let reader = BufReader::new(stdout);

    for line in reader.lines() {
        let line = line?;

        if let Some(frame) = line.strip_prefix("frame=") {
            if let Ok(frame) = frame.parse::<u64>() {
                encode_progress.set_position(frame.min(total_frames as u64));
            }
        }
    }

    let status = child.wait()?;

    if !status.success() {
        encode_progress.abandon_with_message("encoding failed");
        return Err(color_eyre::eyre::eyre!(
            "ffmpeg failed with status {status}; frames kept in {}",
            config.output_dir.display()
        ));
    }

    encode_progress.finish_with_message("encoded video");
    return Ok(());
}

fn encode_gif(config: &ExportConfig) -> color_eyre::Result<()> {
    let input_pattern = config.output_dir.join("frame_%06d.ppm");
    let palette_path = config.output_dir.join("palette.png");
    let palette_progress = ProgressBar::new_spinner();
    palette_progress.set_message("building palette");
    palette_progress.enable_steady_tick(Duration::from_millis(100));

    let palette_status = Command::new("ffmpeg")
        .arg("-y")
        .arg("-v")
        .arg("error")
        .arg("-nostats")
        .arg("-framerate")
        .arg(config.fps.to_string())
        .arg("-i")
        .arg(&input_pattern)
        .arg("-vf")
        .arg("palettegen")
        .arg(&palette_path)
        .status()?;

    if !palette_status.success() {
        palette_progress.abandon_with_message("palette failed");
        return Err(color_eyre::eyre::eyre!(
            "ffmpeg palette generation failed with status {palette_status}; frames kept in {}",
            config.output_dir.display()
        ));
    }

    palette_progress.finish_with_message("built palette");

    let total_frames = config.seconds * config.fps;
    let encode_progress = export_progress_bar(total_frames, "encoding gif")?;
    let mut child = Command::new("ffmpeg")
        .arg("-y")
        .arg("-v")
        .arg("error")
        .arg("-nostats")
        .arg("-framerate")
        .arg(config.fps.to_string())
        .arg("-i")
        .arg(&input_pattern)
        .arg("-i")
        .arg(&palette_path)
        .arg("-lavfi")
        .arg("paletteuse")
        .arg("-progress")
        .arg("pipe:1")
        .arg(&config.video_path)
        .stdout(Stdio::piped())
        .spawn()?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| color_eyre::eyre::eyre!("failed to capture ffmpeg progress output"))?;
    let reader = BufReader::new(stdout);

    for line in reader.lines() {
        let line = line?;

        if let Some(frame) = line.strip_prefix("frame=") {
            if let Ok(frame) = frame.parse::<u64>() {
                encode_progress.set_position(frame.min(total_frames as u64));
            }
        }
    }

    let status = child.wait()?;

    if !status.success() {
        encode_progress.abandon_with_message("gif encoding failed");
        return Err(color_eyre::eyre::eyre!(
            "ffmpeg GIF encoding failed with status {status}; frames kept in {}",
            config.output_dir.display()
        ));
    }

    encode_progress.finish_with_message("encoded gif");
    return Ok(());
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

fn draw_scene_overlay(
    frame_buffer: &mut FrameBuffer,
    caption: Option<&SceneCaption>,
) {
    if let Some(caption) = caption {
        let text = caption.text();
        let offset = caption.offset();
        let layout = caption.layout();
        let (screen_width, screen_height) = frame_buffer.braille_size();
        let max_width =
            (screen_width as f32 * layout.max_width_percent.clamp(0.1, 1.0)).round() as usize;
        let target_scale = ((layout.cell_height.max(0.25) * 4.0) / 7.0)
            .round()
            .max(1.0) as usize;
        let (lines, scale) = fit_caption_lines(text, target_scale, max_width, screen_height);
        let block_height = caption_block_height(lines.len(), scale);
        let offset_x = offset.x * 2;
        let offset_y =
            (screen_height as f32 * offset.y_height_percent.clamp(-1.0, 1.0)).round() as i32;
        let center_y = match caption.anchor() {
            CaptionAnchor::Top => block_height as i32 / 2 + 4,
            CaptionAnchor::Center => screen_height as i32 / 2,
            CaptionAnchor::Bottom => screen_height as i32 - block_height as i32 / 2 - 4,
        }
        .saturating_add(offset_y);
        let y = (center_y - block_height as i32 / 2)
            .clamp(0, (screen_height.saturating_sub(block_height)) as i32);

        let line_step = (7 * scale + scale.max(1)) as i32;
        for (line_index, line) in lines.iter().enumerate() {
            let (line_width, _) = FrameBuffer::text_size(line, scale);
            let x = ((screen_width as i32 - line_width as i32) / 2 + offset_x)
                .clamp(0, (screen_width.saturating_sub(line_width)) as i32);

            frame_buffer.draw_text(line, x, y + line_index as i32 * line_step, scale);
        }
    }
}

fn fit_caption_lines(
    text: &str,
    target_scale: usize,
    max_width: usize,
    screen_height: usize,
) -> (Vec<String>, usize) {
    for scale in (1..=target_scale.max(1)).rev() {
        let lines = wrap_caption_text(text, max_width, scale);
        let widest = lines
            .iter()
            .map(|line| FrameBuffer::text_size(line, scale).0)
            .max()
            .unwrap_or(0);

        if widest <= max_width && caption_block_height(lines.len(), scale) <= screen_height {
            return (lines, scale);
        }
    }

    return (vec![text.to_string()], 1);
}

fn wrap_caption_text(
    text: &str,
    max_width: usize,
    scale: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();

    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };

        if FrameBuffer::text_size(&candidate, scale).0 <= max_width || current.is_empty() {
            current = candidate;
            continue;
        }

        lines.push(current);
        current = word.to_string();
    }

    if !current.is_empty() {
        lines.push(current);
    }

    if lines.is_empty() {
        lines.push(String::new());
    }

    return lines;
}

fn caption_block_height(
    line_count: usize,
    scale: usize,
) -> usize {
    if line_count == 0 {
        return 0;
    }

    let line_height = 7 * scale;
    let line_gap = scale.max(1);
    return line_count * line_height + (line_count - 1) * line_gap;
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
