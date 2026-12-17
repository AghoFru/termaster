//! `bench-remote`: key to drawn frame over a delayed link, plain SSH against the
//! speculative client. Delay comes from `tc netem` on the loopback device when
//! `--netem-dev` is set (run inside a network namespace), or from nothing for a local test.

use crate::e2e::bench::typed_keys;
use crate::e2e::join::{EndToEnd, join};
use crate::e2e::term::{TermRun, run_in_terminal};
use crate::remote::client::ClientStats;
use crate::sim::bench::bench_trace_for;
use crate::sim::clock::mono_ns;
use crate::sim::metrics::RunLogJson;
use crate::sim::trace::save_trace;
use crate::sim::workload::workload;
use color_eyre::eyre::{WrapErr, eyre};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const MAX_SECONDS: u64 = 600;

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct RemoteResult {
    pub scene: String,
    pub arm: String,
    /// Link condition: `clean` (constant delay) or `jitter-loss`.
    #[serde(default = "clean_condition")]
    pub condition: String,
    pub rtt_ms: u64,
    pub measured_rtt_ms: Option<f64>,
    pub seconds: u64,
    pub result: EndToEnd,
    /// Payload bytes from the host per second: terminal output for plain SSH, protocol
    /// messages for the client. Before SSH encryption.
    pub link_kb_per_s: f64,
    pub client: Option<ClientStats>,
}

fn clean_condition() -> String {
    return "clean".to_string();
}

/// A netem link condition on top of the delay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkCondition {
    /// Constant delay, no jitter, no loss.
    Clean,
    /// 5 ms normal jitter and 1% packet loss per direction. Jitter in netem also reorders
    /// some packets, which TCP has to repair, as on a real lossy link.
    JitterLoss,
}

impl LinkCondition {
    fn parse(name: &str) -> color_eyre::Result<Self> {
        return match name {
            "clean" => Ok(Self::Clean),
            "jitter-loss" => Ok(Self::JitterLoss),
            _ => Err(eyre!(
                "unknown condition {name:?}; use clean or jitter-loss"
            )),
        };
    }

    fn name(self) -> &'static str {
        return match self {
            Self::Clean => "clean",
            Self::JitterLoss => "jitter-loss",
        };
    }
}

struct Args {
    conditions: Vec<LinkCondition>,
    rtts: Vec<u64>,
    seconds: u64,
    scenes: Vec<String>,
    arms: Vec<String>,
    ssh: Vec<String>,
    remote_bin: String,
    remote_dir: PathBuf,
    netem_dev: Option<String>,
    /// TCP window in KiB for the local pipe: one round trip carries this much, so the pipe
    /// rate is the window over the round trip, as on a real SSH connection.
    window_kib: Option<u64>,
    out: PathBuf,
    width: u16,
    height: u16,
    workers: usize,
    seed: u64,
}

pub fn bench_remote_main(args: &[String]) -> color_eyre::Result<()> {
    let args = parse(args)?;
    std::fs::create_dir_all(&args.out)?;
    let mut results = Vec::new();
    for &condition in &args.conditions {
        for &rtt in &args.rtts {
            if let Some(dev) = &args.netem_dev {
                set_link(dev, rtt, condition)?;
            }
            for scene in &args.scenes {
                for arm in &args.arms {
                    let name = condition.name();
                    eprintln!("bench-remote: {name}, rtt {rtt} ms, scene {scene}, arm {arm}");
                    results.push(run_arm(&args, condition, rtt, scene, arm)?);
                }
            }
        }
    }
    print_table(&results);
    let lines: Vec<String> = results
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<_, _>>()?;
    let path = args.out.join("results.jsonl");
    std::fs::write(&path, lines.join("\n") + "\n")?;
    println!("\nresults: {}", path.display());
    return Ok(());
}

fn parse(args: &[String]) -> color_eyre::Result<Args> {
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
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
    let conditions = list("--conditions", "clean")
        .iter()
        .map(|name| LinkCondition::parse(name))
        .collect::<color_eyre::Result<Vec<_>>>()?;
    let rtts = list("--rtts", "50,100,250")
        .iter()
        .map(|v| v.parse().map_err(|_| eyre!("bad rtt {v:?}")))
        .collect::<color_eyre::Result<Vec<u64>>>()?;
    let seconds = number("--seconds", 20)?;
    if !(1..=MAX_SECONDS).contains(&seconds) || rtts.iter().any(|&r| r > 2000) {
        return Err(eyre!(
            "--seconds must be 1 to {MAX_SECONDS}, rtts at most 2000 ms"
        ));
    }
    return Ok(Args {
        conditions,
        rtts,
        seconds,
        scenes: list("--scenes", "snake"),
        arms: list("--arms", "plain-ssh,client"),
        ssh: value("--ssh")
            .map(|s| s.split_whitespace().map(str::to_string).collect())
            .unwrap_or_default(),
        remote_bin: value("--remote-bin").ok_or_else(|| eyre!("--remote-bin is required"))?,
        remote_dir: PathBuf::from(value("--remote-dir").unwrap_or_else(|| ".".to_string())),
        netem_dev: value("--netem-dev"),
        window_kib: value("--window-kib")
            .map(|v| v.parse().map_err(|_| eyre!("bad --window-kib {v:?}")))
            .transpose()?,
        out: PathBuf::from(value("--out").unwrap_or_else(|| "remote-out".to_string())),
        width: number("--width", 200)? as u16,
        height: number("--height", 56)? as u16,
        workers: number("--workers", 6)? as usize,
        seed: number("--seed", 1)?,
    });
}

/// Sets a one-way delay of half the round trip on `dev`, so a loopback round trip is `rtt`.
/// Each packet passes the loopback device once, so jitter and loss apply once per packet.
fn set_link(
    dev: &str,
    rtt_ms: u64,
    condition: LinkCondition,
) -> color_eyre::Result<()> {
    let one_way = format!("{}us", rtt_ms * 500);
    let mut netem = vec![
        "qdisc", "replace", "dev", dev, "root", "netem", "delay", &one_way,
    ];
    if condition == LinkCondition::JitterLoss {
        netem.extend(["5ms", "distribution", "normal", "loss", "1%"]);
    }
    let status = Command::new("tc")
        .args(&netem)
        .status()
        .wrap_err("run tc")?;
    if !status.success() {
        return Err(eyre!("tc netem failed with {status}"));
    }
    return Ok(());
}

/// The program and arguments that run `remote` on the host: over ssh, or locally by `sh`
/// behind an app-layer delay of half the round trip each way.
/// The pipe rate in KiB/s for a TCP window of `window_kib` over `rtt_ms`, or none.
fn pipe_kbps(
    window_kib: Option<u64>,
    rtt_ms: u64,
) -> Option<u64> {
    return window_kib
        .filter(|_| rtt_ms > 0)
        .map(|kib| kib * 1000 / rtt_ms);
}

fn transport(
    args: &Args,
    remote: &str,
    tty: bool,
    rtt: u64,
) -> Vec<String> {
    if args.ssh.is_empty() {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "termaster".to_string());
        // The plain app needs a tty, and a pipe would fail its raw mode, so its delay runs
        // on a pty. The client's own pipes need no tty.
        let pty = if tty {
            vec!["--pty".to_string()]
        } else {
            Vec::new()
        };
        let mut command = vec![exe, "delay-pipe".to_string()];
        command.extend(pty);
        if let Some(kbps) = pipe_kbps(args.window_kib, rtt) {
            command.extend(["--kbps".to_string(), kbps.to_string()]);
        }
        command.extend([
            "--ms".to_string(),
            (rtt / 2).to_string(),
            "--".to_string(),
            "sh".to_string(),
            "-c".to_string(),
            remote.to_string(),
        ]);
        return command;
    }
    let mut command = args.ssh.clone();
    if tty {
        command.push("-tt".to_string());
    }
    command.push(remote.to_string());
    return command;
}

fn run_arm(
    args: &Args,
    condition: LinkCondition,
    rtt: u64,
    scene: &str,
    arm: &str,
) -> color_eyre::Result<RemoteResult> {
    let tag = format!("{}-rtt{rtt}-{scene}-{arm}", condition.name());
    let loaded = workload(scene, "assets/magnolia.obj")?;
    let trace = bench_trace_for(None, &loaded, args.seed, args.seconds)?;
    let remote_trace = args.remote_dir.join(format!("{tag}-trace.json"));
    save_trace(&remote_trace, &trace)?;
    // SSH needs several round trips to connect, so the lead grows with the delay.
    // With loss, a lost handshake packet costs a retransmit timeout, so allow more time.
    let lead = Duration::from_secs(4) + Duration::from_millis(20 * rtt);
    let start_ns = mono_ns() + lead.as_nanos() as u64;
    let app_seconds = lead.as_secs() + 1 + args.seconds + 1;
    let local_log = args.out.join(format!("{tag}-log.json"));
    let stats_path = args.out.join(format!("{tag}-stats.json"));

    let paths = ArmPaths {
        tag: &tag,
        remote_trace: &remote_trace,
        local_log: &local_log,
        stats: &stats_path,
    };
    let command = arm_command(args, arm, scene, rtt, start_ns, app_seconds, &paths)?;
    let run = TermRun {
        program: command[0].clone(),
        args: command[1..].to_vec(),
        cwd: std::env::current_dir()?,
        env: HashMap::from([("TERM".to_string(), "xterm-256color".to_string())]),
        columns: args.width,
        lines: args.height,
        start_ns,
        keys: typed_keys(&trace, loaded.is_game),
        end_ns: start_ns + Duration::from_secs(args.seconds + 2).as_nanos() as u64,
    };
    let observation = run_in_terminal(&run)?;
    let log_path = if arm == "plain-ssh" {
        args.remote_dir.join(format!("{tag}-log.json"))
    } else {
        local_log
    };
    let log: RunLogJson = serde_json::from_str(
        &std::fs::read_to_string(&log_path)
            .wrap_err_with(|| format!("read run log {}", log_path.display()))?,
    )?;
    let result = join(&observation, &log, args.seconds as f64)?;
    let client: Option<ClientStats> = match std::fs::read_to_string(&stats_path) {
        Ok(text) if arm != "plain-ssh" => Some(serde_json::from_str(&text)?),
        _ => None,
    };
    let link_bytes = match &client {
        Some(stats) => stats.bytes_received as f64,
        None => observation.bytes_read as f64,
    };
    return Ok(RemoteResult {
        scene: scene.to_string(),
        arm: arm.to_string(),
        condition: condition.name().to_string(),
        rtt_ms: rtt,
        measured_rtt_ms: client.as_ref().map(|c| c.rtt_ms),
        seconds: args.seconds,
        link_kb_per_s: link_bytes / args.seconds as f64 / 1024.0,
        result,
        client,
    });
}

struct ArmPaths<'a> {
    tag: &'a str,
    remote_trace: &'a Path,
    local_log: &'a Path,
    stats: &'a Path,
}

/// The command the harness runs in its terminal for one arm.
fn arm_command(
    args: &Args,
    arm: &str,
    scene: &str,
    rtt: u64,
    start_ns: u64,
    app_seconds: u64,
    paths: &ArmPaths,
) -> color_eyre::Result<Vec<String>> {
    let dir = args.remote_dir.display();
    let tag = paths.tag;
    if arm == "plain-ssh" {
        let remote = format!(
            "cd {dir} && exec {} --scene {scene} --frame-id --no-predict --plain-loop \
             on-change --seconds {app_seconds} --start-ns {start_ns} --log-json {dir}/{tag}-log.json",
            args.remote_bin
        );
        return Ok(transport(args, &remote, true, rtt));
    }
    if !matches!(arm, "client" | "client-perfect" | "client-nospec") {
        return Err(eyre!("unknown arm {arm:?}"));
    }
    let model = if arm == "client-perfect" {
        format!("perfect:{}", paths.remote_trace.display())
    } else {
        "predict".to_string()
    };
    // A tty makes OpenSSH set TCP_NODELAY. Raw mode keeps the bytes unchanged.
    let speculate = if arm == "client-nospec" {
        " --no-speculate"
    } else {
        ""
    };
    let remote = format!(
        "if [ -t 0 ]; then stty raw -echo; fi; cd {dir} && exec {} serve --workers {}{speculate}",
        args.remote_bin, args.workers
    );
    let frames = paths.local_log.with_file_name(format!("{tag}-frames"));
    std::fs::create_dir_all(&frames)?;
    let mut command = vec![std::env::current_exe()?.to_string_lossy().into_owned()];
    for part in [
        "client",
        "--scene",
        scene,
        "--frame-id",
        "--host-model",
        &model,
    ] {
        command.push(part.to_string());
    }
    command.extend(["--seconds".to_string(), (args.seconds + 1).to_string()]);
    command.extend(["--start-ns".to_string(), start_ns.to_string()]);
    command.extend(path_pair("--log-json", paths.local_log)?);
    command.extend(path_pair("--stats-json", paths.stats)?);
    command.extend(path_pair("--frames-dir", &frames)?);
    command.push("--".to_string());
    command.extend(transport(args, &remote, !args.ssh.is_empty(), rtt));
    return Ok(command);
}

fn path_pair(
    flag: &str,
    path: &Path,
) -> color_eyre::Result<[String; 2]> {
    let absolute = std::path::absolute(path)?;
    return Ok([flag.to_string(), absolute.to_string_lossy().into_owned()]);
}

fn print_table(results: &[RemoteResult]) {
    println!(
        "\n| link | RTT ms | scene | arm | key to drawn p50 / p95 / p99 ms | hit share | \
         link KB/s | wrong frames | desyncs |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    for r in results {
        let e = &r.result;
        let changing = e.keys - e.noop_keys;
        let (hit, wrong, desync) = match &r.client {
            Some(c) if changing > 0 => (
                format!("{:.0}%", 100.0 * e.hits as f64 / changing as f64),
                format!("{} of {} checked", c.wrong_frames, c.verified),
                c.desyncs.to_string(),
            ),
            _ => ("n/a".to_string(), "n/a".to_string(), "n/a".to_string()),
        };
        println!(
            "| {} | {} | {} | {} | {:.1} / {:.1} / {:.1} | {} | {:.0} | {} | {} |",
            r.condition,
            r.rtt_ms,
            r.scene,
            r.arm,
            e.drawn.p50_ms,
            e.drawn.p95_ms,
            e.drawn.p99_ms,
            hit,
            r.link_kb_per_s,
            wrong,
            desync
        );
    }
}
