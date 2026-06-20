use crate::world::WorldPos;
use glam::Vec3;

pub const LIGHT_DIRECTIONAL: u8 = 0;
pub const LIGHT_POINT: u8 = 1;
pub const LIGHT_SPOT: u8 = 2;

#[derive(Clone)]
pub struct LightPool {
    kind: Vec<u8>,
    pos_x: Vec<f32>,
    pos_y: Vec<f32>,
    pos_z: Vec<f32>,
    dir_x: Vec<f32>,
    dir_y: Vec<f32>,
    dir_z: Vec<f32>,
    intensity: Vec<f32>,
    radius: Vec<f32>,
    inner_cos: Vec<f32>,
    outer_cos: Vec<f32>,
}

impl LightPool {
    pub fn new() -> Self {
        return Self {
            kind: Vec::new(),
            pos_x: Vec::new(),
            pos_y: Vec::new(),
            pos_z: Vec::new(),
            dir_x: Vec::new(),
            dir_y: Vec::new(),
            dir_z: Vec::new(),
            intensity: Vec::new(),
            radius: Vec::new(),
            inner_cos: Vec::new(),
            outer_cos: Vec::new(),
        };
    }

    pub fn add_directional(
        &mut self,
        direction: WorldPos,
        intensity: f32,
    ) {
        let direction = normalize_or(direction, Vec3::new(0.0, -1.0, -1.0));
        self.push(
            LIGHT_DIRECTIONAL,
            Vec3::ZERO,
            direction,
            intensity,
            0.0,
            0.0,
            0.0,
        );
    }

    pub fn add_point(
        &mut self,
        position: WorldPos,
        intensity: f32,
        radius: f32,
    ) {
        self.push(
            LIGHT_POINT,
            Vec3::new(position.x, position.y, position.z),
            Vec3::ZERO,
            intensity,
            radius.max(0.001),
            0.0,
            0.0,
        );
    }

    pub fn add_spot(
        &mut self,
        position: WorldPos,
        direction: WorldPos,
        intensity: f32,
        radius: f32,
        inner_angle: f32,
        outer_angle: f32,
    ) {
        let direction = normalize_or(direction, Vec3::new(0.0, 0.0, 1.0));
        let inner_cos = inner_angle.cos();
        let outer_cos = outer_angle.cos();

        self.push(
            LIGHT_SPOT,
            Vec3::new(position.x, position.y, position.z),
            direction,
            intensity,
            radius.max(0.001),
            inner_cos.max(outer_cos),
            outer_cos.min(inner_cos),
        );
    }

    fn push(
        &mut self,
        kind: u8,
        position: Vec3,
        direction: Vec3,
        intensity: f32,
        radius: f32,
        inner_cos: f32,
        outer_cos: f32,
    ) {
        self.kind.push(kind);
        self.pos_x.push(position.x);
        self.pos_y.push(position.y);
        self.pos_z.push(position.z);
        self.dir_x.push(direction.x);
        self.dir_y.push(direction.y);
        self.dir_z.push(direction.z);
        self.intensity.push(intensity.max(0.0));
        self.radius.push(radius);
        self.inner_cos.push(inner_cos);
        self.outer_cos.push(outer_cos);
    }

    pub fn brightness(
        &self,
        normal: Vec3,
        center: Vec3,
        depth: f32,
    ) -> u8 {
        const AMBIENT: f32 = 0.18;
        const DEPTH_FOG_DENSITY: f32 = 0.045;

        let normal = normal.normalize_or_zero();
        let mut brightness = AMBIENT;

        for i in 0..self.kind.len() {
            brightness += match self.kind[i] {
                LIGHT_DIRECTIONAL => self.directional(i, normal),
                LIGHT_POINT => self.point(i, normal, center),
                LIGHT_SPOT => self.spot(i, normal, center),
                _ => 0.0,
            };
        }

        let fog = 1.0 / (1.0 + depth.max(0.0) * DEPTH_FOG_DENSITY);
        return (brightness * fog).clamp(0.0, 1.0).mul_add(255.0, 0.0) as u8;
    }

    fn directional(
        &self,
        i: usize,
        normal: Vec3,
    ) -> f32 {
        let light_dir = Vec3::new(-self.dir_x[i], -self.dir_y[i], -self.dir_z[i]);
        return normal.dot(light_dir).max(0.0) * self.intensity[i];
    }

    fn point(
        &self,
        i: usize,
        normal: Vec3,
        center: Vec3,
    ) -> f32 {
        let light_pos = Vec3::new(self.pos_x[i], self.pos_y[i], self.pos_z[i]);
        let to_light = light_pos - center;
        let distance2 = to_light.length_squared();

        if distance2 <= f32::EPSILON {
            return self.intensity[i];
        }

        let radius2 = self.radius[i] * self.radius[i];
        let attenuation = (1.0 - distance2 / radius2).clamp(0.0, 1.0);
        let diffuse = normal.dot(to_light * distance2.sqrt().recip()).max(0.0);
        return diffuse * attenuation * self.intensity[i];
    }

    fn spot(
        &self,
        i: usize,
        normal: Vec3,
        center: Vec3,
    ) -> f32 {
        let light_pos = Vec3::new(self.pos_x[i], self.pos_y[i], self.pos_z[i]);
        let to_light = light_pos - center;
        let distance2 = to_light.length_squared();

        if distance2 <= f32::EPSILON {
            return self.intensity[i];
        }

        let surface_to_light = to_light * distance2.sqrt().recip();
        let light_to_surface = -surface_to_light;
        let spot_dir = Vec3::new(self.dir_x[i], self.dir_y[i], self.dir_z[i]);
        let cone = light_to_surface.dot(spot_dir);

        if cone <= self.outer_cos[i] {
            return 0.0;
        }

        let radius2 = self.radius[i] * self.radius[i];
        let attenuation = (1.0 - distance2 / radius2).clamp(0.0, 1.0);
        let cone_blend =
            ((cone - self.outer_cos[i]) / (self.inner_cos[i] - self.outer_cos[i])).clamp(0.0, 1.0);
        let diffuse = normal.dot(surface_to_light).max(0.0);
        return diffuse * cone_blend * attenuation * self.intensity[i];
    }
}

fn normalize_or(
    direction: WorldPos,
    fallback: Vec3,
) -> Vec3 {
    let direction = Vec3::new(direction.x, direction.y, direction.z);

    if direction.length_squared() <= f32::EPSILON {
        return fallback.normalize();
    }

    return direction.normalize();
}
