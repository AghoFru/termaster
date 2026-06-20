use crate::geometry::framebuffer::FrameBuffer;

pub fn line_a_to_b_wire(
    framebuffer: &mut FrameBuffer,
    mut x0: i32,
    mut y0: i32,
    x1: i32,
    y1: i32,
) {
    let Some((cx0, cy0, cx1, cy1)) = clip_braille_line(framebuffer, x0, y0, x1, y1) else {
        return;
    };

    x0 = cx0;
    y0 = cy0;
    let x1 = cx1;
    let y1 = cy1;

    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;

    loop {
        framebuffer.set_braille(x0, y0);

        if x0 == x1 && y0 == y1 {
            break;
        }

        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

fn clip_braille_line(
    framebuffer: &FrameBuffer,
    mut x0: i32,
    mut y0: i32,
    mut x1: i32,
    mut y1: i32,
) -> Option<(i32, i32, i32, i32)> {
    if framebuffer.width == 0 || framebuffer.height == 0 {
        return None;
    }

    let max_x = framebuffer.width as i32 * 2 - 1;
    let max_y = framebuffer.height as i32 * 4 - 1;
    let mut code0 = braille_out_code(x0, y0, max_x, max_y);
    let mut code1 = braille_out_code(x1, y1, max_x, max_y);

    loop {
        if code0 | code1 == 0 {
            return Some((x0, y0, x1, y1));
        }
        if code0 & code1 != 0 {
            return None;
        }

        let out_code = if code0 != 0 { code0 } else { code1 };
        let (x, y) = if out_code & OUT_TOP != 0 {
            if y1 == y0 {
                return None;
            }
            (lerp_clip_i32(x0, x1, 0 - y0, y1 - y0), 0)
        } else if out_code & OUT_BOTTOM != 0 {
            if y1 == y0 {
                return None;
            }
            (lerp_clip_i32(x0, x1, max_y - y0, y1 - y0), max_y)
        } else if out_code & OUT_RIGHT != 0 {
            if x1 == x0 {
                return None;
            }
            (max_x, lerp_clip_i32(y0, y1, max_x - x0, x1 - x0))
        } else {
            if x1 == x0 {
                return None;
            }
            (0, lerp_clip_i32(y0, y1, 0 - x0, x1 - x0))
        };

        if out_code == code0 {
            x0 = x;
            y0 = y;
            code0 = braille_out_code(x0, y0, max_x, max_y);
        } else {
            x1 = x;
            y1 = y;
            code1 = braille_out_code(x1, y1, max_x, max_y);
        }
    }
}

fn lerp_clip_i32(
    a: i32,
    b: i32,
    num: i32,
    den: i32,
) -> i32 {
    let value = a as i64 + (b as i64 - a as i64) * num as i64 / den as i64;
    return value.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
}

const OUT_LEFT: u8 = 1;
const OUT_RIGHT: u8 = 2;
const OUT_TOP: u8 = 4;
const OUT_BOTTOM: u8 = 8;

fn braille_out_code(
    x: i32,
    y: i32,
    max_x: i32,
    max_y: i32,
) -> u8 {
    let mut code = 0;
    if x < 0 {
        code |= OUT_LEFT;
    } else if x > max_x {
        code |= OUT_RIGHT;
    }
    if y < 0 {
        code |= OUT_TOP;
    } else if y > max_y {
        code |= OUT_BOTTOM;
    }
    return code;
}
