//! The client and the host shut down cleanly while frames are still in flight, and a short
//! session shows no wrong frame. (The shutdown hang this guards against showed at RTT 500;
//! this shorter test did not reproduce it before the fix.)

use std::collections::HashMap;
use std::time::Duration;
use termaster::e2e::term::{TermRun, run_in_terminal};
use termaster::remote::client::ClientStats;
use termaster::sim::clock::mono_ns;

#[test]
fn client_and_host_exit_and_write_their_logs() {
    let exe = env!("CARGO_BIN_EXE_termaster").to_string();
    let dir = std::env::temp_dir().join(format!("termaster-remote-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("log.json");
    let stats = dir.join("stats.json");
    let start_ns = mono_ns() + 1_500_000_000;
    let serve = format!("cd {} && exec {exe} serve --workers 6", dir.display());
    let start = start_ns.to_string();
    let args = vec![
        "client",
        "--scene",
        "snake",
        "--seconds",
        "2",
        "--frame-id",
        "--start-ns",
        &start,
        "--log-json",
        log.to_str().unwrap(),
        "--stats-json",
        stats.to_str().unwrap(),
        "--",
        "sh",
        "-c",
        &serve,
    ];
    let run = TermRun {
        program: exe.clone(),
        args: args.into_iter().map(str::to_string).collect(),
        cwd: dir.clone(),
        env: HashMap::from([("TERM".to_string(), "xterm-256color".to_string())]),
        columns: 120,
        lines: 40,
        start_ns,
        keys: vec![(Duration::from_millis(300), b"\x1b[D".to_vec())],
        end_ns: start_ns + 3_000_000_000,
    };
    let observation = run_in_terminal(&run).unwrap();
    assert!(observation.exited, "the client did not exit");
    let stats: ClientStats =
        serde_json::from_str(&std::fs::read_to_string(&stats).unwrap()).unwrap();
    assert!(log.exists());
    assert!(stats.frames_received > 0);
    assert_eq!(stats.wrong_frames, 0);
    assert_eq!(stats.desyncs, 0);
    std::fs::remove_dir_all(&dir).unwrap();
}
