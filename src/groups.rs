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

    spin_transform: Vec<Mat4>,
    group_offset_x: Vec<f32>,
    group_offset_y: Vec<f32>,
    group_offset_z: Vec<f32>,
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
            spin_transform: Vec::new(),
            group_offset_x: Vec::new(),
            group_offset_y: Vec::new(),
            group_offset_z: Vec::new(),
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

        self.spin_transform.push(Mat4::IDENTITY);
        self.group_offset_x.push(0.0);
        self.group_offset_y.push(0.0);
        self.group_offset_z.push(0.0);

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

    pub fn group_count(&self) -> usize {
        return self.group_object_start.len();
    }
}

pub fn update_groups_serial(
    groups: &mut PolyGroups,
    point_pool: &mut PointPool,
) {
    advance_group_state(groups);
    build_group_transform_outputs(groups);
    apply_group_transforms(groups, point_pool);
}

fn advance_group_state(groups: &mut PolyGroups) {
    for i in 0..groups.group_count() {
        advance_group_state_scalar(groups, i);
    }
}

fn advance_group_state_scalar(
    groups: &mut PolyGroups,
    i: usize,
) {
    groups.spin_angle[i] = (groups.spin_angle[i] + groups.spin_angle_per_tick[i]) % TAU;
    groups.orbit_angle[i] = (groups.orbit_angle[i] + groups.orbit_angle_per_tick[i]) % TAU;
    groups.offset_x[i] += groups.velocity_x[i];
    groups.offset_y[i] += groups.velocity_y[i];
    groups.offset_z[i] += groups.velocity_z[i];
}

fn build_group_transform_outputs(groups: &mut PolyGroups) {
    for i in 0..groups.group_count() {
        build_group_transform_output_scalar(groups, i);
    }
}

fn build_group_transform_output_scalar(
    groups: &mut PolyGroups,
    i: usize,
) {
    groups.spin_transform[i] = match groups.transform_kind[i] {
        TRANSFORM_TRANSLATE_X => Mat4::from_rotation_x(groups.spin_angle[i]),
        TRANSFORM_TRANSLATE_Y => Mat4::from_rotation_y(groups.spin_angle[i]),
        TRANSFORM_TRANSLATE_Z => Mat4::from_rotation_z(groups.spin_angle[i]),
        _ => {
            Mat4::from_rotation_x(groups.spin_angle[i])
                * Mat4::from_rotation_y(groups.spin_angle[i])
        }
    };

    if groups.transform_kind[i] == TRANSFORM_TRANSLATE
        || groups.transform_kind[i] == TRANSFORM_TRANSLATE_X
        || groups.transform_kind[i] == TRANSFORM_TRANSLATE_Y
        || groups.transform_kind[i] == TRANSFORM_TRANSLATE_Z
    {
        groups.group_offset_x[i] = groups.offset_x[i];
        groups.group_offset_y[i] = groups.offset_y[i];
        groups.group_offset_z[i] = groups.offset_z[i];
        return;
    }

    let orbit_tilt = Mat4::from_rotation_z(groups.orbit_tilt_z[i])
        * Mat4::from_rotation_y(groups.orbit_tilt_y[i])
        * Mat4::from_rotation_x(groups.orbit_tilt_x[i]);
    let orbit = orbit_tilt
        * Mat4::from_rotation_y(-groups.orbit_angle[i])
        * Mat4::from_translation(Vec3::new(groups.orbit_radius[i], 0.0, 0.0));
    let tilted_orbit = orbit.transform_point3(Vec3::ZERO);

    groups.group_offset_x[i] = groups.orbit_center_x[i] + tilted_orbit.x - groups.group_center_x[i];
    groups.group_offset_y[i] = groups.orbit_center_y[i] + tilted_orbit.y - groups.group_center_y[i];
    groups.group_offset_z[i] = groups.orbit_center_z[i] + tilted_orbit.z - groups.group_center_z[i];
}

fn apply_group_transforms(
    groups: &PolyGroups,
    point_pool: &mut PointPool,
) {
    for group in 0..groups.group_count() {
        let group_offset = Vec3::new(
            groups.group_offset_x[group],
            groups.group_offset_y[group],
            groups.group_offset_z[group],
        );
        let object_end = groups.group_object_start[group] + groups.group_object_len[group];

        for object in groups.group_object_start[group]..object_end {
            let center = Vec3::new(
                groups.object_center_x[object],
                groups.object_center_y[object],
                groups.object_center_z[object],
            );
            let transform = Mat4::from_translation(group_offset)
                * Mat4::from_translation(center)
                * groups.spin_transform[group]
                * Mat4::from_translation(-center);

            point_pool.write_transformed_range_from_base(
                groups.object_start[object],
                groups.object_len[object],
                transform,
            );
        }
    }
}
