use crate::geometry::{EdgePool, TrianglePool, TriangleRenderMode};
use crate::points::PointPool;
use crate::world::WorldPos;

#[derive(Clone)]
pub struct Torus {
    center: WorldPos,
    _points: Vec<usize>,
}

impl Torus {
    pub fn new(
        center: WorldPos,
        major_radius: f32,
        minor_radius: f32,
        major_segments: usize,
        minor_segments: usize,
        point_pool: &mut PointPool,
        edge_pool: &mut EdgePool,
        triangle_pool: &mut TrianglePool,
        triangle_render_mode: TriangleRenderMode,
    ) -> Self {
        assert!(
            major_segments >= 3,
            "torus needs at least three major segments"
        );
        assert!(
            minor_segments >= 3,
            "torus needs at least three minor segments"
        );

        let mut points = vec![0usize; major_segments * minor_segments];

        for major in 0..major_segments {
            let u = std::f32::consts::TAU * major as f32 / major_segments as f32;
            let u_cos = u.cos();
            let u_sin = u.sin();

            for minor in 0..minor_segments {
                let v = std::f32::consts::TAU * minor as f32 / minor_segments as f32;
                let tube_offset = major_radius + minor_radius * v.cos();

                point_pool.add_point(WorldPos::new(
                    center.x + tube_offset * u_cos,
                    center.y + minor_radius * v.sin(),
                    center.z + tube_offset * u_sin,
                ));
                points[point_index(major, minor, minor_segments)] = point_pool.world_x.len() - 1;
            }
        }

        for major in 0..major_segments {
            let next_major = (major + 1) % major_segments;

            for minor in 0..minor_segments {
                let next_minor = (minor + 1) % minor_segments;

                let a = points[point_index(major, minor, minor_segments)];
                let b = points[point_index(next_major, minor, minor_segments)];
                let c = points[point_index(major, next_minor, minor_segments)];
                let d = points[point_index(next_major, next_minor, minor_segments)];

                if triangle_render_mode != TriangleRenderMode::Fill {
                    edge_pool.add_edge(a, b);
                    edge_pool.add_edge(a, c);
                }

                triangle_pool.add_triangle(a, b, c, triangle_render_mode);
                triangle_pool.add_triangle(c, b, d, triangle_render_mode);
            }
        }

        return Self {
            center,
            _points: points,
        };
    }

    pub fn center(&self) -> WorldPos {
        return self.center;
    }
}

fn point_index(
    major: usize,
    minor: usize,
    minor_segments: usize,
) -> usize {
    return major * minor_segments + minor;
}
