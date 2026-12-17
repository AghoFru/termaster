//! A small 3D scene, built with the public API only.
//!
//! Run it with `cargo run --release --example minimal_scene`. Press `q` to quit.

use std::f32::consts::PI;
use termaster::Scene;
use termaster::geometry::TriangleRenderMode;
use termaster::groups::GroupTransform;
use termaster::scene::{SceneGroup, SceneLight, Shape};
use termaster::world::WorldPos;

fn main() -> color_eyre::Result<()> {
    // Objects sit in front of the camera. The group turns them about the vertical axis.
    let ring = Shape::Torus {
        center: WorldPos::new(0.0, 0.0, 1.5),
        major_segments: 24,
        minor_segments: 12,
        major_radius: 0.5,
        minor_radius: 0.18,
        triangle_render_mode: TriangleRenderMode::Fill,
    };
    let ball = Shape::Sphere {
        center: WorldPos::new(0.9, 0.0, 1.5),
        latitude_rings: 8,
        longitude_segments: 16,
        radius: 0.25,
        triangle_render_mode: TriangleRenderMode::Fill,
    };
    let scene = Scene {
        groups: vec![SceneGroup {
            transform: GroupTransform::rotate_y_translate(PI / 90.0, WorldPos::new(0.0, 0.0, 0.0)),
            objects: vec![ring, ball],
        }],
        lights: vec![SceneLight::Directional {
            direction: WorldPos::new(-0.3, -0.8, 0.5),
            intensity: 0.9,
        }],
        caption: None,
    };
    return termaster::run(scene);
}
