use crate::game::snake::{Cell, GRID, Heading, MAX_LEN, SnakeState};
use crate::geometry::TriangleRenderMode;
use crate::groups::{GroupTransform, PolyGroups};
use crate::points::PointPool;
use crate::scene::{SceneFile, SceneGroup, SceneLight, Shape};
use crate::world::WorldPos;
use glam::{Mat4, Vec3};

/// Size of one grid cell in world units.
const CELL: f32 = 1.0;
const SEGMENT_RADIUS: f32 = 0.42;
/// Object order in the scene: segments, then the food, then the floor lines.
const FOOD_OBJECT: usize = MAX_LEN;
const FIRST_FLOOR_OBJECT: usize = MAX_LEN + 1;
/// Far behind the camera, where every point fails the near-plane test.
const HIDDEN_Z: f32 = -1000.0;
const FOOD_SPIN_PER_TICK: f32 = 0.12;

/// The snake scene: `MAX_LEN` segment spheres, a food torus, and floor grid lines. Every
/// object is built at the origin and placed per frame from the `SnakeState`.
pub fn snake_scene() -> SceneFile {
    let mut objects = Vec::with_capacity(MAX_LEN + 1 + 2 * (GRID as usize + 1) * GRID as usize);
    for _ in 0..MAX_LEN {
        objects.push(Shape::Sphere {
            center: WorldPos::new(0.0, 0.0, 0.0),
            latitude_rings: 5,
            longitude_segments: 10,
            radius: SEGMENT_RADIUS,
            triangle_render_mode: TriangleRenderMode::Fill,
        });
    }
    objects.push(Shape::Torus {
        center: WorldPos::new(0.0, 0.0, 0.0),
        major_segments: 16,
        minor_segments: 8,
        major_radius: 0.3,
        minor_radius: 0.12,
        triangle_render_mode: TriangleRenderMode::Fill,
    });
    // One segment per cell: a line with an end behind the camera is dropped whole, so short
    // segments keep the visible part of the floor on screen.
    let floor_y = -SEGMENT_RADIUS;
    let half = CELL / 2.0;
    for i in 0..=GRID {
        let line = i as f32 * CELL - half;
        for j in 0..GRID {
            let from = j as f32 * CELL - half;
            let to = from + CELL;
            objects.push(floor_line(
                WorldPos::new(line, floor_y, from),
                WorldPos::new(line, floor_y, to),
            ));
            objects.push(floor_line(
                WorldPos::new(from, floor_y, line),
                WorldPos::new(to, floor_y, line),
            ));
        }
    }
    return SceneFile {
        groups: vec![SceneGroup {
            transform: GroupTransform::rotate_y_translate(0.0, WorldPos::new(0.0, 0.0, 0.0)),
            objects,
        }],
        lights: vec![
            SceneLight::Directional {
                direction: WorldPos::new(-0.3, -0.8, 0.5),
                intensity: 0.75,
            },
            SceneLight::Directional {
                direction: WorldPos::new(0.4, -0.3, -0.6),
                intensity: 0.25,
            },
        ],
        caption: None,
    };
}

fn floor_line(
    a: WorldPos,
    b: WorldPos,
) -> Shape {
    // A triangle with two equal corners draws as one line in wire mode.
    return Shape::Triangle {
        a,
        b,
        c: b,
        triangle_render_mode: TriangleRenderMode::TriangleWire,
    };
}

fn cell_center(cell: Cell) -> Vec3 {
    return Vec3::new(cell.x as f32 * CELL, 0.0, cell.z as f32 * CELL);
}

fn heading_vector(heading: Heading) -> Vec3 {
    let (dx, dz) = heading.step();
    return Vec3::new(dx as f32, 0.0, dz as f32);
}

/// Moves from `from` toward `to` by `t`, or stays at `from` across a wrap.
fn slide(
    from: Cell,
    to: Cell,
    t: f32,
) -> Vec3 {
    let a = cell_center(from);
    let b = cell_center(to);
    if (b - a).length_squared() > CELL * CELL * 1.5 {
        return a;
    }
    return a.lerp(b, t);
}

/// Chase camera behind the head, turned toward the next heading so a key shows at once.
fn chase_view(
    head: Vec3,
    heading: Heading,
) -> Mat4 {
    let forward = heading_vector(heading);
    let eye = head - forward * 3.5 + Vec3::Y * 6.0;
    let target = head + forward * 3.0;
    return Mat4::look_at_lh(eye, target, Vec3::Y);
}

/// Writes world positions for every snake scene object from `snake`.
pub fn place_snake(
    groups: &PolyGroups,
    snake: &SnakeState,
    anim_tick: u64,
    points: &mut PointPool,
) {
    let body = snake.body();
    let t = snake.move_progress();
    let head_next = body[0].moved(snake.next_heading());
    let head = slide(body[0], head_next, t);
    let view = chase_view(head, snake.next_heading());
    let hidden = Mat4::from_translation(Vec3::new(0.0, 0.0, HIDDEN_Z));
    let food_spin = Mat4::from_rotation_y((anim_tick % 1024) as f32 * FOOD_SPIN_PER_TICK);

    for (object, (start, len)) in groups.object_ranges().enumerate() {
        let transform = if object < MAX_LEN {
            match body.get(object) {
                Some(_) if object == 0 => view * Mat4::from_translation(head),
                Some(&cell) => view * Mat4::from_translation(slide(cell, body[object - 1], t)),
                None => hidden,
            }
        } else if object == FOOD_OBJECT {
            view * Mat4::from_translation(cell_center(snake.food())) * food_spin
        } else if object >= FIRST_FLOOR_OBJECT {
            view
        } else {
            hidden
        };
        points.write_transformed_range_from_base(start, len, transform);
    }
}
