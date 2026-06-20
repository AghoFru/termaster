use crate::geometry::{EdgePool, TrianglePool, TriangleRenderMode};
use crate::points::PointPool;
use crate::shapes::quad::Quad;
use crate::world::WorldPos;

#[derive(Clone)]
pub struct Square {
    quad: Quad,
}

impl Square {
    pub fn new(
        pos: WorldPos,
        length: f32,
        point_pool: &mut PointPool,
        edge_pool: &mut EdgePool,
        triangle_pool: &mut TrianglePool,
        triangle_render_mode: TriangleRenderMode,
    ) -> Self {
        return Self {
            quad: Quad::new(
                pos,
                WorldPos::new(pos.x + length, pos.y, pos.z),
                WorldPos::new(pos.x, pos.y - length, pos.z),
                WorldPos::new(pos.x + length, pos.y - length, pos.z),
                point_pool,
                edge_pool,
                triangle_pool,
                triangle_render_mode,
            ),
        };
    }

    pub fn center(&self) -> WorldPos {
        return self.quad.center();
    }
}
