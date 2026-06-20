use crate::geometry::EdgePool;
use crate::points::PointPool;
use crate::world::WorldPos;

const SEGMENTS: usize = 32;

#[derive(Clone)]
pub struct Circle {
    center: WorldPos,
    points: [usize; SEGMENTS],
}

impl Circle {
    pub fn new(
        center: WorldPos,
        radius: f32,
        point_pool: &mut PointPool,
        edge_pool: &mut EdgePool,
    ) -> Self {
        let base = point_pool.world_x.len();
        let points: [WorldPos; SEGMENTS] = std::array::from_fn(|i| {
            let angle = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
            WorldPos::new(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
                center.z,
            )
        });
        point_pool.add_points(points);

        let circle = Self {
            center,
            points: std::array::from_fn(|i| i + base),
        };

        for i in 0..SEGMENTS {
            edge_pool.add_edge(circle.points[i], circle.points[(i + 1) % SEGMENTS]);
        }

        return circle;
    }

    pub fn center(&self) -> WorldPos {
        return self.center;
    }
}
