use crate::world::{CameraPos, WorldPos};
use glam::Mat4;
#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
use std::arch::aarch64::*;
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "avx512f"),
    all(target_arch = "x86_64", target_feature = "avx2")
))]
use std::arch::x86_64::*;
use std::sync::Arc;

pub const NEAR: f32 = 0.1;
const VISIBLE: u8 = 1;
const HIDDEN: u8 = 0;
/// Static base positions sit behind `Arc`, so a clone shares the mesh and copies only the
/// per-frame arrays.
#[derive(Clone)]
pub struct PointPool {
    pub base_x: Arc<Vec<f32>>,
    pub base_y: Arc<Vec<f32>>,
    pub base_z: Arc<Vec<f32>>,

    pub world_x: Vec<f32>,
    pub world_y: Vec<f32>,
    pub world_z: Vec<f32>,

    pub screen_x: Vec<i32>,
    pub screen_y: Vec<i32>,
    pub visible: Vec<u8>,
}

impl PointPool {
    pub fn new() -> Self {
        return Self {
            base_x: Arc::new(Vec::new()),
            base_y: Arc::new(Vec::new()),
            base_z: Arc::new(Vec::new()),

            world_x: Vec::new(),
            world_y: Vec::new(),
            world_z: Vec::new(),

            screen_x: Vec::new(),
            screen_y: Vec::new(),

            visible: Vec::new(),
        };
    }
    pub fn add_point(
        &mut self,
        point: WorldPos,
    ) {
        Arc::make_mut(&mut self.base_x).push(point.x);
        Arc::make_mut(&mut self.base_y).push(point.y);
        Arc::make_mut(&mut self.base_z).push(point.z);

        self.world_x.push(point.x);
        self.world_y.push(point.y);
        self.world_z.push(point.z);

        self.screen_x.push(0);
        self.screen_y.push(0);

        self.visible.push(VISIBLE);
    }
    pub fn add_points<const N: usize>(
        &mut self,
        points: [WorldPos; N],
    ) {
        for point in points {
            Arc::make_mut(&mut self.base_x).push(point.x);
            Arc::make_mut(&mut self.base_y).push(point.y);
            Arc::make_mut(&mut self.base_z).push(point.z);

            self.world_x.push(point.x);
            self.world_y.push(point.y);
            self.world_z.push(point.z);

            self.screen_x.push(0);
            self.screen_y.push(0);

            self.visible.push(VISIBLE);
        }
    }

    pub fn world_to_screen(
        &mut self,
        camera_pos: CameraPos,
        screen_width: f32,
        screen_height: f32,
    ) {
        let half_w = screen_width / 2.0;
        let half_h = screen_height / 2.0;

        #[cfg(all(
            target_arch = "x86_64",
            target_feature = "avx512f",
            target_feature = "avx512bw"
        ))]
        {
            unsafe {
                let simd_len = self.world_x.len() / 16 * 16;

                let cam_x = _mm512_set1_ps(camera_pos.x);
                let cam_y = _mm512_set1_ps(camera_pos.y);
                let cam_z = _mm512_set1_ps(camera_pos.z);
                let near = _mm512_set1_ps(NEAR);
                let one = _mm512_set1_ps(1.0);
                let half_w_v = _mm512_set1_ps(half_w);
                let half_h_v = _mm512_set1_ps(half_h);
                let zero_i = _mm512_setzero_si512();

                for i in (0..simd_len).step_by(16) {
                    let x = _mm512_loadu_ps(self.world_x.as_ptr().add(i));
                    let y = _mm512_loadu_ps(self.world_y.as_ptr().add(i));
                    let z = _mm512_sub_ps(_mm512_loadu_ps(self.world_z.as_ptr().add(i)), cam_z);
                    let visible = _mm512_cmp_ps_mask(z, near, _CMP_GT_OQ);
                    let scale = _mm512_div_ps(one, z);

                    let sx = _mm512_add_ps(
                        _mm512_mul_ps(_mm512_mul_ps(_mm512_sub_ps(x, cam_x), scale), half_w_v),
                        half_w_v,
                    );
                    let sy = _mm512_add_ps(
                        _mm512_mul_ps(_mm512_mul_ps(_mm512_sub_ps(cam_y, y), scale), half_h_v),
                        half_h_v,
                    );

                    let sx = _mm512_mask_blend_epi32(visible, zero_i, _mm512_cvttps_epi32(sx));
                    let sy = _mm512_mask_blend_epi32(visible, zero_i, _mm512_cvttps_epi32(sy));

                    _mm512_storeu_si512(self.screen_x.as_mut_ptr().add(i) as *mut __m512i, sx);
                    _mm512_storeu_si512(self.screen_y.as_mut_ptr().add(i) as *mut __m512i, sy);

                    let vis_ff = _mm_movm_epi8(visible);
                    let vis_01 = _mm_and_si128(vis_ff, _mm_set1_epi8(1));
                    _mm_storeu_si128(self.visible.as_mut_ptr().add(i) as *mut __m128i, vis_01);
                }

                for i in simd_len..self.world_x.len() {
                    let z = self.world_z[i] - camera_pos.z;

                    if z <= NEAR {
                        self.screen_x[i] = 0;
                        self.screen_y[i] = 0;
                        self.visible[i] = HIDDEN;
                        continue;
                    }

                    let scale = 1.0 / z;
                    self.screen_x[i] =
                        ((self.world_x[i] - camera_pos.x) * scale * half_w + half_w) as i32;
                    self.screen_y[i] =
                        ((camera_pos.y - self.world_y[i]) * scale * half_h + half_h) as i32;
                    self.visible[i] = VISIBLE;
                }
            }
            return;
        }

        // AVX-512 implies AVX2. Only one x86_64 path may compile, or the second is dead code.
        #[cfg(all(
            target_arch = "x86_64",
            target_feature = "avx2",
            not(all(target_feature = "avx512f", target_feature = "avx512bw"))
        ))]
        {
            unsafe {
                let simd_len = self.world_x.len() / 8 * 8;

                let cam_x = _mm256_set1_ps(camera_pos.x);
                let cam_y = _mm256_set1_ps(camera_pos.y);
                let cam_z = _mm256_set1_ps(camera_pos.z);
                let near = _mm256_set1_ps(NEAR);
                let one = _mm256_set1_ps(1.0);
                let half_w_v = _mm256_set1_ps(half_w);
                let half_h_v = _mm256_set1_ps(half_h);
                let zero_i = _mm256_setzero_si256();

                for i in (0..simd_len).step_by(8) {
                    let x = _mm256_loadu_ps(self.world_x.as_ptr().add(i));
                    let y = _mm256_loadu_ps(self.world_y.as_ptr().add(i));
                    let z = _mm256_sub_ps(_mm256_loadu_ps(self.world_z.as_ptr().add(i)), cam_z);
                    let visible = _mm256_cmp_ps(z, near, _CMP_GT_OQ);
                    let scale = _mm256_div_ps(one, z);

                    let sx = _mm256_add_ps(
                        _mm256_mul_ps(_mm256_mul_ps(_mm256_sub_ps(x, cam_x), scale), half_w_v),
                        half_w_v,
                    );
                    let sy = _mm256_add_ps(
                        _mm256_mul_ps(_mm256_mul_ps(_mm256_sub_ps(cam_y, y), scale), half_h_v),
                        half_h_v,
                    );

                    let sx = _mm256_blendv_epi8(
                        zero_i,
                        _mm256_cvttps_epi32(sx),
                        _mm256_castps_si256(visible),
                    );
                    let sy = _mm256_blendv_epi8(
                        zero_i,
                        _mm256_cvttps_epi32(sy),
                        _mm256_castps_si256(visible),
                    );

                    _mm256_storeu_si256(self.screen_x.as_mut_ptr().add(i) as *mut __m256i, sx);
                    _mm256_storeu_si256(self.screen_y.as_mut_ptr().add(i) as *mut __m256i, sy);

                    let mask = _mm256_movemask_ps(visible);
                    for lane in 0..8 {
                        self.visible[i + lane] = ((mask >> lane) & 1) as u8;
                    }
                }

                for i in simd_len..self.world_x.len() {
                    let z = self.world_z[i] - camera_pos.z;

                    if z <= NEAR {
                        self.screen_x[i] = 0;
                        self.screen_y[i] = 0;
                        self.visible[i] = HIDDEN;
                        continue;
                    }

                    let scale = 1.0 / z;
                    self.screen_x[i] =
                        ((self.world_x[i] - camera_pos.x) * scale * half_w + half_w) as i32;
                    self.screen_y[i] =
                        ((camera_pos.y - self.world_y[i]) * scale * half_h + half_h) as i32;
                    self.visible[i] = VISIBLE;
                }
            }
            return;
        }

        #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
        {
            unsafe {
                let simd_len = self.world_x.len() / 4 * 4;

                let cam_x = vdupq_n_f32(camera_pos.x);
                let cam_y = vdupq_n_f32(camera_pos.y);
                let cam_z = vdupq_n_f32(camera_pos.z);
                let near = vdupq_n_f32(NEAR);
                let one = vdupq_n_f32(1.0);
                let half_w_v = vdupq_n_f32(half_w);
                let half_h_v = vdupq_n_f32(half_h);
                let zero_i = vdupq_n_s32(0);

                for i in (0..simd_len).step_by(4) {
                    let x = vld1q_f32(self.world_x.as_ptr().add(i));
                    let y = vld1q_f32(self.world_y.as_ptr().add(i));
                    let z = vsubq_f32(vld1q_f32(self.world_z.as_ptr().add(i)), cam_z);
                    let visible = vcgtq_f32(z, near);
                    let scale = vdivq_f32(one, z);

                    let sx = vaddq_f32(
                        vmulq_f32(vmulq_f32(vsubq_f32(x, cam_x), scale), half_w_v),
                        half_w_v,
                    );
                    let sy = vaddq_f32(
                        vmulq_f32(vmulq_f32(vsubq_f32(cam_y, y), scale), half_h_v),
                        half_h_v,
                    );

                    let sx = vbslq_s32(visible, vcvtq_s32_f32(sx), zero_i);
                    let sy = vbslq_s32(visible, vcvtq_s32_f32(sy), zero_i);

                    vst1q_s32(self.screen_x.as_mut_ptr().add(i), sx);
                    vst1q_s32(self.screen_y.as_mut_ptr().add(i), sy);

                    let vis16 = vmovn_u32(vshrq_n_u32(visible, 31));
                    let vis8 = vmovn_u16(vcombine_u16(vis16, vdup_n_u16(0)));
                    let packed = vreinterpret_u32_u8(vis8);
                    vst1_lane_u32(self.visible.as_mut_ptr().add(i) as *mut u32, packed, 0);
                }

                for i in simd_len..self.world_x.len() {
                    let z = self.world_z[i] - camera_pos.z;

                    if z <= NEAR {
                        self.screen_x[i] = 0;
                        self.screen_y[i] = 0;
                        self.visible[i] = HIDDEN;
                        continue;
                    }

                    let scale = 1.0 / z;
                    self.screen_x[i] =
                        ((self.world_x[i] - camera_pos.x) * scale * half_w + half_w) as i32;
                    self.screen_y[i] =
                        ((camera_pos.y - self.world_y[i]) * scale * half_h + half_h) as i32;
                    self.visible[i] = VISIBLE;
                }
            }
            return;
        }

        #[cfg(not(any(
            all(
                target_arch = "x86_64",
                target_feature = "avx512f",
                target_feature = "avx512bw"
            ),
            all(target_arch = "x86_64", target_feature = "avx2"),
            all(target_arch = "aarch64", target_feature = "neon")
        )))]
        {
            for i in 0..self.world_x.len() {
                let z = self.world_z[i] - camera_pos.z;

                if z <= NEAR {
                    self.screen_x[i] = 0;
                    self.screen_y[i] = 0;
                    self.visible[i] = HIDDEN;
                    continue;
                }

                let scale = 1.0 / z;
                self.screen_x[i] =
                    ((self.world_x[i] - camera_pos.x) * scale * half_w + half_w) as i32;
                self.screen_y[i] =
                    ((camera_pos.y - self.world_y[i]) * scale * half_h + half_h) as i32;
                self.visible[i] = VISIBLE;
            }
        }
    }

    pub fn write_transformed_range_from_base(
        &mut self,
        start: usize,
        len: usize,
        transform: Mat4,
    ) {
        let m = transform.to_cols_array();
        self.write_transformed_range_from_base_matrix(start, len, &m);
    }

    pub fn write_transformed_range_from_base_matrix(
        &mut self,
        start: usize,
        len: usize,
        m: &[f32; 16],
    ) {
        let end = start + len;

        #[cfg(all(target_arch = "x86_64", target_feature = "avx512f"))]
        {
            unsafe {
                let simd_end = start + len / 16 * 16;

                let m00 = _mm512_set1_ps(m[0]);
                let m01 = _mm512_set1_ps(m[4]);
                let m02 = _mm512_set1_ps(m[8]);
                let m03 = _mm512_set1_ps(m[12]);
                let m10 = _mm512_set1_ps(m[1]);
                let m11 = _mm512_set1_ps(m[5]);
                let m12 = _mm512_set1_ps(m[9]);
                let m13 = _mm512_set1_ps(m[13]);
                let m20 = _mm512_set1_ps(m[2]);
                let m21 = _mm512_set1_ps(m[6]);
                let m22 = _mm512_set1_ps(m[10]);
                let m23 = _mm512_set1_ps(m[14]);

                for i in (start..simd_end).step_by(16) {
                    let x = _mm512_loadu_ps(self.base_x.as_ptr().add(i));
                    let y = _mm512_loadu_ps(self.base_y.as_ptr().add(i));
                    let z = _mm512_loadu_ps(self.base_z.as_ptr().add(i));

                    let nx = _mm512_add_ps(
                        _mm512_add_ps(_mm512_mul_ps(x, m00), _mm512_mul_ps(y, m01)),
                        _mm512_add_ps(_mm512_mul_ps(z, m02), m03),
                    );
                    let ny = _mm512_add_ps(
                        _mm512_add_ps(_mm512_mul_ps(x, m10), _mm512_mul_ps(y, m11)),
                        _mm512_add_ps(_mm512_mul_ps(z, m12), m13),
                    );
                    let nz = _mm512_add_ps(
                        _mm512_add_ps(_mm512_mul_ps(x, m20), _mm512_mul_ps(y, m21)),
                        _mm512_add_ps(_mm512_mul_ps(z, m22), m23),
                    );

                    _mm512_storeu_ps(self.world_x.as_mut_ptr().add(i), nx);
                    _mm512_storeu_ps(self.world_y.as_mut_ptr().add(i), ny);
                    _mm512_storeu_ps(self.world_z.as_mut_ptr().add(i), nz);
                }

                for i in simd_end..end {
                    self.write_transformed_point_from_base_matrix(i, m);
                }
            }
            return;
        }

        #[cfg(all(
            target_arch = "x86_64",
            target_feature = "avx2",
            not(target_feature = "avx512f")
        ))]
        {
            unsafe {
                let simd_end = start + len / 8 * 8;

                let m00 = _mm256_set1_ps(m[0]);
                let m01 = _mm256_set1_ps(m[4]);
                let m02 = _mm256_set1_ps(m[8]);
                let m03 = _mm256_set1_ps(m[12]);
                let m10 = _mm256_set1_ps(m[1]);
                let m11 = _mm256_set1_ps(m[5]);
                let m12 = _mm256_set1_ps(m[9]);
                let m13 = _mm256_set1_ps(m[13]);
                let m20 = _mm256_set1_ps(m[2]);
                let m21 = _mm256_set1_ps(m[6]);
                let m22 = _mm256_set1_ps(m[10]);
                let m23 = _mm256_set1_ps(m[14]);

                for i in (start..simd_end).step_by(8) {
                    let x = _mm256_loadu_ps(self.base_x.as_ptr().add(i));
                    let y = _mm256_loadu_ps(self.base_y.as_ptr().add(i));
                    let z = _mm256_loadu_ps(self.base_z.as_ptr().add(i));

                    let nx = _mm256_add_ps(
                        _mm256_add_ps(_mm256_mul_ps(x, m00), _mm256_mul_ps(y, m01)),
                        _mm256_add_ps(_mm256_mul_ps(z, m02), m03),
                    );
                    let ny = _mm256_add_ps(
                        _mm256_add_ps(_mm256_mul_ps(x, m10), _mm256_mul_ps(y, m11)),
                        _mm256_add_ps(_mm256_mul_ps(z, m12), m13),
                    );
                    let nz = _mm256_add_ps(
                        _mm256_add_ps(_mm256_mul_ps(x, m20), _mm256_mul_ps(y, m21)),
                        _mm256_add_ps(_mm256_mul_ps(z, m22), m23),
                    );

                    _mm256_storeu_ps(self.world_x.as_mut_ptr().add(i), nx);
                    _mm256_storeu_ps(self.world_y.as_mut_ptr().add(i), ny);
                    _mm256_storeu_ps(self.world_z.as_mut_ptr().add(i), nz);
                }

                for i in simd_end..end {
                    self.write_transformed_point_from_base_matrix(i, m);
                }
            }
            return;
        }

        #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
        {
            unsafe {
                let simd_end = start + len / 4 * 4;

                let m00 = vdupq_n_f32(m[0]);
                let m01 = vdupq_n_f32(m[4]);
                let m02 = vdupq_n_f32(m[8]);
                let m03 = vdupq_n_f32(m[12]);
                let m10 = vdupq_n_f32(m[1]);
                let m11 = vdupq_n_f32(m[5]);
                let m12 = vdupq_n_f32(m[9]);
                let m13 = vdupq_n_f32(m[13]);
                let m20 = vdupq_n_f32(m[2]);
                let m21 = vdupq_n_f32(m[6]);
                let m22 = vdupq_n_f32(m[10]);
                let m23 = vdupq_n_f32(m[14]);

                for i in (start..simd_end).step_by(4) {
                    let x = vld1q_f32(self.base_x.as_ptr().add(i));
                    let y = vld1q_f32(self.base_y.as_ptr().add(i));
                    let z = vld1q_f32(self.base_z.as_ptr().add(i));

                    let nx = vaddq_f32(
                        vaddq_f32(vmulq_f32(x, m00), vmulq_f32(y, m01)),
                        vaddq_f32(vmulq_f32(z, m02), m03),
                    );
                    let ny = vaddq_f32(
                        vaddq_f32(vmulq_f32(x, m10), vmulq_f32(y, m11)),
                        vaddq_f32(vmulq_f32(z, m12), m13),
                    );
                    let nz = vaddq_f32(
                        vaddq_f32(vmulq_f32(x, m20), vmulq_f32(y, m21)),
                        vaddq_f32(vmulq_f32(z, m22), m23),
                    );

                    vst1q_f32(self.world_x.as_mut_ptr().add(i), nx);
                    vst1q_f32(self.world_y.as_mut_ptr().add(i), ny);
                    vst1q_f32(self.world_z.as_mut_ptr().add(i), nz);
                }

                for i in simd_end..end {
                    self.write_transformed_point_from_base_matrix(i, m);
                }
            }
            return;
        }

        #[cfg(not(any(
            all(target_arch = "x86_64", target_feature = "avx512f"),
            all(target_arch = "x86_64", target_feature = "avx2"),
            all(target_arch = "aarch64", target_feature = "neon")
        )))]
        {
            for i in start..end {
                self.write_transformed_point_from_base_matrix(i, m);
            }
        }
    }

    fn write_transformed_point_from_base_matrix(
        &mut self,
        index: usize,
        m: &[f32; 16],
    ) {
        let x = self.base_x[index];
        let y = self.base_y[index];
        let z = self.base_z[index];

        self.world_x[index] = x * m[0] + y * m[4] + z * m[8] + m[12];
        self.world_y[index] = x * m[1] + y * m[5] + z * m[9] + m[13];
        self.world_z[index] = x * m[2] + y * m[6] + z * m[10] + m[14];
    }
}
