use serde::{Deserialize, Serialize};

#[derive(Copy, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorldPos {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl WorldPos {
    pub fn new(
        x: f32,
        y: f32,
        z: f32,
    ) -> Self {
        return Self { x, y, z };
    }
}

#[derive(Copy, Clone, PartialEq)]
pub struct CameraPos {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}
