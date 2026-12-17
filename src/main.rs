use termaster::app::{AppOptions, arg_string, play_workload};
use termaster::e2e::bench::bench_e2e_main;
use termaster::export::{ExportConfig, export_frames};
use termaster::remote::bench::bench_remote_main;
use termaster::remote::client::client_main;
use termaster::remote::delay::delay_pipe_main;
use termaster::remote::host::serve_main;
use termaster::sim::bench::{bench_main, bench_trace_for};
use termaster::sim::workload::workload;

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
    return termaster::connect(host, &scene, &remote_bin);
}

fn play(args: &[String]) -> color_eyre::Result<()> {
    let options = AppOptions::parse(args)?;
    let loaded = workload(&options.scene, &options.mesh)?;
    return play_workload(&options, loaded);
}

fn export_video(args: &[String]) -> color_eyre::Result<()> {
    let options = AppOptions::parse(args)?;
    let loaded = workload(&options.scene, &options.mesh)?;
    let config = ExportConfig::from_args(args)?;
    let trace = bench_trace_for(options.trace.as_deref(), &loaded, 1, config.seconds())?;
    export_frames(&loaded, &trace, config)?;
    return Ok(());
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
}
