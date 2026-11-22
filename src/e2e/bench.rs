//! `bench-e2e`: runs the real app in a pseudo-terminal with Alacritty's emulator core, types
//! the trace as key bytes, and measures key to ready, flushed, and drawn frame.

use crate::e2e::join::{EndToEnd, join};
use crate::e2e::term::{TermRun, run_in_terminal};
use crate::sim::bench::bench_trace_for;
use crate::sim::clock::mono_ns;
use crate::sim::metrics::RunLogJson;
use crate::sim::state::Action;
use crate::sim::trace::{TraceEvent, save_trace};
use crate::sim::workload::workload;
use color_eyre::eyre::{WrapErr, eyre};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const DEFAULT_SCENES: &str = "snake,torus-field-large";
const DEFAULT_ARMS: &str = "plain,predict,perfect,forced-20,forced-40,forced-60,forced-80";
/// Time for the app to start and build its scene before tick 0.
const START_LEAD: Duration = Duration::from_secs(3);
const MAX_SECONDS: u64 = 600;

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct E2eResult {
    pub scene: String,
    pub arm: String,
    pub seconds: u64,
    pub width: u16,
    pub height: u16,
    pub result: EndToEnd,
}

struct Args {
    scenes: Vec<String>,
    arms: Vec<String>,
    seconds: u64,
    workers: usize,
    width: u16,
    height: u16,
    seed: u64,
    out: PathBuf,
}

/// The key bytes a terminal sends for an action, for the workload's key map.
pub fn key_bytes(
    action: Action,
    game: bool,
) -> &'static [u8] {
    return match action {
        Action::TurnLeft | Action::YawLeft => b"\x1b[D",
        Action::TurnRight | Action::YawRight => b"\x1b[C",
        Action::PitchUp => b"\x1b[A",
        Action::PitchDown => b"\x1b[B",
        Action::DollyIn => b"w",
        Action::DollyOut => b"s",
        Action::PanLeft if !game => b"a",
        Action::PanRight if !game => b"d",
        Action::PanLeft | Action::PanRight => b"",
        Action::TogglePause => b" ",
    };
}

pub fn bench_e2e_main(args: &[String]) -> color_eyre::Result<()> {
    let args = parse(args)?;
    std::fs::create_dir_all(&args.out)?;
    let mut results = Vec::new();
    for scene in &args.scenes {
        for arm in &args.arms {
            eprintln!("bench-e2e: scene {scene}, arm {arm}, {} s", args.seconds);
            results.push(run_arm(&args, scene, arm)?);
        }
    }
    print_table(&results);
    let path = args.out.join("results.jsonl");
    let lines: Vec<String> = results
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<_, _>>()?;
    std::fs::write(&path, lines.join("\n") + "\n")?;
    println!("\nresults: {}", path.display());
    return Ok(());
}

fn parse(args: &[String]) -> color_eyre::Result<Args> {
    let value = |flag: &str| {
        args.iter()
            .position(|arg| arg == flag)
            .and_then(|i| args.get(i + 1).cloned())
    };
    let number = |flag: &str, default: u64| -> color_eyre::Result<u64> {
        value(flag).map_or(Ok(default), |v| {
            v.parse().map_err(|_| eyre!("bad {flag} {v:?}"))
        })
    };
    let list = |flag: &str, default: &str| -> Vec<String> {
        value(flag)
            .unwrap_or_else(|| default.to_string())
            .split(',')
            .map(str::to_string)
            .collect()
    };
    let seconds = number("--seconds", 20)?;
    if !(1..=MAX_SECONDS).contains(&seconds) {
        return Err(eyre!("--seconds must be 1 to {MAX_SECONDS}"));
    }
    return Ok(Args {
        scenes: list("--scenes", DEFAULT_SCENES),
        arms: list("--arms", DEFAULT_ARMS),
        seconds,
        workers: number("--workers", 6)? as usize,
        width: number("--width", 200)? as u16,
        height: number("--height", 56)? as u16,
        seed: number("--seed", 1)?,
        out: PathBuf::from(value("--out").unwrap_or_else(|| "e2e-out".to_string())),
    });
}

/// App flags for an arm: the plain engine or a speculative model.
pub fn arm_flags(arm: &str) -> color_eyre::Result<Vec<String>> {
    let flags: Vec<&str> = match arm {
        "plain" => vec!["--no-predict", "--plain-loop", "on-change"],
        "plain-spin" => vec!["--no-predict"],
        "predict" => vec!["--model", "predict"],
        "perfect" => vec!["--model", "perfect"],
        _ if arm.starts_with("forced-") => vec!["--model", arm],
        _ => return Err(eyre!("unknown arm {arm:?}")),
    };
    return Ok(flags.into_iter().map(str::to_string).collect());
}

fn run_arm(
    args: &Args,
    scene: &str,
    arm: &str,
) -> color_eyre::Result<E2eResult> {
    let dir = args.out.join(format!("{scene}-{arm}"));
    std::fs::create_dir_all(&dir)?;
    let loaded = workload(scene, "assets/magnolia.obj")?;
    let trace = bench_trace_for(None, &loaded, args.seed, args.seconds)?;
    let trace_path = dir.join("trace.json");
    save_trace(&trace_path, &trace)?;
    let log_path = dir.join("app-log.json");
    let _ = std::fs::remove_file(&log_path);

    let start_ns = mono_ns() + START_LEAD.as_nanos() as u64;
    let app_seconds = START_LEAD.as_secs() + args.seconds + 1;
    let mut app_args = vec![
        "--scene".to_string(),
        scene.to_string(),
        "--frame-id".to_string(),
        "--seconds".to_string(),
        app_seconds.to_string(),
        "--start-ns".to_string(),
        start_ns.to_string(),
        "--workers".to_string(),
        args.workers.to_string(),
    ];
    app_args.extend(path_flag("--log-json", &log_path)?);
    app_args.extend(path_flag("--trace", &trace_path)?);
    app_args.extend(arm_flags(arm)?);

    let run = TermRun {
        program: std::env::current_exe()?.to_string_lossy().into_owned(),
        args: app_args,
        cwd: std::env::current_dir()?,
        env: HashMap::from([("TERM".to_string(), "xterm-256color".to_string())]),
        columns: args.width,
        lines: args.height,
        start_ns,
        keys: typed_keys(&trace, loaded.is_game),
        end_ns: start_ns + Duration::from_secs(args.seconds + 1).as_nanos() as u64,
    };
    let observation = run_in_terminal(&run)?;
    std::fs::write(
        dir.join("screen.json"),
        serde_json::to_string(&observation)?,
    )?;
    let log: RunLogJson = serde_json::from_str(
        &std::fs::read_to_string(&log_path).wrap_err("read the app run log")?,
    )?;
    let result = join(&observation, &log, args.seconds as f64)?;
    return Ok(E2eResult {
        scene: scene.to_string(),
        arm: arm.to_string(),
        seconds: args.seconds,
        width: args.width,
        height: args.height,
        result,
    });
}

fn path_flag(
    flag: &str,
    path: &Path,
) -> color_eyre::Result<[String; 2]> {
    let absolute = std::path::absolute(path)?;
    return Ok([flag.to_string(), absolute.to_string_lossy().into_owned()]);
}

/// Keys the harness types. Actions with no key on this workload are left out of the trace.
pub fn typed_keys(
    trace: &[TraceEvent],
    game: bool,
) -> Vec<(Duration, Vec<u8>)> {
    return trace
        .iter()
        .map(|event| (event.offset, key_bytes(event.action, game).to_vec()))
        .filter(|(_, bytes)| !bytes.is_empty())
        .collect();
}

fn print_table(results: &[E2eResult]) {
    println!(
        "\n| scene | arm | ready p50 / p95 / p99 ms | flushed p50 / p95 / p99 ms | \
         drawn p50 / p95 / p99 ms | hit share | output KB/s |"
    );
    println!("|---|---|---|---|---|---|---|");
    for r in results {
        let e = &r.result;
        let changing = e.keys - e.noop_keys;
        let hit = if r.arm.starts_with("plain") || changing == 0 {
            "n/a".to_string()
        } else {
            format!("{:.0}%", 100.0 * e.hits as f64 / changing as f64)
        };
        let p = |q: &crate::sim::metrics::Percentiles| {
            format!("{:.1} / {:.1} / {:.1}", q.p50_ms, q.p95_ms, q.p99_ms)
        };
        println!(
            "| {} | {} | {} | {} | {} | {} | {:.0} |",
            r.scene,
            r.arm,
            p(&e.ready),
            p(&e.flushed),
            p(&e.drawn),
            hit,
            e.bytes_per_second / 1024.0
        );
    }
}
