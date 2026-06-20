mod benchmarks;
mod build;
mod io;
mod schema;

pub use benchmarks::{cube_benchmark, magnolia_get_well_scene, spinning_donut_scene};
pub use build::build_runtime_scene;
pub use io::{load_or_create_scene, save_scene};
pub use schema::{
    CaptionAnchor, CaptionLayout, CaptionOffset, SceneCaption, SceneFile, SceneGroup, SceneLight,
    Shape,
};

const DEFAULT_TORUS_MAJOR_SEGMENTS: usize = 12;
const DEFAULT_TORUS_MINOR_SEGMENTS: usize = 24;
const DEFAULT_TORUS_MAJOR_RADIUS: f32 = 0.09 * 1.5;
const DEFAULT_TORUS_MINOR_RADIUS: f32 = 0.09;
