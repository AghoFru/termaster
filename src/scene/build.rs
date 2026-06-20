use crate::geometry::{EdgePool, LightPool, TrianglePool};
use crate::groups::PolyGroups;
use crate::points::PointPool;
use crate::shapes::circle::Circle;
use crate::shapes::cube::Cube;
use crate::shapes::mesh::Mesh;
use crate::shapes::quad::Quad;
use crate::shapes::sphere::Sphere;
use crate::shapes::square::Square;
use crate::shapes::torus::Torus;
use crate::shapes::triangle::Triangle;
use crate::world::WorldPos;

use crate::scene::{SceneFile, SceneLight, Shape};

pub fn build_runtime_scene(
    scene: &SceneFile
) -> color_eyre::Result<(PointPool, EdgePool, TrianglePool, PolyGroups, LightPool)> {
    let mut point_pool = PointPool::new();
    let mut edge_pool = EdgePool::new();
    let mut triangle_pool = TrianglePool::new();
    let mut poly_groups = PolyGroups::new();
    let mut light_pool = LightPool::new();

    for scene_group in &scene.groups {
        let group = poly_groups.add_group(scene_group.transform);

        for object in &scene_group.objects {
            let point_start = point_pool.world_x.len();
            let center = object.build(&mut point_pool, &mut edge_pool, &mut triangle_pool)?;
            let point_len = point_pool.world_x.len() - point_start;

            poly_groups.push(group, point_start, point_len, center);
        }
    }

    for light in &scene.lights {
        match *light {
            SceneLight::Directional {
                direction,
                intensity,
            } => light_pool.add_directional(direction, intensity),
            SceneLight::Point {
                position,
                intensity,
                radius,
            } => light_pool.add_point(position, intensity, radius),
            SceneLight::Spot {
                position,
                direction,
                intensity,
                radius,
                inner_angle,
                outer_angle,
            } => light_pool.add_spot(
                position,
                direction,
                intensity,
                radius,
                inner_angle,
                outer_angle,
            ),
        }
    }

    return Ok((
        point_pool,
        edge_pool,
        triangle_pool,
        poly_groups,
        light_pool,
    ));
}

impl Shape {
    fn build(
        &self,
        point_pool: &mut PointPool,
        edge_pool: &mut EdgePool,
        triangle_pool: &mut TrianglePool,
    ) -> color_eyre::Result<WorldPos> {
        match *self {
            Self::Torus {
                center,
                major_segments,
                minor_segments,
                major_radius,
                minor_radius,
                triangle_render_mode,
            } => {
                validate_torus_segments(major_segments, minor_segments)?;
                let torus = Torus::new(
                    center,
                    major_radius,
                    minor_radius,
                    major_segments,
                    minor_segments,
                    point_pool,
                    edge_pool,
                    triangle_pool,
                    triangle_render_mode,
                );

                return Ok(torus.center());
            }
            Self::Sphere {
                center,
                latitude_rings,
                longitude_segments,
                radius,
                triangle_render_mode,
            } => {
                validate_sphere_segments(latitude_rings, longitude_segments)?;
                let sphere = Sphere::new(
                    center,
                    radius,
                    latitude_rings,
                    longitude_segments,
                    point_pool,
                    edge_pool,
                    triangle_pool,
                    triangle_render_mode,
                );

                return Ok(sphere.center());
            }
            Self::Cube { position, length } => {
                let cube = Cube::new(position, length, point_pool, edge_pool);

                return Ok(cube.center());
            }
            Self::Circle { center, radius } => {
                let circle = Circle::new(center, radius, point_pool, edge_pool);

                return Ok(circle.center());
            }
            Self::Triangle {
                a,
                b,
                c,
                triangle_render_mode,
            } => {
                let triangle = Triangle::new(
                    a,
                    b,
                    c,
                    point_pool,
                    edge_pool,
                    triangle_pool,
                    triangle_render_mode,
                );

                return Ok(triangle.center());
            }
            Self::Quad {
                a,
                b,
                c,
                d,
                triangle_render_mode,
            } => {
                let quad = Quad::new(
                    a,
                    b,
                    c,
                    d,
                    point_pool,
                    edge_pool,
                    triangle_pool,
                    triangle_render_mode,
                );

                return Ok(quad.center());
            }
            Self::Square {
                position,
                length,
                triangle_render_mode,
            } => {
                let square = Square::new(
                    position,
                    length,
                    point_pool,
                    edge_pool,
                    triangle_pool,
                    triangle_render_mode,
                );

                return Ok(square.center());
            }
            Self::Mesh {
                ref path,
                center,
                scale,
                triangle_render_mode,
            } => {
                let mesh = Mesh::from_obj(
                    path,
                    center,
                    scale,
                    point_pool,
                    edge_pool,
                    triangle_pool,
                    triangle_render_mode,
                )?;

                return Ok(mesh.center());
            }
        }
    }
}

fn validate_torus_segments(
    major_segments: usize,
    minor_segments: usize,
) -> color_eyre::Result<()> {
    if major_segments < 3 {
        return Err(color_eyre::eyre::eyre!(
            "torus needs at least three major segments, got {major_segments}"
        ));
    }

    if minor_segments < 3 {
        return Err(color_eyre::eyre::eyre!(
            "torus needs at least three minor segments, got {minor_segments}"
        ));
    }

    return Ok(());
}

fn validate_sphere_segments(
    latitude_rings: usize,
    longitude_segments: usize,
) -> color_eyre::Result<()> {
    if latitude_rings == 0 {
        return Err(color_eyre::eyre::eyre!(
            "sphere needs at least one latitude ring"
        ));
    }

    if longitude_segments < 3 {
        return Err(color_eyre::eyre::eyre!(
            "sphere needs at least three longitude segments, got {longitude_segments}"
        ));
    }

    return Ok(());
}
