use crate::geometry::{EdgePool, TrianglePool, TriangleRenderMode};
use crate::points::PointPool;
use crate::world::WorldPos;

#[derive(Clone)]
pub struct Triangle {
    points: [usize; 3],
    center: WorldPos,
}

impl Triangle {
    pub fn new(
        a: WorldPos,
        b: WorldPos,
        c: WorldPos,
        point_pool: &mut PointPool,
        edge_pool: &mut EdgePool,
        triangle_pool: &mut TrianglePool,
        triangle_render_mode: TriangleRenderMode,
    ) -> Self {
        let base = point_pool.world_x.len();
        point_pool.add_points([a, b, c]);
        let triangle = Self {
            points: std::array::from_fn(|i| i + base),
            center: WorldPos::new(
                (a.x + b.x + c.x) / 3.0,
                (a.y + b.y + c.y) / 3.0,
                (a.z + b.z + c.z) / 3.0,
            ),
        };

        if triangle_render_mode != TriangleRenderMode::Fill {
            edge_pool.add_edge(triangle.points[0], triangle.points[1]);
            edge_pool.add_edge(triangle.points[1], triangle.points[2]);
            edge_pool.add_edge(triangle.points[2], triangle.points[0]);
        }

        triangle_pool.add_triangle(
            triangle.points[0],
            triangle.points[1],
            triangle.points[2],
            triangle_render_mode,
        );

        return triangle;
    }

    pub fn center(&self) -> WorldPos {
        return self.center;
    }
}
