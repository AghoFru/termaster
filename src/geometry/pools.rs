use crate::geometry::LightPool;
use crate::geometry::framebuffer::FrameBuffer;
use crate::geometry::lines::line_a_to_b_wire;
use crate::geometry::triangles::fill_triangle;
use crate::points::PointPool;
use glam::Vec3;
use serde::{Deserialize, Serialize};

#[derive(Clone)]
pub struct EdgePool {
    a: Vec<usize>,
    b: Vec<usize>,
}

#[derive(Clone)]
pub struct TrianglePool {
    a: Vec<usize>,
    b: Vec<usize>,
    c: Vec<usize>,
    render_mode: Vec<TriangleRenderMode>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
pub enum TriangleRenderMode {
    Fill,
    #[serde(alias = "Wire")]
    TriangleWire,
    Outline,
}

impl TrianglePool {
    pub fn new() -> Self {
        return Self {
            a: Vec::new(),
            b: Vec::new(),
            c: Vec::new(),
            render_mode: Vec::new(),
        };
    }

    pub fn add_triangle(
        &mut self,
        a: usize,
        b: usize,
        c: usize,
        render_mode: TriangleRenderMode,
    ) {
        self.a.push(a);
        self.b.push(b);
        self.c.push(c);
        self.render_mode.push(render_mode);
    }

    pub fn len(&self) -> usize {
        return self.a.len();
    }

    pub fn is_empty(&self) -> bool {
        return self.a.is_empty();
    }

    pub fn draw(
        &self,
        framebuffer: &mut FrameBuffer,
        point_pool: &PointPool,
        light_pool: &LightPool,
    ) {
        self.draw_range(framebuffer, point_pool, light_pool, 0..self.a.len());
    }

    /// Draws a slice of the triangles, so a caller can stop between slices.
    pub fn draw_range(
        &self,
        framebuffer: &mut FrameBuffer,
        point_pool: &PointPool,
        light_pool: &LightPool,
        range: std::ops::Range<usize>,
    ) {
        for i in range {
            let a = self.a[i];
            let b = self.b[i];
            let c = self.c[i];

            if point_pool.visible[a] == 0
                || point_pool.visible[b] == 0
                || point_pool.visible[c] == 0
            {
                continue;
            }

            match self.render_mode[i] {
                TriangleRenderMode::Fill => {
                    let brightness = triangle_brightness(light_pool, point_pool, a, b, c);

                    fill_triangle(
                        framebuffer,
                        point_pool.screen_x[a] / 2,
                        point_pool.screen_y[a] / 4,
                        point_pool.world_z[a],
                        point_pool.screen_x[b] / 2,
                        point_pool.screen_y[b] / 4,
                        point_pool.world_z[b],
                        point_pool.screen_x[c] / 2,
                        point_pool.screen_y[c] / 4,
                        point_pool.world_z[c],
                        brightness,
                    );
                }
                TriangleRenderMode::TriangleWire => {
                    line_a_to_b_wire(
                        framebuffer,
                        point_pool.screen_x[a],
                        point_pool.screen_y[a],
                        point_pool.screen_x[b],
                        point_pool.screen_y[b],
                    );
                    line_a_to_b_wire(
                        framebuffer,
                        point_pool.screen_x[b],
                        point_pool.screen_y[b],
                        point_pool.screen_x[c],
                        point_pool.screen_y[c],
                    );
                    line_a_to_b_wire(
                        framebuffer,
                        point_pool.screen_x[c],
                        point_pool.screen_y[c],
                        point_pool.screen_x[a],
                        point_pool.screen_y[a],
                    );
                }
                TriangleRenderMode::Outline => {}
            }
        }
    }
}

fn triangle_brightness(
    light_pool: &LightPool,
    point_pool: &PointPool,
    a: usize,
    b: usize,
    c: usize,
) -> u8 {
    let a_pos = Vec3::new(
        point_pool.world_x[a],
        point_pool.world_y[a],
        point_pool.world_z[a],
    );
    let b_pos = Vec3::new(
        point_pool.world_x[b],
        point_pool.world_y[b],
        point_pool.world_z[b],
    );
    let c_pos = Vec3::new(
        point_pool.world_x[c],
        point_pool.world_y[c],
        point_pool.world_z[c],
    );
    let normal = (b_pos - a_pos).cross(c_pos - a_pos);
    let center = (a_pos + b_pos + c_pos) / 3.0;

    return light_pool.brightness(normal, center, center.z);
}

impl EdgePool {
    pub fn new() -> Self {
        return Self {
            a: Vec::new(),
            b: Vec::new(),
        };
    }

    pub fn add_edge(
        &mut self,
        a: usize,
        b: usize,
    ) {
        self.a.push(a);
        self.b.push(b);
    }

    pub fn draw_wire(
        &self,
        framebuffer: &mut FrameBuffer,
        point_pool: &PointPool,
    ) {
        for i in 0..self.a.len() {
            let a = self.a[i];
            let b = self.b[i];

            if point_pool.visible[a] == 0 || point_pool.visible[b] == 0 {
                continue;
            }

            line_a_to_b_wire(
                framebuffer,
                point_pool.screen_x[a],
                point_pool.screen_y[a],
                point_pool.screen_x[b],
                point_pool.screen_y[b],
            );
        }
    }
}
