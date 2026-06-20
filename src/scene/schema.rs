use crate::geometry::TriangleRenderMode;
use crate::groups::GroupTransform;
use crate::world::WorldPos;
use serde::{Deserialize, Serialize};

use super::{DEFAULT_TORUS_MAJOR_SEGMENTS, DEFAULT_TORUS_MINOR_SEGMENTS};

#[derive(Clone, Serialize, Deserialize)]
pub struct SceneFile {
    pub groups: Vec<SceneGroup>,
    #[serde(default)]
    pub lights: Vec<SceneLight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<SceneCaption>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SceneCaption {
    Text(String),
    Positioned {
        text: String,
        #[serde(default)]
        anchor: CaptionAnchor,
        #[serde(default)]
        offset: CaptionOffset,
        #[serde(default)]
        layout: CaptionLayout,
    },
}

impl SceneCaption {
    pub fn positioned(
        text: impl Into<String>,
        anchor: CaptionAnchor,
        offset: CaptionOffset,
        layout: CaptionLayout,
    ) -> Self {
        return Self::Positioned {
            text: text.into(),
            anchor,
            offset,
            layout,
        };
    }

    pub fn text(&self) -> &str {
        return match self {
            Self::Text(text) => text,
            Self::Positioned { text, .. } => text,
        };
    }

    pub fn anchor(&self) -> CaptionAnchor {
        return match self {
            Self::Text(_) => CaptionAnchor::Bottom,
            Self::Positioned { anchor, .. } => *anchor,
        };
    }

    pub fn offset(&self) -> CaptionOffset {
        return match self {
            Self::Text(_) => CaptionOffset::default(),
            Self::Positioned { offset, .. } => *offset,
        };
    }

    pub fn layout(&self) -> CaptionLayout {
        return match self {
            Self::Text(_) => CaptionLayout::default(),
            Self::Positioned { layout, .. } => *layout,
        };
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum CaptionAnchor {
    Top,
    Center,
    Bottom,
}

impl Default for CaptionAnchor {
    fn default() -> Self {
        return Self::Bottom;
    }
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct CaptionOffset {
    pub x: i32,
    pub y_height_percent: f32,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct CaptionLayout {
    pub cell_height: f32,
    pub max_width_percent: f32,
}

impl Default for CaptionLayout {
    fn default() -> Self {
        return Self {
            cell_height: 2.0,
            max_width_percent: 0.9,
        };
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SceneGroup {
    pub transform: GroupTransform,
    pub objects: Vec<Shape>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "light")]
pub enum SceneLight {
    Directional {
        direction: WorldPos,
        intensity: f32,
    },
    Point {
        position: WorldPos,
        intensity: f32,
        radius: f32,
    },
    Spot {
        position: WorldPos,
        direction: WorldPos,
        intensity: f32,
        radius: f32,
        inner_angle: f32,
        outer_angle: f32,
    },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "shape")]
pub enum Shape {
    #[serde(alias = "Torus12x24")]
    Torus {
        center: WorldPos,
        #[serde(default = "default_torus_major_segments")]
        major_segments: usize,
        #[serde(default = "default_torus_minor_segments")]
        minor_segments: usize,
        major_radius: f32,
        minor_radius: f32,
        triangle_render_mode: TriangleRenderMode,
    },
    Sphere {
        center: WorldPos,
        latitude_rings: usize,
        longitude_segments: usize,
        radius: f32,
        triangle_render_mode: TriangleRenderMode,
    },
    Cube {
        position: WorldPos,
        length: f32,
    },
    Circle {
        center: WorldPos,
        radius: f32,
    },
    Triangle {
        a: WorldPos,
        b: WorldPos,
        c: WorldPos,
        triangle_render_mode: TriangleRenderMode,
    },
    Quad {
        a: WorldPos,
        b: WorldPos,
        c: WorldPos,
        d: WorldPos,
        triangle_render_mode: TriangleRenderMode,
    },
    Square {
        position: WorldPos,
        length: f32,
        triangle_render_mode: TriangleRenderMode,
    },
    Mesh {
        path: String,
        center: WorldPos,
        scale: f32,
        triangle_render_mode: TriangleRenderMode,
    },
}

impl Shape {
    pub fn clone_with_center(
        &self,
        center: WorldPos,
    ) -> Self {
        match *self {
            Self::Torus {
                major_segments,
                minor_segments,
                major_radius,
                minor_radius,
                triangle_render_mode,
                ..
            } => {
                return Self::Torus {
                    center,
                    major_segments,
                    minor_segments,
                    major_radius,
                    minor_radius,
                    triangle_render_mode,
                };
            }
            Self::Sphere {
                latitude_rings,
                longitude_segments,
                radius,
                triangle_render_mode,
                ..
            } => {
                return Self::Sphere {
                    center,
                    latitude_rings,
                    longitude_segments,
                    radius,
                    triangle_render_mode,
                };
            }
            Self::Cube { length, .. } => {
                return Self::Cube {
                    position: center,
                    length,
                };
            }
            Self::Circle { radius, .. } => {
                return Self::Circle { center, radius };
            }
            Self::Triangle {
                a,
                b,
                c,
                triangle_render_mode,
            } => {
                let current_center = WorldPos::new(
                    (a.x + b.x + c.x) / 3.0,
                    (a.y + b.y + c.y) / 3.0,
                    (a.z + b.z + c.z) / 3.0,
                );
                let offset = WorldPos::new(
                    center.x - current_center.x,
                    center.y - current_center.y,
                    center.z - current_center.z,
                );

                return Self::Triangle {
                    a: offset_point(a, offset),
                    b: offset_point(b, offset),
                    c: offset_point(c, offset),
                    triangle_render_mode,
                };
            }
            Self::Quad {
                a,
                b,
                c,
                d,
                triangle_render_mode,
            } => {
                let current_center = WorldPos::new(
                    (a.x + b.x + c.x + d.x) / 4.0,
                    (a.y + b.y + c.y + d.y) / 4.0,
                    (a.z + b.z + c.z + d.z) / 4.0,
                );
                let offset = WorldPos::new(
                    center.x - current_center.x,
                    center.y - current_center.y,
                    center.z - current_center.z,
                );

                return Self::Quad {
                    a: offset_point(a, offset),
                    b: offset_point(b, offset),
                    c: offset_point(c, offset),
                    d: offset_point(d, offset),
                    triangle_render_mode,
                };
            }
            Self::Square {
                length,
                triangle_render_mode,
                ..
            } => {
                return Self::Square {
                    position: WorldPos::new(
                        center.x - length / 2.0,
                        center.y + length / 2.0,
                        center.z,
                    ),
                    length,
                    triangle_render_mode,
                };
            }
            Self::Mesh {
                ref path,
                scale,
                triangle_render_mode,
                ..
            } => {
                return Self::Mesh {
                    path: path.clone(),
                    center,
                    scale,
                    triangle_render_mode,
                };
            }
        }
    }
}

fn offset_point(
    point: WorldPos,
    offset: WorldPos,
) -> WorldPos {
    return WorldPos::new(point.x + offset.x, point.y + offset.y, point.z + offset.z);
}

fn default_torus_major_segments() -> usize {
    return DEFAULT_TORUS_MAJOR_SEGMENTS;
}

fn default_torus_minor_segments() -> usize {
    return DEFAULT_TORUS_MINOR_SEGMENTS;
}
