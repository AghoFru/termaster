use crate::captions::{CaptionAnchor, CaptionLayout, CaptionOffset, SceneCaption};
use crate::geometry::TriangleRenderMode;
use crate::groups::GroupTransform;
use crate::scene::{SceneFile, SceneGroup, SceneLight, Shape};
use crate::world::WorldPos;
use std::f32::consts::PI;

use super::{
    DEFAULT_TORUS_MAJOR_RADIUS, DEFAULT_TORUS_MAJOR_SEGMENTS, DEFAULT_TORUS_MINOR_RADIUS,
    DEFAULT_TORUS_MINOR_SEGMENTS,
};

const DEFAULT_SIDE: usize = 2;
const DEFAULT_SPACING: f32 = 0.64;
const DEFAULT_Z_CENTER: f32 = 3.0;

impl SceneFile {
    pub fn default_torus_grid() -> Self {
        let side = DEFAULT_SIDE;
        let center_offset = (side as f32 - 1.0) / 2.0;
        let mut objects = Vec::with_capacity(side * side * side);

        for i in 0..side * side * side {
            let x = (i % side) as f32 - center_offset;
            let y = ((i / side) % side) as f32 - center_offset;
            let z = (i / (side * side)) as f32 - center_offset;

            objects.push(Shape::Torus {
                center: WorldPos::new(
                    x * DEFAULT_SPACING,
                    y * DEFAULT_SPACING,
                    DEFAULT_Z_CENTER + z * DEFAULT_SPACING,
                ),
                major_segments: DEFAULT_TORUS_MAJOR_SEGMENTS,
                minor_segments: DEFAULT_TORUS_MINOR_SEGMENTS,
                major_radius: DEFAULT_TORUS_MAJOR_RADIUS,
                minor_radius: DEFAULT_TORUS_MINOR_RADIUS,
                triangle_render_mode: TriangleRenderMode::TriangleWire,
            });
        }

        return Self {
            groups: vec![SceneGroup {
                transform: GroupTransform::rotate_yx_orbit_tilted(
                    PI / 60.0,
                    PI / 180.0,
                    WorldPos::new(0.0, 0.0, DEFAULT_Z_CENTER),
                    2.0,
                    WorldPos::new(PI / 2.0, 0.0, 0.0),
                ),
                objects,
            }],
            lights: default_lights(),
            caption: None,
        };
    }
}

pub fn cube_benchmark() -> SceneFile {
    return torus_field(4, 4.0);
}

/// A cube of `side`^3 filled tori around `z_center`. `cube_benchmark` is `torus_field(4, 4.0)`.
pub fn torus_field(
    side: usize,
    z_center: f32,
) -> SceneFile {
    let cube_count = side * side * side;
    let mut objects = Vec::with_capacity(cube_count);

    let spacing = 0.64;
    let center_offset = (side as f32 - 1.0) / 2.0;
    /*
    let shape = Shape::Triangle {
    a: WorldPos::new(0.0, 0.15, 0.0),
    b: WorldPos::new(-0.15, -0.15, 0.0),
    c: WorldPos::new(0.15, -0.15, 0.0),
    triangle_render_mode: TriangleRenderMode::TriangleWire,
    }
    let shape = Shape::Square {
    position: (WorldPos::new(0.0, 0.0, 0.0)),
    length: 0.15,
    triangle_render_mode: TriangleRenderMode::Outline,
    }
    */

    let shape = Shape::Torus {
        center: WorldPos::new(0.0, 0.0, 0.0),
        major_segments: 12,
        minor_segments: 24,
        major_radius: 0.135,
        minor_radius: 0.09,
        triangle_render_mode: TriangleRenderMode::Fill,
    };

    for i in 0..cube_count {
        let x = (i % side) as f32 - center_offset;
        let y = ((i / side) % side) as f32 - center_offset;
        let z = (i / (side * side)) as f32 - center_offset;

        let center = WorldPos::new(x * spacing, y * spacing, z_center + z * spacing);

        objects.push(shape.clone_with_center(center));
    }

    return SceneFile {
        groups: vec![SceneGroup {
            transform: GroupTransform::rotate_yx_orbit_tilted(
                PI / 60.0,
                PI / 180.0,
                WorldPos::new(0.0, 0.0, z_center),
                2.0,
                WorldPos::new(PI / 2.0, 0.0, 0.0),
            ),
            objects,
        }],
        //lights: default_lights(),
        lights: vec![
            // Soft main light from upper front-left.
            SceneLight::Directional {
                direction: WorldPos::new(-0.35, -0.65, -0.55),
                intensity: 0.65,
            },
            // Gentle fill so back-facing parts do not go too dark.
            SceneLight::Directional {
                direction: WorldPos::new(0.45, -0.25, -0.35),
                intensity: 0.25,
            },
            // Small highlight near/above the object cluster.
            SceneLight::Point {
                position: WorldPos::new(0.0, 1.2, z_center - 0.6),
                intensity: 0.45,
                radius: 5.0,
            },
        ],
        caption: None,
    };
}

pub fn spinning_donut_scene() -> SceneFile {
    let z_center = 1.5;

    return SceneFile {
        groups: vec![SceneGroup {
            transform: GroupTransform::rotate_yx_translate(PI / 90.0, WorldPos::new(0.0, 0.0, 0.0)),
            objects: vec![Shape::Torus {
                center: WorldPos::new(0.0, 0.0, z_center),
                major_segments: 32,
                minor_segments: 16,
                major_radius: 0.55,
                minor_radius: 0.22,
                triangle_render_mode: TriangleRenderMode::Fill,
            }],
        }],
        lights: default_lights(),
        caption: None,
    };
}

pub fn magnolia_get_well_scene(path: impl Into<String>) -> SceneFile {
    return SceneFile {
        groups: vec![SceneGroup {
            transform: GroupTransform::rotate_y_translate(-PI / 90.0, WorldPos::new(0.0, 0.0, 0.0)),
            /*
            transform: GroupTransform::rotate_yx_translate(PI / 90.0, WorldPos::new(0.0, 0.0, 0.0)),
            transform: GroupTransform::rotate_yx_orbit_tilted(
                PI / 90.0,
                0.0,
                WorldPos::new(0.0, 0.0, 2.0),
                0.0,
                WorldPos::new(0.0, 0.0, 0.0),
            ),
            * */
            objects: vec![Shape::Mesh {
                path: path.into(),
                center: WorldPos::new(0.0, 0.25, 2.5),
                scale: 2.0,
                triangle_render_mode: TriangleRenderMode::Fill,
            }],
        }],
        lights: vec![
            SceneLight::Directional {
                direction: WorldPos::new(-0.25, -0.65, -0.75),
                intensity: 0.55,
            },
            SceneLight::Point {
                position: WorldPos::new(0.0, 1.25, 1.15),
                intensity: 0.9,
                radius: 4.0,
            },
            SceneLight::Spot {
                position: WorldPos::new(-1.4, 1.2, 1.4),
                direction: WorldPos::new(1.0, -0.65, 0.35),
                intensity: 0.35,
                radius: 5.0,
                inner_angle: PI / 10.0,
                outer_angle: PI / 4.0,
            },
        ],
        caption: Some(SceneCaption::positioned(
            "get well soon :)",
            CaptionAnchor::Bottom,
            CaptionOffset {
                x: 0,
                y_height_percent: -0.15,
            },
            CaptionLayout {
                cell_height: 6.0,
                max_width_percent: 0.9,
            },
        )),
    };
}

fn default_lights() -> Vec<SceneLight> {
    return vec![SceneLight::Directional {
        direction: WorldPos::new(-0.3, -0.7, -0.6),
        intensity: 0.8,
    }];
}
