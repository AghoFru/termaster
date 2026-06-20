use crate::geometry::{EdgePool, TrianglePool, TriangleRenderMode};
use crate::points::PointPool;
use crate::world::WorldPos;

#[derive(Clone)]
pub struct Sphere {
    center: WorldPos,
    _top: usize,
    _rings: Vec<usize>,
    _bottom: usize,
}

impl Sphere {
    pub fn new(
        center: WorldPos,
        radius: f32,
        latitude_rings: usize,
        longitude_segments: usize,
        point_pool: &mut PointPool,
        edge_pool: &mut EdgePool,
        triangle_pool: &mut TrianglePool,
        triangle_render_mode: TriangleRenderMode,
    ) -> Self {
        assert!(
            latitude_rings > 0,
            "sphere needs at least one latitude ring"
        );
        assert!(
            longitude_segments >= 3,
            "sphere needs at least three longitude points"
        );

        let top = point_pool.world_x.len();
        point_pool.add_point(WorldPos::new(center.x, center.y + radius, center.z));

        let mut rings = vec![0usize; latitude_rings * longitude_segments];

        for lat in 0..latitude_rings {
            let phi = std::f32::consts::PI * (lat + 1) as f32 / (latitude_rings + 1) as f32;
            let y = center.y + radius * phi.cos();
            let ring_radius = radius * phi.sin();

            for lon in 0..longitude_segments {
                let theta = std::f32::consts::TAU * lon as f32 / longitude_segments as f32;

                let pos = WorldPos::new(
                    center.x + ring_radius * theta.cos(),
                    y,
                    center.z + ring_radius * theta.sin(),
                );

                point_pool.add_point(pos);
                rings[ring_index(lat, lon, longitude_segments)] = point_pool.world_x.len() - 1;
            }
        }

        let bottom = point_pool.world_x.len();
        point_pool.add_point(WorldPos::new(center.x, center.y - radius, center.z));

        if triangle_render_mode != TriangleRenderMode::Fill {
            // Unique wire edges: rings, longitude connections, then pole spokes.
            // Do not build wireframe from triangles or shared edges get drawn twice.
            for lat in 0..latitude_rings {
                for lon in 0..longitude_segments {
                    edge_pool.add_edge(
                        rings[ring_index(lat, lon, longitude_segments)],
                        rings[ring_index(lat, (lon + 1) % longitude_segments, longitude_segments)],
                    );
                }
            }

            for lat in 0..latitude_rings - 1 {
                for lon in 0..longitude_segments {
                    edge_pool.add_edge(
                        rings[ring_index(lat, lon, longitude_segments)],
                        rings[ring_index(lat + 1, lon, longitude_segments)],
                    );
                }
            }

            for lon in 0..longitude_segments {
                edge_pool.add_edge(top, rings[ring_index(0, lon, longitude_segments)]);
                edge_pool.add_edge(
                    rings[ring_index(latitude_rings - 1, lon, longitude_segments)],
                    bottom,
                );
            }
        }

        for lon in 0..longitude_segments {
            let next = (lon + 1) % longitude_segments;
            triangle_pool.add_triangle(
                top,
                rings[ring_index(0, lon, longitude_segments)],
                rings[ring_index(0, next, longitude_segments)],
                triangle_render_mode,
            );
            triangle_pool.add_triangle(
                bottom,
                rings[ring_index(latitude_rings - 1, next, longitude_segments)],
                rings[ring_index(latitude_rings - 1, lon, longitude_segments)],
                triangle_render_mode,
            );
        }

        for lat in 0..latitude_rings - 1 {
            for lon in 0..longitude_segments {
                let next = (lon + 1) % longitude_segments;
                let a = rings[ring_index(lat, lon, longitude_segments)];
                let b = rings[ring_index(lat, next, longitude_segments)];
                let c = rings[ring_index(lat + 1, lon, longitude_segments)];
                let d = rings[ring_index(lat + 1, next, longitude_segments)];

                triangle_pool.add_triangle(a, c, b, triangle_render_mode);
                triangle_pool.add_triangle(b, c, d, triangle_render_mode);
            }
        }

        Self {
            center,
            _top: top,
            _rings: rings,
            _bottom: bottom,
        }
    }

    pub fn center(&self) -> WorldPos {
        return self.center;
    }
}

fn ring_index(
    latitude: usize,
    longitude: usize,
    longitude_segments: usize,
) -> usize {
    return latitude * longitude_segments + longitude;
}
