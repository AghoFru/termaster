//! Named workloads: the scene, its start state, and the default bench trace.

use crate::game::player::{snake_player_trace, snake_start_state};
use crate::game::scene::snake_scene;
use crate::scene::{
    SceneFile, cube_benchmark, magnolia_get_well_scene, spinning_donut_scene, torus_field,
};
use crate::sim::state::WorldState;
use crate::sim::trace::{TraceEvent, human_like_trace};
use color_eyre::eyre::eyre;
use std::time::Duration;

pub const WORKLOAD_NAMES: &str = "snake, magnolia, donut, torus-field, torus-field-large";

pub struct Workload {
    pub scene: SceneFile,
    pub initial: WorldState,
    pub is_game: bool,
}

pub fn workload(
    name: &str,
    mesh: &str,
) -> color_eyre::Result<Workload> {
    let view = |scene: SceneFile| Workload {
        scene,
        initial: WorldState::default(),
        is_game: false,
    };
    return match name {
        "snake" => Ok(Workload {
            scene: snake_scene(),
            initial: snake_start_state(),
            is_game: true,
        }),
        "magnolia" => Ok(view(magnolia_get_well_scene(mesh))),
        "donut" => Ok(view(spinning_donut_scene())),
        "torus-field" => Ok(view(cube_benchmark())),
        "torus-field-large" => Ok(view(torus_field(12, 6.0))),
        _ => Err(eyre!("unknown scene {name:?}; use {WORKLOAD_NAMES}")),
    };
}

/// The game is played by the scripted player. The other scenes use the camera trace.
pub fn default_trace(
    workload: &Workload,
    seed: u64,
    length: Duration,
    tick: Duration,
) -> Vec<TraceEvent> {
    if workload.is_game {
        return snake_player_trace(seed, length, tick);
    }
    return human_like_trace(seed, length);
}
