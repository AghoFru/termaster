//! `bench-predict`: replays a scripted human-like key trace against each engine variant,
//! headless, and reports latency, frame times, hit share, CPU, and memory.

use crate::geometry::FrameBuffer;
use crate::sim::metrics::{RunLog, Summary, summarize};
use crate::sim::plain::{PlainConfig, PlainLoop, run_plain};
use crate::sim::plan::PlanLimits;
use crate::sim::pool::ENGINE_CHANNEL_CAPACITY;
use crate::sim::present::SinkPresenter;
use crate::sim::render::{Renderer, SceneStatic};
use crate::sim::spec::{ModelKind, SpecConfig, SpecEngine};
use crate::sim::state::{FrameKey, WorldState};
use crate::sim::trace::{Oracle, TraceEvent, load_trace, replay};
use crate::sim::workload::{Workload, default_trace, workload};
use color_eyre::eyre::{WrapErr, eyre};
use serde::{Deserialize, Serialize};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

const RESULT_PREFIX: &str = "BENCH-RESULT ";
const TICK: Duration = Duration::from_millis(32);
const LOG_RECORDS: usize = 1 << 17;
const MAX_SECONDS: u64 = 600;
const DEFAULT_SCENES: &str = "snake,donut,magnolia,torus-field-large";
const DEFAULT_ARMS: &str =
    "plain-spin,plain,predict,perfect,forced-20,forced-40,forced-60,forced-80";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arm {
    PlainSpin,
    Plain,
    Predict,
    Perfect,
    Forced(u32),
}

impl Arm {
    fn parse(name: &str) -> color_eyre::Result<Self> {
        return match name {
            "plain-spin" => Ok(Arm::PlainSpin),
            "plain" => Ok(Arm::Plain),
            "predict" => Ok(Arm::Predict),
            "perfect" => Ok(Arm::Perfect),
            _ => {
                let percent: u32 = name
                    .strip_prefix("forced-")
                    .and_then(|p| p.parse().ok())
                    .filter(|p| *p <= 100)
                    .ok_or_else(|| eyre!("unknown arm {name:?}"))?;
                Ok(Arm::Forced(percent))
            }
        };
    }
}

#[derive(Clone, Debug)]
struct BenchArgs {
    seconds: u64,
    workers: usize,
    width: u16,
    height: u16,
    seed: u64,
    scenes: Vec<String>,
    arms: Vec<String>,
    mesh: String,
    trace: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ArmResult {
    pub scene: String,
    pub arm: String,
    pub seconds: u64,
    pub workers: usize,
    pub width: u16,
    pub height: u16,
    pub triangles: usize,
    pub points: usize,
    pub single_render_ms: f64,
    pub trace_events: usize,
    pub cpu_cores: f64,
    pub rss_start_mb: f64,
    pub rss_end_mb: f64,
    pub summary: Summary,
}

/// Entry point for `bench-predict`. With `--child` it runs one arm, otherwise all of them.
pub fn bench_main(args: &[String]) -> color_eyre::Result<()> {
    let parsed = parse_args(args)?;
    if args.iter().any(|arg| arg == "--child") {
        let result = run_child(&parsed)?;
        println!("{RESULT_PREFIX}{}", serde_json::to_string(&result)?);
        return Ok(());
    }
    let mut results = Vec::new();
    for scene in &parsed.scenes {
        for arm in &parsed.arms {
            eprintln!(
                "bench-predict: scene {scene}, arm {arm}, {} s",
                parsed.seconds
            );
            results.push(spawn_child(&parsed, scene, arm)?);
        }
    }
    print_table(&results);
    println!("\nJSON:");
    for result in &results {
        println!("{}", serde_json::to_string(result)?);
    }
    return Ok(());
}

fn flag<T: std::str::FromStr>(
    args: &[String],
    name: &str,
    default: T,
) -> color_eyre::Result<T> {
    let Some(index) = args.iter().position(|arg| arg == name) else {
        return Ok(default);
    };
    let value = args
        .get(index + 1)
        .ok_or_else(|| eyre!("{name} needs a value"))?;
    return value
        .parse()
        .map_err(|_| eyre!("invalid value for {name}: {value:?}"));
}

fn parse_args(args: &[String]) -> color_eyre::Result<BenchArgs> {
    let list = |text: String| text.split(',').map(str::to_string).collect::<Vec<_>>();
    let parsed = BenchArgs {
        seconds: flag(args, "--seconds", 20u64)?,
        workers: flag(args, "--workers", 6usize)?,
        width: flag(args, "--width", 200u16)?,
        height: flag(args, "--height", 56u16)?,
        seed: flag(args, "--seed", 1u64)?,
        scenes: list(flag(args, "--scenes", DEFAULT_SCENES.to_string())?),
        arms: list(flag(args, "--arms", DEFAULT_ARMS.to_string())?),
        mesh: flag(args, "--mesh", "assets/magnolia.obj".to_string())?,
        trace: args
            .iter()
            .position(|arg| arg == "--trace")
            .and_then(|i| args.get(i + 1).cloned()),
    };
    if !(1..=MAX_SECONDS).contains(&parsed.seconds) {
        return Err(eyre!("--seconds must be 1 to {MAX_SECONDS}"));
    }
    if parsed.width == 0 || parsed.height == 0 {
        return Err(eyre!("--width and --height must be positive"));
    }
    for arm in &parsed.arms {
        Arm::parse(arm)?;
    }
    return Ok(parsed);
}

fn spawn_child(
    args: &BenchArgs,
    scene: &str,
    arm: &str,
) -> color_eyre::Result<ArmResult> {
    let exe = std::env::current_exe()?;
    let output = Command::new(exe)
        .arg("bench-predict")
        .arg("--child")
        .args(["--scenes", scene, "--arms", arm, "--mesh", &args.mesh])
        .args(["--seconds", &args.seconds.to_string()])
        .args(["--workers", &args.workers.to_string()])
        .args(["--width", &args.width.to_string()])
        .args(["--height", &args.height.to_string()])
        .args(["--seed", &args.seed.to_string()])
        .args(args.trace.iter().flat_map(|t| ["--trace", t.as_str()]))
        .output()
        .wrap_err("start bench child")?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        return Err(eyre!(
            "bench child failed for {scene}/{arm}: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let line = stdout
        .lines()
        .find_map(|line| line.strip_prefix(RESULT_PREFIX))
        .ok_or_else(|| eyre!("bench child for {scene}/{arm} printed no result"))?;
    return Ok(serde_json::from_str(line)?);
}

fn run_child(args: &BenchArgs) -> color_eyre::Result<ArmResult> {
    let scene_name = args.scenes.first().ok_or_else(|| eyre!("no scene"))?;
    let arm_name = args.arms.first().ok_or_else(|| eyre!("no arm"))?;
    let arm = Arm::parse(arm_name)?;
    let loaded = workload(scene_name, &args.mesh)?;
    let scene = SceneStatic::from_scene_file(&loaded.scene)?;
    let single_render_ms = single_render_ms(&scene, &loaded, args.width, args.height);
    let trace = bench_trace(args, &loaded)?;

    let rss_start_mb = resident_mb()?;
    let cpu_start = cpu_time();
    let wall_start = Instant::now();
    let log = run_arm(&scene, &loaded, arm, &trace, args)?;
    let cpu_cores = (cpu_time() - cpu_start).as_secs_f64() / wall_start.elapsed().as_secs_f64();
    let rss_end_mb = resident_mb()?;

    return Ok(ArmResult {
        scene: scene_name.clone(),
        arm: arm_name.clone(),
        seconds: args.seconds,
        workers: args.workers,
        width: args.width,
        height: args.height,
        triangles: scene.triangle_count(),
        points: scene.point_count(),
        single_render_ms,
        trace_events: trace.len(),
        cpu_cores,
        rss_start_mb,
        rss_end_mb,
        summary: summarize(&log),
    });
}

/// The trace file from `--trace`, or the workload's default trace.
pub fn bench_trace_for(
    trace_path: Option<&str>,
    loaded: &Workload,
    seed: u64,
    seconds: u64,
) -> color_eyre::Result<Vec<TraceEvent>> {
    if let Some(path) = trace_path {
        return load_trace(std::path::Path::new(path));
    }
    return Ok(default_trace(
        loaded,
        seed,
        Duration::from_secs(seconds),
        TICK,
    ));
}

fn bench_trace(
    args: &BenchArgs,
    loaded: &Workload,
) -> color_eyre::Result<Vec<TraceEvent>> {
    return bench_trace_for(args.trace.as_deref(), loaded, args.seed, args.seconds);
}

fn run_arm(
    scene: &Arc<SceneStatic>,
    loaded: &Workload,
    arm: Arm,
    trace: &[TraceEvent],
    args: &BenchArgs,
) -> color_eyre::Result<RunLog> {
    let (tx, rx) = sync_channel(ENGINE_CHANNEL_CAPACITY);
    let stop = AtomicBool::new(false);
    let presenter = SinkPresenter::new(args.width, args.height);
    let start = Instant::now() + Duration::from_millis(100);
    let length = Duration::from_secs(args.seconds);
    let oracle = Arc::new(Oracle::from_trace(trace, TICK));

    let log = std::thread::scope(|scope| -> color_eyre::Result<RunLog> {
        let driver = scope.spawn(|| {
            replay(trace, start, &tx, &stop);
            let end = start + length;
            std::thread::sleep(end.saturating_duration_since(Instant::now()));
            stop.store(true, Ordering::Relaxed);
        });
        let (log, _) = match arm {
            Arm::PlainSpin | Arm::Plain => {
                let render_loop = match arm {
                    Arm::PlainSpin => PlainLoop::Spin,
                    _ => PlainLoop::OnChange,
                };
                let config = PlainConfig {
                    tick: TICK,
                    render_loop,
                    start,
                    log_records: LOG_RECORDS,
                    initial: loaded.initial,
                };
                run_plain(scene.clone(), presenter, rx, config, &stop)?
            }
            Arm::Predict | Arm::Perfect | Arm::Forced(_) => {
                let model = match arm {
                    Arm::Predict => ModelKind::Predictor,
                    Arm::Perfect => ModelKind::Oracle(oracle),
                    Arm::Forced(percent) => ModelKind::Forced {
                        oracle,
                        keep_permille: percent * 10,
                        seed: args.seed,
                    },
                    _ => unreachable!("plain arms are handled above"),
                };
                let config = spec_config(args.workers, model, start, loaded.initial);
                let engine = SpecEngine::new(scene.clone(), presenter, rx, tx.clone(), config);
                engine.run(&stop)?
            }
        };
        driver
            .join()
            .map_err(|_| eyre!("bench driver thread panicked"))?;
        return Ok(log);
    })?;
    return Ok(log);
}

pub fn spec_config(
    workers: usize,
    model: ModelKind,
    start: Instant,
    initial: WorldState,
) -> SpecConfig {
    return SpecConfig {
        workers,
        cache_frames: 48,
        tick: TICK,
        limits: PlanLimits {
            windows: 4,
            beam: 12,
            min_prob: 0.01,
        },
        model,
        hud: false,
        start,
        log_records: LOG_RECORDS,
        initial,
    };
}

/// Median time of one frame on one core: the workload size of the scene.
fn single_render_ms(
    scene: &Arc<SceneStatic>,
    loaded: &Workload,
    width: u16,
    height: u16,
) -> f64 {
    let mut renderer = Renderer::new(scene.clone());
    let mut frame = FrameBuffer::new();
    let never = AtomicBool::new(false);
    let mut times: Vec<f64> = (0..21u64)
        .map(|tick| {
            let key = FrameKey {
                state: (0..tick * 7).fold(loaded.initial, |state, _| state.tick()),
                width,
                height,
            };
            let started = Instant::now();
            renderer.render(&key, &mut frame, &never);
            started.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    return times[times.len() / 2];
}

fn cpu_time() -> Duration {
    // SAFETY: getrusage writes into the zeroed struct we pass and reads nothing else.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    let as_duration = |tv: libc::timeval| {
        Duration::from_secs(tv.tv_sec as u64) + Duration::from_micros(tv.tv_usec as u64)
    };
    return as_duration(usage.ru_utime) + as_duration(usage.ru_stime);
}

/// Current resident memory of this process, read with `ps` so it works on macOS and Linux.
fn resident_mb() -> color_eyre::Result<f64> {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .wrap_err("run ps for resident memory")?;
    let kib: f64 = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .map_err(|_| eyre!("ps printed no resident size"))?;
    return Ok(kib / 1024.0);
}

fn print_table(results: &[ArmResult]) {
    println!(
        "\n| scene | arm | input-to-frame p50 / p95 / p99 ms | frame p99 / max ms | \
         hit share (presses) | CPU cores | RSS MB |"
    );
    println!("|---|---|---|---|---|---|---|");
    for r in results {
        let s = &r.summary;
        let changing = s.key_presses - s.noop_presses;
        let hit = if r.arm.starts_with("plain") || changing == 0 {
            "n/a".to_string()
        } else {
            format!("{:.0}%", 100.0 * s.hits as f64 / changing as f64)
        };
        println!(
            "| {} | {} | {:.1} / {:.1} / {:.1} | {:.1} / {:.1} | {} | {:.2} | {:.0} |",
            r.scene,
            r.arm,
            s.input_latency.p50_ms,
            s.input_latency.p95_ms,
            s.input_latency.p99_ms,
            s.frame_interval.p99_ms,
            s.frame_interval.max_ms,
            hit,
            r.cpu_cores,
            r.rss_end_mb,
        );
    }
    for r in results.iter().take(1) {
        println!(
            "\nworkload: {}x{} cells, {} s trace with {} key events, tick {} ms, {} workers",
            r.width,
            r.height,
            r.seconds,
            r.trace_events,
            TICK.as_millis(),
            r.workers
        );
    }
    let mut seen = Vec::new();
    for r in results {
        if !seen.contains(&&r.scene) {
            seen.push(&r.scene);
            println!(
                "scene {}: {} triangles, {} points, one frame on one core {:.2} ms",
                r.scene, r.triangles, r.points, r.single_render_ms
            );
        }
    }
}
