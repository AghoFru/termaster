use crate::geometry::{EdgePool, TrianglePool, TriangleRenderMode};
use crate::points::PointPool;
use crate::world::WorldPos;

#[derive(Clone)]
pub struct Quad {
    points: [usize; 4],
    center: WorldPos,
}

impl Quad {
    pub fn new(
        a: WorldPos,
        b: WorldPos,
        c: WorldPos,
        d: WorldPos,
        point_pool: &mut PointPool,
        edge_pool: &mut EdgePool,
        triangle_pool: &mut TrianglePool,
        triangle_render_mode: TriangleRenderMode,
    ) -> Self {
        let base = point_pool.world_x.len();
        point_pool.add_points([a, b, c, d]);
        let quad = Self {
            points: std::array::from_fn(|i| i + base),
            center: WorldPos::new(
                (a.x + b.x + c.x + d.x) / 4.0,
                (a.y + b.y + c.y + d.y) / 4.0,
                (a.z + b.z + c.z + d.z) / 4.0,
            ),
        };

        if triangle_render_mode != TriangleRenderMode::Fill {
            edge_pool.add_edge(quad.points[0], quad.points[1]);
            edge_pool.add_edge(quad.points[1], quad.points[3]);
            edge_pool.add_edge(quad.points[3], quad.points[2]);
            edge_pool.add_edge(quad.points[2], quad.points[0]);
        }

        triangle_pool.add_triangle(
            quad.points[0],
            quad.points[2],
            quad.points[1],
            triangle_render_mode,
        );
        triangle_pool.add_triangle(
            quad.points[1],
            quad.points[2],
            quad.points[3],
            triangle_render_mode,
        );

        return quad;
    }

    pub fn center(&self) -> WorldPos {
        return self.center;
    }
}
