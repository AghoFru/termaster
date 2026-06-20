use crate::geometry::framebuffer::FrameBuffer;

#[cfg(all(
    target_arch = "x86_64",
    any(
        target_feature = "avx512f",
        target_feature = "avx2",
        target_feature = "sse2"
    )
))]
use std::arch::x86_64::*;

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
use std::arch::aarch64::*;

pub(super) fn fill_triangle(
    framebuffer: &mut FrameBuffer,
    x0: i32,
    y0: i32,
    z0: f32,
    x1: i32,
    y1: i32,
    z1: f32,
    x2: i32,
    y2: i32,
    z2: f32,
    brightness: u8,
) {
    let area = edge_function(x0, y0, x1, y1, x2, y2);

    if area == 0 {
        return;
    }

    let min_x = x0.min(x1).min(x2).max(0);
    let max_x = x0.max(x1).max(x2).min(framebuffer.width as i32 - 1);
    let min_y = y0.min(y1).min(y2).max(0);
    let max_y = y0.max(y1).max(y2).min(framebuffer.height as i32 - 1);

    if min_x > max_x || min_y > max_y {
        return;
    }

    let area_f = area as f32;

    #[cfg(all(target_arch = "x86_64", target_feature = "avx512f"))]
    {
        unsafe {
            let offsets = _mm512_set_ps(
                15.0, 14.0, 13.0, 12.0, 11.0, 10.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0,
                0.0,
            );
            let zero = _mm512_setzero_ps();
            let inv_area = _mm512_set1_ps(1.0 / area_f);
            let z0v = _mm512_set1_ps(z0);
            let z1v = _mm512_set1_ps(z1);
            let z2v = _mm512_set1_ps(z2);

            let e0_dx = _mm512_set1_ps((x2 - x1) as f32);
            let e0_dy = _mm512_set1_ps((y2 - y1) as f32);
            let e1_dx = _mm512_set1_ps((x0 - x2) as f32);
            let e1_dy = _mm512_set1_ps((y0 - y2) as f32);
            let e2_dx = _mm512_set1_ps((x1 - x0) as f32);
            let e2_dy = _mm512_set1_ps((y1 - y0) as f32);

            for y in min_y..=max_y {
                let width = max_x - min_x + 1;
                let simd_width = width / 16 * 16;
                let yv = _mm512_set1_ps(y as f32);
                let py0 = _mm512_sub_ps(yv, _mm512_set1_ps(y1 as f32));
                let py1 = _mm512_sub_ps(yv, _mm512_set1_ps(y2 as f32));
                let py2 = _mm512_sub_ps(yv, _mm512_set1_ps(y0 as f32));

                for offset in (0..simd_width).step_by(16) {
                    let base = min_x + offset;
                    let xv = _mm512_add_ps(_mm512_set1_ps(base as f32), offsets);

                    let w0 = _mm512_sub_ps(
                        _mm512_mul_ps(_mm512_sub_ps(xv, _mm512_set1_ps(x1 as f32)), e0_dy),
                        _mm512_mul_ps(py0, e0_dx),
                    );
                    let w1 = _mm512_sub_ps(
                        _mm512_mul_ps(_mm512_sub_ps(xv, _mm512_set1_ps(x2 as f32)), e1_dy),
                        _mm512_mul_ps(py1, e1_dx),
                    );
                    let w2 = _mm512_sub_ps(
                        _mm512_mul_ps(_mm512_sub_ps(xv, _mm512_set1_ps(x0 as f32)), e2_dy),
                        _mm512_mul_ps(py2, e2_dx),
                    );

                    let mask = if area > 0 {
                        _mm512_cmp_ps_mask(w0, zero, _CMP_GE_OQ)
                            & _mm512_cmp_ps_mask(w1, zero, _CMP_GE_OQ)
                            & _mm512_cmp_ps_mask(w2, zero, _CMP_GE_OQ)
                    } else {
                        _mm512_cmp_ps_mask(w0, zero, _CMP_LE_OQ)
                            & _mm512_cmp_ps_mask(w1, zero, _CMP_LE_OQ)
                            & _mm512_cmp_ps_mask(w2, zero, _CMP_LE_OQ)
                    };

                    if mask == 0 {
                        continue;
                    }

                    let z = _mm512_mul_ps(
                        _mm512_add_ps(
                            _mm512_add_ps(_mm512_mul_ps(z0v, w0), _mm512_mul_ps(z1v, w1)),
                            _mm512_mul_ps(z2v, w2),
                        ),
                        inv_area,
                    );
                    let mut z_lanes = [0.0f32; 16];
                    _mm512_storeu_ps(z_lanes.as_mut_ptr(), z);

                    for lane in 0..16 {
                        if mask & (1 << lane) != 0 {
                            framebuffer.set_lit(
                                base + lane as i32,
                                y,
                                z_lanes[lane],
                                b'#',
                                brightness,
                            );
                        }
                    }
                }

                for x in min_x + simd_width..=max_x {
                    fill_triangle_point(
                        framebuffer,
                        area,
                        area_f,
                        x,
                        y,
                        x0,
                        y0,
                        z0,
                        x1,
                        y1,
                        z1,
                        x2,
                        y2,
                        z2,
                        brightness,
                    );
                }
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
            let offsets = _mm256_set_ps(7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0, 0.0);
            let zero = _mm256_setzero_ps();
            let inv_area = _mm256_set1_ps(1.0 / area_f);
            let z0v = _mm256_set1_ps(z0);
            let z1v = _mm256_set1_ps(z1);
            let z2v = _mm256_set1_ps(z2);

            let e0_dx = _mm256_set1_ps((x2 - x1) as f32);
            let e0_dy = _mm256_set1_ps((y2 - y1) as f32);
            let e1_dx = _mm256_set1_ps((x0 - x2) as f32);
            let e1_dy = _mm256_set1_ps((y0 - y2) as f32);
            let e2_dx = _mm256_set1_ps((x1 - x0) as f32);
            let e2_dy = _mm256_set1_ps((y1 - y0) as f32);

            for y in min_y..=max_y {
                let width = max_x - min_x + 1;
                let simd_width = width / 8 * 8;
                let yv = _mm256_set1_ps(y as f32);
                let py0 = _mm256_sub_ps(yv, _mm256_set1_ps(y1 as f32));
                let py1 = _mm256_sub_ps(yv, _mm256_set1_ps(y2 as f32));
                let py2 = _mm256_sub_ps(yv, _mm256_set1_ps(y0 as f32));

                for offset in (0..simd_width).step_by(8) {
                    let base = min_x + offset;
                    let xv = _mm256_add_ps(_mm256_set1_ps(base as f32), offsets);

                    let w0 = _mm256_sub_ps(
                        _mm256_mul_ps(_mm256_sub_ps(xv, _mm256_set1_ps(x1 as f32)), e0_dy),
                        _mm256_mul_ps(py0, e0_dx),
                    );
                    let w1 = _mm256_sub_ps(
                        _mm256_mul_ps(_mm256_sub_ps(xv, _mm256_set1_ps(x2 as f32)), e1_dy),
                        _mm256_mul_ps(py1, e1_dx),
                    );
                    let w2 = _mm256_sub_ps(
                        _mm256_mul_ps(_mm256_sub_ps(xv, _mm256_set1_ps(x0 as f32)), e2_dy),
                        _mm256_mul_ps(py2, e2_dx),
                    );

                    let inside = if area > 0 {
                        _mm256_and_ps(
                            _mm256_and_ps(
                                _mm256_cmp_ps(w0, zero, _CMP_GE_OQ),
                                _mm256_cmp_ps(w1, zero, _CMP_GE_OQ),
                            ),
                            _mm256_cmp_ps(w2, zero, _CMP_GE_OQ),
                        )
                    } else {
                        _mm256_and_ps(
                            _mm256_and_ps(
                                _mm256_cmp_ps(w0, zero, _CMP_LE_OQ),
                                _mm256_cmp_ps(w1, zero, _CMP_LE_OQ),
                            ),
                            _mm256_cmp_ps(w2, zero, _CMP_LE_OQ),
                        )
                    };
                    let mask = _mm256_movemask_ps(inside);

                    if mask == 0 {
                        continue;
                    }

                    let z = _mm256_mul_ps(
                        _mm256_add_ps(
                            _mm256_add_ps(_mm256_mul_ps(z0v, w0), _mm256_mul_ps(z1v, w1)),
                            _mm256_mul_ps(z2v, w2),
                        ),
                        inv_area,
                    );
                    let mut z_lanes = [0.0f32; 8];
                    _mm256_storeu_ps(z_lanes.as_mut_ptr(), z);

                    for lane in 0..8 {
                        if mask & (1 << lane) != 0 {
                            framebuffer.set_lit(
                                base + lane as i32,
                                y,
                                z_lanes[lane],
                                b'#',
                                brightness,
                            );
                        }
                    }
                }

                for x in min_x + simd_width..=max_x {
                    fill_triangle_point(
                        framebuffer,
                        area,
                        area_f,
                        x,
                        y,
                        x0,
                        y0,
                        z0,
                        x1,
                        y1,
                        z1,
                        x2,
                        y2,
                        z2,
                        brightness,
                    );
                }
            }
        }
        return;
    }

    #[cfg(all(
        target_arch = "x86_64",
        target_feature = "sse2",
        not(any(target_feature = "avx512f", target_feature = "avx2"))
    ))]
    {
        unsafe {
            let offsets = _mm_set_ps(3.0, 2.0, 1.0, 0.0);
            let zero = _mm_setzero_ps();
            let inv_area = _mm_set1_ps(1.0 / area_f);
            let z0v = _mm_set1_ps(z0);
            let z1v = _mm_set1_ps(z1);
            let z2v = _mm_set1_ps(z2);

            let e0_dx = _mm_set1_ps((x2 - x1) as f32);
            let e0_dy = _mm_set1_ps((y2 - y1) as f32);
            let e1_dx = _mm_set1_ps((x0 - x2) as f32);
            let e1_dy = _mm_set1_ps((y0 - y2) as f32);
            let e2_dx = _mm_set1_ps((x1 - x0) as f32);
            let e2_dy = _mm_set1_ps((y1 - y0) as f32);

            for y in min_y..=max_y {
                let width = max_x - min_x + 1;
                let simd_width = width / 4 * 4;
                let yv = _mm_set1_ps(y as f32);
                let py0 = _mm_sub_ps(yv, _mm_set1_ps(y1 as f32));
                let py1 = _mm_sub_ps(yv, _mm_set1_ps(y2 as f32));
                let py2 = _mm_sub_ps(yv, _mm_set1_ps(y0 as f32));

                for offset in (0..simd_width).step_by(4) {
                    let base = min_x + offset;
                    let xv = _mm_add_ps(_mm_set1_ps(base as f32), offsets);

                    let w0 = _mm_sub_ps(
                        _mm_mul_ps(_mm_sub_ps(xv, _mm_set1_ps(x1 as f32)), e0_dy),
                        _mm_mul_ps(py0, e0_dx),
                    );
                    let w1 = _mm_sub_ps(
                        _mm_mul_ps(_mm_sub_ps(xv, _mm_set1_ps(x2 as f32)), e1_dy),
                        _mm_mul_ps(py1, e1_dx),
                    );
                    let w2 = _mm_sub_ps(
                        _mm_mul_ps(_mm_sub_ps(xv, _mm_set1_ps(x0 as f32)), e2_dy),
                        _mm_mul_ps(py2, e2_dx),
                    );

                    let inside = if area > 0 {
                        _mm_and_ps(
                            _mm_and_ps(_mm_cmpge_ps(w0, zero), _mm_cmpge_ps(w1, zero)),
                            _mm_cmpge_ps(w2, zero),
                        )
                    } else {
                        _mm_and_ps(
                            _mm_and_ps(_mm_cmple_ps(w0, zero), _mm_cmple_ps(w1, zero)),
                            _mm_cmple_ps(w2, zero),
                        )
                    };
                    let mask = _mm_movemask_ps(inside);

                    if mask == 0 {
                        continue;
                    }

                    let z = _mm_mul_ps(
                        _mm_add_ps(
                            _mm_add_ps(_mm_mul_ps(z0v, w0), _mm_mul_ps(z1v, w1)),
                            _mm_mul_ps(z2v, w2),
                        ),
                        inv_area,
                    );
                    let mut z_lanes = [0.0f32; 4];
                    _mm_storeu_ps(z_lanes.as_mut_ptr(), z);

                    for lane in 0..4 {
                        if mask & (1 << lane) != 0 {
                            framebuffer.set_lit(
                                base + lane as i32,
                                y,
                                z_lanes[lane],
                                b'#',
                                brightness,
                            );
                        }
                    }
                }

                for x in min_x + simd_width..=max_x {
                    fill_triangle_point(
                        framebuffer,
                        area,
                        area_f,
                        x,
                        y,
                        x0,
                        y0,
                        z0,
                        x1,
                        y1,
                        z1,
                        x2,
                        y2,
                        z2,
                        brightness,
                    );
                }
            }
        }
        return;
    }

    #[cfg(not(all(
        target_arch = "x86_64",
        any(
            target_feature = "avx512f",
            target_feature = "avx2",
            target_feature = "sse2"
        )
    )))]
    {
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                fill_triangle_point(
                    framebuffer,
                    area,
                    area_f,
                    x,
                    y,
                    x0,
                    y0,
                    z0,
                    x1,
                    y1,
                    z1,
                    x2,
                    y2,
                    z2,
                    brightness,
                );
            }
        }
    }
}

fn fill_triangle_point(
    framebuffer: &mut FrameBuffer,
    area: i64,
    area_f: f32,
    x: i32,
    y: i32,
    x0: i32,
    y0: i32,
    z0: f32,
    x1: i32,
    y1: i32,
    z1: f32,
    x2: i32,
    y2: i32,
    z2: f32,
    brightness: u8,
) {
    let w0 = edge_function(x1, y1, x2, y2, x, y);
    let w1 = edge_function(x2, y2, x0, y0, x, y);
    let w2 = edge_function(x0, y0, x1, y1, x, y);

    let inside = if area > 0 {
        w0 >= 0 && w1 >= 0 && w2 >= 0
    } else {
        w0 <= 0 && w1 <= 0 && w2 <= 0
    };

    if !inside {
        return;
    }

    let z = z0 * (w0 as f32 / area_f) + z1 * (w1 as f32 / area_f) + z2 * (w2 as f32 / area_f);

    framebuffer.set_lit(x, y, z, b'#', brightness);
}

fn edge_function(
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
) -> i64 {
    return (x2 - x0) as i64 * (y1 - y0) as i64 - (y2 - y0) as i64 * (x1 - x0) as i64;
}
