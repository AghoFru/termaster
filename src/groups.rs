use crate::points::PointPool;
use crate::world::WorldPos;
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

const TRANSFORM_TRANSLATE: u8 = 0;
const TRANSFORM_ORBIT: u8 = 1;
const TRANSFORM_TRANSLATE_X: u8 = 2;
const TRANSFORM_TRANSLATE_Y: u8 = 3;
const TRANSFORM_TRANSLATE_Z: u8 = 4;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum GroupTransform {
    SpinTranslateYX {
        spin_angle: f32,
        spin_angle_per_tick: f32,
        offset: WorldPos,
        velocity_per_tick: WorldPos,
    },
    SpinTranslateX {
        spin_angle: f32,
        spin_angle_per_tick: f32,
        offset: WorldPos,
        velocity_per_tick: WorldPos,
    },
    SpinTranslateY {
        spin_angle: f32,
        spin_angle_per_tick: f32,
        offset: WorldPos,
        velocity_per_tick: WorldPos,
    },
    SpinTranslateZ {
        spin_angle: f32,
        spin_angle_per_tick: f32,
        offset: WorldPos,
        velocity_per_tick: WorldPos,
    },
    SpinOrbitYX {
        spin_angle: f32,
        spin_angle_per_tick: f32,
        orbit_angle: f32,
        orbit_angle_per_tick: f32,
        orbit_center: WorldPos,
        orbit_radius: f32,
        orbit_tilt: WorldPos,
    },
}

impl GroupTransform {
    pub fn rotate_yx_translate(
        angle_per_tick: f32,
        velocity_per_tick: WorldPos,
    ) -> Self {
        return Self::SpinTranslateYX {
            spin_angle: 0.0,
            spin_angle_per_tick: angle_per_tick,
            offset: WorldPos::new(0.0, 0.0, 0.0),
            velocity_per_tick,
        };
    }

    pub fn rotate_x_translate(
        angle_per_tick: f32,
        velocity_per_tick: WorldPos,
    ) -> Self {
        return Self::SpinTranslateX {
            spin_angle: 0.0,
            spin_angle_per_tick: angle_per_tick,
            offset: WorldPos::new(0.0, 0.0, 0.0),
            velocity_per_tick,
        };
    }

    pub fn rotate_y_translate(
        angle_per_tick: f32,
        velocity_per_tick: WorldPos,
    ) -> Self {
        return Self::SpinTranslateY {
            spin_angle: 0.0,
            spin_angle_per_tick: angle_per_tick,
            offset: WorldPos::new(0.0, 0.0, 0.0),
            velocity_per_tick,
        };
    }

    pub fn rotate_z_translate(
        angle_per_tick: f32,
        velocity_per_tick: WorldPos,
    ) -> Self {
        return Self::SpinTranslateZ {
            spin_angle: 0.0,
            spin_angle_per_tick: angle_per_tick,
            offset: WorldPos::new(0.0, 0.0, 0.0),
            velocity_per_tick,
        };
    }

    pub fn rotate_yx_orbit(
        spin_angle_per_tick: f32,
        orbit_angle_per_tick: f32,
        orbit_center: WorldPos,
        orbit_radius: f32,
    ) -> Self {
        return Self::rotate_yx_orbit_tilted(
            spin_angle_per_tick,
            orbit_angle_per_tick,
            orbit_center,
            orbit_radius,
            WorldPos::new(0.0, 0.0, 0.0),
        );
    }

    pub fn rotate_yx_orbit_tilted(
        spin_angle_per_tick: f32,
        orbit_angle_per_tick: f32,
        orbit_center: WorldPos,
        orbit_radius: f32,
        orbit_tilt: WorldPos,
    ) -> Self {
        return Self::SpinOrbitYX {
            spin_angle: 0.0,
            spin_angle_per_tick,
            orbit_angle: 0.0,
            orbit_angle_per_tick,
            orbit_center,
            orbit_radius,
            orbit_tilt,
        };
    }
}

#[derive(Clone)]
pub struct PolyGroups {
    group_object_start: Vec<usize>,
    group_object_len: Vec<usize>,
    group_center_x: Vec<f32>,
    group_center_y: Vec<f32>,
    group_center_z: Vec<f32>,

    object_start: Vec<usize>,
    object_len: Vec<usize>,
    object_center_x: Vec<f32>,
    object_center_y: Vec<f32>,
    object_center_z: Vec<f32>,

    transform_kind: Vec<u8>,
    spin_angle: Vec<f32>,
    spin_angle_per_tick: Vec<f32>,
    orbit_angle: Vec<f32>,
    orbit_angle_per_tick: Vec<f32>,
    offset_x: Vec<f32>,
    offset_y: Vec<f32>,
    offset_z: Vec<f32>,
    velocity_x: Vec<f32>,
    velocity_y: Vec<f32>,
    velocity_z: Vec<f32>,
    orbit_center_x: Vec<f32>,
    orbit_center_y: Vec<f32>,
    orbit_center_z: Vec<f32>,
    orbit_radius: Vec<f32>,
    orbit_tilt_x: Vec<f32>,
    orbit_tilt_y: Vec<f32>,
    orbit_tilt_z: Vec<f32>,

    // Tick counter for `update_groups_serial` callers that step in place.
    legacy_tick: u64,
}

impl PolyGroups {
    pub fn new() -> Self {
        return Self {
            group_object_start: Vec::new(),
            group_object_len: Vec::new(),
            group_center_x: Vec::new(),
            group_center_y: Vec::new(),
            group_center_z: Vec::new(),
            object_start: Vec::new(),
            object_len: Vec::new(),
            object_center_x: Vec::new(),
            object_center_y: Vec::new(),
            object_center_z: Vec::new(),
            transform_kind: Vec::new(),
            spin_angle: Vec::new(),
            spin_angle_per_tick: Vec::new(),
            orbit_angle: Vec::new(),
            orbit_angle_per_tick: Vec::new(),
            offset_x: Vec::new(),
            offset_y: Vec::new(),
            offset_z: Vec::new(),
            velocity_x: Vec::new(),
            velocity_y: Vec::new(),
            velocity_z: Vec::new(),
            orbit_center_x: Vec::new(),
            orbit_center_y: Vec::new(),
            orbit_center_z: Vec::new(),
            orbit_radius: Vec::new(),
            orbit_tilt_x: Vec::new(),
            orbit_tilt_y: Vec::new(),
            orbit_tilt_z: Vec::new(),
            legacy_tick: 0,
        };
    }

    pub fn add_group(
        &mut self,
        transform: GroupTransform,
    ) -> usize {
        let group = self.group_object_start.len();
        self.group_object_start.push(self.object_start.len());
        self.group_object_len.push(0);
        self.group_center_x.push(0.0);
        self.group_center_y.push(0.0);
        self.group_center_z.push(0.0);

        match transform {
            GroupTransform::SpinTranslateYX {
                spin_angle,
                spin_angle_per_tick,
                offset,
                velocity_per_tick,
            } => {
                self.transform_kind.push(TRANSFORM_TRANSLATE);
                self.spin_angle.push(spin_angle);
                self.spin_angle_per_tick.push(spin_angle_per_tick);
                self.orbit_angle.push(0.0);
                self.orbit_angle_per_tick.push(0.0);
                self.offset_x.push(offset.x);
                self.offset_y.push(offset.y);
                self.offset_z.push(offset.z);
                self.velocity_x.push(velocity_per_tick.x);
                self.velocity_y.push(velocity_per_tick.y);
                self.velocity_z.push(velocity_per_tick.z);
                self.orbit_center_x.push(0.0);
                self.orbit_center_y.push(0.0);
                self.orbit_center_z.push(0.0);
                self.orbit_radius.push(0.0);
                self.orbit_tilt_x.push(0.0);
                self.orbit_tilt_y.push(0.0);
                self.orbit_tilt_z.push(0.0);
            }
            GroupTransform::SpinTranslateX {
                spin_angle,
                spin_angle_per_tick,
                offset,
                velocity_per_tick,
            } => {
                self.transform_kind.push(TRANSFORM_TRANSLATE_X);
                self.spin_angle.push(spin_angle);
                self.spin_angle_per_tick.push(spin_angle_per_tick);
                self.orbit_angle.push(0.0);
                self.orbit_angle_per_tick.push(0.0);
                self.offset_x.push(offset.x);
                self.offset_y.push(offset.y);
                self.offset_z.push(offset.z);
                self.velocity_x.push(velocity_per_tick.x);
                self.velocity_y.push(velocity_per_tick.y);
                self.velocity_z.push(velocity_per_tick.z);
                self.orbit_center_x.push(0.0);
                self.orbit_center_y.push(0.0);
                self.orbit_center_z.push(0.0);
                self.orbit_radius.push(0.0);
                self.orbit_tilt_x.push(0.0);
                self.orbit_tilt_y.push(0.0);
                self.orbit_tilt_z.push(0.0);
            }
            GroupTransform::SpinTranslateY {
                spin_angle,
                spin_angle_per_tick,
                offset,
                velocity_per_tick,
            } => {
                self.transform_kind.push(TRANSFORM_TRANSLATE_Y);
                self.spin_angle.push(spin_angle);
                self.spin_angle_per_tick.push(spin_angle_per_tick);
                self.orbit_angle.push(0.0);
                self.orbit_angle_per_tick.push(0.0);
                self.offset_x.push(offset.x);
                self.offset_y.push(offset.y);
                self.offset_z.push(offset.z);
                self.velocity_x.push(velocity_per_tick.x);
                self.velocity_y.push(velocity_per_tick.y);
                self.velocity_z.push(velocity_per_tick.z);
                self.orbit_center_x.push(0.0);
                self.orbit_center_y.push(0.0);
                self.orbit_center_z.push(0.0);
                self.orbit_radius.push(0.0);
                self.orbit_tilt_x.push(0.0);
                self.orbit_tilt_y.push(0.0);
                self.orbit_tilt_z.push(0.0);
            }
            GroupTransform::SpinTranslateZ {
                spin_angle,
                spin_angle_per_tick,
                offset,
                velocity_per_tick,
            } => {
                self.transform_kind.push(TRANSFORM_TRANSLATE_Z);
                self.spin_angle.push(spin_angle);
                self.spin_angle_per_tick.push(spin_angle_per_tick);
                self.orbit_angle.push(0.0);
                self.orbit_angle_per_tick.push(0.0);
                self.offset_x.push(offset.x);
                self.offset_y.push(offset.y);
                self.offset_z.push(offset.z);
                self.velocity_x.push(velocity_per_tick.x);
                self.velocity_y.push(velocity_per_tick.y);
                self.velocity_z.push(velocity_per_tick.z);
                self.orbit_center_x.push(0.0);
                self.orbit_center_y.push(0.0);
                self.orbit_center_z.push(0.0);
                self.orbit_radius.push(0.0);
                self.orbit_tilt_x.push(0.0);
                self.orbit_tilt_y.push(0.0);
                self.orbit_tilt_z.push(0.0);
            }
            GroupTransform::SpinOrbitYX {
                spin_angle,
                spin_angle_per_tick,
                orbit_angle,
                orbit_angle_per_tick,
                orbit_center,
                orbit_radius,
                orbit_tilt,
            } => {
                self.transform_kind.push(TRANSFORM_ORBIT);
                self.spin_angle.push(spin_angle);
                self.spin_angle_per_tick.push(spin_angle_per_tick);
                self.orbit_angle.push(orbit_angle);
                self.orbit_angle_per_tick.push(orbit_angle_per_tick);
                self.offset_x.push(0.0);
                self.offset_y.push(0.0);
                self.offset_z.push(0.0);
                self.velocity_x.push(0.0);
                self.velocity_y.push(0.0);
                self.velocity_z.push(0.0);
                self.orbit_center_x.push(orbit_center.x);
                self.orbit_center_y.push(orbit_center.y);
                self.orbit_center_z.push(orbit_center.z);
                self.orbit_radius.push(orbit_radius);
                self.orbit_tilt_x.push(orbit_tilt.x);
                self.orbit_tilt_y.push(orbit_tilt.y);
                self.orbit_tilt_z.push(orbit_tilt.z);
            }
        }

        return group;
    }

    pub fn push(
        &mut self,
        group: usize,
        start: usize,
        len: usize,
        center: WorldPos,
    ) {
        self.object_start.push(start);
        self.object_len.push(len);
        self.object_center_x.push(center.x);
        self.object_center_y.push(center.y);
        self.object_center_z.push(center.z);
        self.group_object_len[group] += 1;

        let count = self.group_object_len[group] as f32;
        self.group_center_x[group] += (center.x - self.group_center_x[group]) / count;
        self.group_center_y[group] += (center.y - self.group_center_y[group]) / count;
        self.group_center_z[group] += (center.z - self.group_center_z[group]) / count;
    }

    /// Point range (start, length) of every object, in build order.
    pub fn object_ranges(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        return self
            .object_start
            .iter()
            .copied()
            .zip(self.object_len.iter().copied());
    }

    pub fn group_count(&self) -> usize {
        return self.group_object_start.len();
    }
}

/// Steps the legacy tick counter by one and writes the new world positions.
pub fn update_groups_serial(
    groups: &mut PolyGroups,
    point_pool: &mut PointPool,
) {
    groups.legacy_tick += 1;
    groups.apply_tick(groups.legacy_tick, Mat4::IDENTITY, point_pool);
}

impl PolyGroups {
    /// Writes world positions for animation tick `anim_tick`.
    ///
    /// The group state is a pure function of the tick, so a speculative copy of the world
    /// needs only the tick and the user transform, not a copy of the group arrays.
    pub fn apply_tick(
        &self,
        anim_tick: u64,
        user_transform: Mat4,
        point_pool: &mut PointPool,
    ) {
        for group in 0..self.group_count() {
            let (spin, group_offset) = self.group_pose(group, anim_tick);
            let object_end = self.group_object_start[group] + self.group_object_len[group];

            for object in self.group_object_start[group]..object_end {
                let center = Vec3::new(
                    self.object_center_x[object],
                    self.object_center_y[object],
                    self.object_center_z[object],
                );
                let transform = user_transform
                    * Mat4::from_translation(group_offset)
                    * Mat4::from_translation(center)
                    * spin
                    * Mat4::from_translation(-center);

                point_pool.write_transformed_range_from_base(
                    self.object_start[object],
                    self.object_len[object],
                    transform,
                );
            }
        }
    }

    /// Mean of all object centers, used as the pivot for user rotation.
    pub fn scene_center(&self) -> Vec3 {
        let count = self.object_center_x.len();

        if count == 0 {
            return Vec3::ZERO;
        }

        let sum_x: f32 = self.object_center_x.iter().sum();
        let sum_y: f32 = self.object_center_y.iter().sum();
        let sum_z: f32 = self.object_center_z.iter().sum();
        return Vec3::new(sum_x, sum_y, sum_z) / count as f32;
    }

    fn group_pose(
        &self,
        i: usize,
        anim_tick: u64,
    ) -> (Mat4, Vec3) {
        let spin_angle = angle_at(self.spin_angle[i], self.spin_angle_per_tick[i], anim_tick);
        let spin = match self.transform_kind[i] {
            TRANSFORM_TRANSLATE_X => Mat4::from_rotation_x(spin_angle),
            TRANSFORM_TRANSLATE_Y => Mat4::from_rotation_y(spin_angle),
            TRANSFORM_TRANSLATE_Z => Mat4::from_rotation_z(spin_angle),
            _ => Mat4::from_rotation_x(spin_angle) * Mat4::from_rotation_y(spin_angle),
        };

        if self.transform_kind[i] != TRANSFORM_ORBIT {
            let ticks = anim_tick as f64;
            let offset = Vec3::new(
                (self.offset_x[i] as f64 + self.velocity_x[i] as f64 * ticks) as f32,
                (self.offset_y[i] as f64 + self.velocity_y[i] as f64 * ticks) as f32,
                (self.offset_z[i] as f64 + self.velocity_z[i] as f64 * ticks) as f32,
            );
            return (spin, offset);
        }

        let orbit_angle = angle_at(self.orbit_angle[i], self.orbit_angle_per_tick[i], anim_tick);
        let orbit_tilt = Mat4::from_rotation_z(self.orbit_tilt_z[i])
            * Mat4::from_rotation_y(self.orbit_tilt_y[i])
            * Mat4::from_rotation_x(self.orbit_tilt_x[i]);
        let orbit = orbit_tilt
            * Mat4::from_rotation_y(-orbit_angle)
            * Mat4::from_translation(Vec3::new(self.orbit_radius[i], 0.0, 0.0));
        let tilted_orbit = orbit.transform_point3(Vec3::ZERO);
        let orbit_center = Vec3::new(
            self.orbit_center_x[i],
            self.orbit_center_y[i],
            self.orbit_center_z[i],
        );
        let group_center = Vec3::new(
            self.group_center_x[i],
            self.group_center_y[i],
            self.group_center_z[i],
        );

        return (spin, orbit_center + tilted_orbit - group_center);
    }
}

// f64 keeps the angle exact for long runs. Repeated f32 adds drift with the tick count.
fn angle_at(
    start: f32,
    per_tick: f32,
    anim_tick: u64,
) -> f32 {
    let angle = start as f64 + per_tick as f64 * anim_tick as f64;
    return angle.rem_euclid(TAU as f64) as f32;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_cube_scene(transform: GroupTransform) -> (PolyGroups, PointPool) {
        let mut groups = PolyGroups::new();
        let mut points = PointPool::new();
        let group = groups.add_group(transform);
        for corner in 0..8 {
            let x = (corner & 1) as f32 - 0.5;
            let y = ((corner >> 1) & 1) as f32 - 0.5;
            let z = ((corner >> 2) & 1) as f32 + 2.0;
            points.add_point(WorldPos::new(x, y, z));
        }
        groups.push(group, 0, 8, WorldPos::new(0.0, 0.0, 2.5));
        return (groups, points);
    }

    #[test]
    fn tick_angle_matches_old_accumulated_angle() {
        // The old engine added the per-tick angle in f32 and wrapped at TAU every tick.
        let per_tick = std::f32::consts::PI / 60.0;
        let mut accumulated = 0.0f32;
        for tick in 1..=2_000u64 {
            accumulated = (accumulated + per_tick) % TAU;
            let direct = angle_at(0.0, per_tick, tick);
            let diff = (direct - accumulated).abs();
            assert!(
                diff.min(TAU - diff) < 1e-3,
                "tick {tick}: {direct} vs {accumulated}"
            );
        }
    }

    #[test]
    fn legacy_step_equals_direct_tick() {
        let transform = GroupTransform::rotate_yx_orbit_tilted(
            0.05,
            0.02,
            WorldPos::new(0.0, 0.0, 3.0),
            1.5,
            WorldPos::new(0.3, 0.0, 0.0),
        );
        let (mut groups, mut stepped) = one_cube_scene(transform);
        let mut direct = stepped.clone();
        for _ in 0..37 {
            update_groups_serial(&mut groups, &mut stepped);
        }
        groups.apply_tick(37, Mat4::IDENTITY, &mut direct);
        assert_eq!(stepped.world_x, direct.world_x);
        assert_eq!(stepped.world_z, direct.world_z);
    }

    #[test]
    fn clones_share_static_base_points() {
        let (_, points) = one_cube_scene(GroupTransform::rotate_y_translate(
            0.1,
            WorldPos::new(0.0, 0.0, 0.0),
        ));
        let copy = points.clone();
        assert!(std::sync::Arc::ptr_eq(&points.base_x, &copy.base_x));
    }
}
