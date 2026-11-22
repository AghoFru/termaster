use crate::geometry::FrameBuffer;
use crate::sim::render::{Renderer, SceneStatic};
use crate::sim::state::{FrameKey, WorldState};
use crate::sim::trace::TraceEvent;
use crate::sim::workload::Workload;
use indicatif::{ProgressBar, ProgressStyle};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Engine tick, used to place trace inputs on export frames.
const EXPORT_TICK: Duration = Duration::from_millis(32);

pub struct ExportConfig {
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
    pub fn from_args(args: &[String]) -> color_eyre::Result<Self> {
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

impl ExportConfig {
    pub fn seconds(&self) -> u64 {
        return self.seconds as u64;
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

/// Renders `seconds * fps` frames through the normal engine renderer, one engine tick per
/// frame. The inputs of `trace` apply at their times, so a game export shows real play.
pub fn export_frames(
    workload: &Workload,
    trace: &[TraceEvent],
    config: ExportConfig,
) -> color_eyre::Result<()> {
    validate_frame_dir(&config.output_dir)?;
    std::fs::create_dir_all(&config.output_dir)?;

    let scene = SceneStatic::from_scene_file(&workload.scene)?;
    let total_frames = config.seconds * config.fps;
    let states = export_states(workload.initial, trace, total_frames as usize);
    let render_progress = export_progress_bar(total_frames, "rendering frames")?;
    let render_threads = config.render_threads.min(total_frames.max(1) as usize);

    println!("rendering {total_frames} frames with {render_threads} thread(s)");
    render_export_frame_chunks(&scene, &states, &config, render_threads, &render_progress)?;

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

/// The state of each frame: frame `i` shows tick `i + 1`, as the old export loop did.
fn export_states(
    initial: WorldState,
    trace: &[TraceEvent],
    frames: usize,
) -> Vec<WorldState> {
    let mut states = Vec::with_capacity(frames);
    let mut state = initial;
    let mut next = 0;
    for frame in 0..frames {
        let tick_at = EXPORT_TICK * (frame as u32 + 1);
        while next < trace.len() && trace[next].offset < tick_at {
            state = state.apply(trace[next].action);
            next += 1;
        }
        state = state.tick();
        states.push(state);
    }
    return states;
}

fn render_export_frame_chunks(
    scene: &Arc<SceneStatic>,
    states: &[WorldState],
    config: &ExportConfig,
    render_threads: usize,
    render_progress: &ProgressBar,
) -> color_eyre::Result<()> {
    let total = states.len();
    std::thread::scope(|scope| -> color_eyre::Result<()> {
        let mut handles = Vec::with_capacity(render_threads);

        for thread_index in 0..render_threads {
            let start = thread_index * total / render_threads;
            let end = (thread_index + 1) * total / render_threads;
            let progress = render_progress.clone();
            let scene = scene.clone();

            handles.push(scope.spawn(move || {
                render_export_frame_range(scene, &states[start..end], start, config, &progress)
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
    scene: Arc<SceneStatic>,
    states: &[WorldState],
    first_frame: usize,
    config: &ExportConfig,
    render_progress: &ProgressBar,
) -> color_eyre::Result<()> {
    let mut renderer = Renderer::new(scene);
    let mut frame_buffer = FrameBuffer::new();
    let never_cancel = AtomicBool::new(false);

    for (offset, state) in states.iter().enumerate() {
        let key = FrameKey {
            state: *state,
            width: config.width,
            height: config.height,
        };
        renderer.render(&key, &mut frame_buffer, &never_cancel);
        let frame = first_frame + offset;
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

    track_ffmpeg_progress(&mut child, &encode_progress, total_frames)?;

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

    track_ffmpeg_progress(&mut child, &encode_progress, total_frames)?;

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

fn track_ffmpeg_progress(
    child: &mut std::process::Child,
    encode_progress: &ProgressBar,
    total_frames: u32,
) -> color_eyre::Result<()> {
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| color_eyre::eyre::eyre!("failed to capture ffmpeg progress output"))?;
    let reader = BufReader::new(stdout);

    for line in reader.lines() {
        let line = line?;

        if let Some(frame) = line.strip_prefix("frame=")
            && let Ok(frame) = frame.parse::<u64>()
        {
            encode_progress.set_position(frame.min(total_frames as u64));
        }
    }

    return Ok(());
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
