//! Draw 3D scenes in the terminal. Frames for the next keys are rendered before the keys
//! arrive, so a key shows at once, also over SSH.
//!
//! The public entry points are [`run`] and [`run_builtin`] to play, [`serve`] for the remote
//! host, and [`connect`] to play on a host over SSH. A scene is a [`Scene`], which you build
//! in Rust or load from JSON. See `examples/minimal_scene.rs`.
//!
//! The other modules are plumbing for the binary and the benchmarks. They are hidden from the
//! docs, and they may change without notice.

use color_eyre::eyre::eyre;

pub use scene::SceneFile as Scene;

#[doc(hidden)]
pub mod app;
pub mod captions;
#[doc(hidden)]
pub mod e2e;
#[doc(hidden)]
pub mod export;
#[doc(hidden)]
pub mod game;
pub mod geometry;
pub mod groups;
#[doc(hidden)]
pub mod points;
#[doc(hidden)]
pub mod remote;
pub mod scene;
#[doc(hidden)]
pub mod shapes;
#[doc(hidden)]
pub mod sim;
pub mod world;

/// Plays `scene` in the terminal with speculative frames. Blocks until the user quits with `q`.
pub fn run(scene: Scene) -> color_eyre::Result<()> {
    let options = app::AppOptions::parse(&["termaster".to_string()])?;
    let workload = sim::workload::Workload {
        scene,
        initial: sim::state::WorldState::default(),
        is_game: false,
    };
    return app::play_workload(&options, workload);
}

/// Plays a built-in scene by name: `snake`, `magnolia`, `donut`, `torus-field`, or
/// `torus-field-large`. The magnolia scene reads `assets/magnolia.obj` from the current
/// directory.
pub fn run_builtin(name: &str) -> color_eyre::Result<()> {
    let options = app::AppOptions::parse(&["termaster".to_string()])?;
    let loaded = sim::workload::workload(name, &options.mesh)?;
    return app::play_workload(&options, loaded);
}

/// Runs the remote host on stdin and stdout, with `workers` render threads. The client
/// starts it over a transport such as `ssh -tt HOST termaster serve`.
pub fn serve(workers: usize) -> color_eyre::Result<()> {
    let args = [
        "termaster".to_string(),
        "serve".to_string(),
        "--workers".to_string(),
        workers.to_string(),
    ];
    return remote::host::serve_main(&args);
}

/// Plays `scene` (a built-in scene name) on `host` over SSH with speculative frames.
/// `remote_bin` is the termaster command on the host.
pub fn connect(
    host: &str,
    scene: &str,
    remote_bin: &str,
) -> color_eyre::Result<()> {
    if host.is_empty() || host.starts_with('-') {
        return Err(eyre!("connect needs a host name, got {host:?}"));
    }
    let args: Vec<String> = [
        "termaster",
        "client",
        "--scene",
        scene,
        "--",
        "ssh",
        "-tt",
        host,
        remote_bin,
        "serve",
    ]
    .iter()
    .map(|word| word.to_string())
    .collect();
    return remote::client::client_main(&args);
}
