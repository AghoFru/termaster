use ratatui::buffer::Buffer;
use ratatui::style::{Color, Style};
use std::io::Write;
use std::path::Path;

pub struct FrameBuffer {
    pub(super) width: u16,
    pub(super) height: u16,
    cells: Vec<u8>,
    brightness: Vec<u8>,
    depth: Vec<f32>,
}

impl FrameBuffer {
    pub fn new() -> Self {
        return Self {
            width: 0,
            height: 0,
            cells: Vec::new(),
            brightness: Vec::new(),
            depth: Vec::new(),
        };
    }

    pub fn resize(
        &mut self,
        width: u16,
        height: u16,
    ) {
        self.width = width;
        self.height = height;
        self.cells.resize(width as usize * height as usize, 0);
        self.brightness.resize(width as usize * height as usize, 0);
        self.depth
            .resize(width as usize * height as usize, f32::INFINITY);
    }

    /// Glyph byte and brightness of every cell, row by row: two bytes per cell.
    pub fn write_cells(
        &self,
        out: &mut Vec<u8>,
    ) {
        out.clear();
        out.reserve(self.cells.len() * 2);
        for (cell, light) in self.cells.iter().zip(&self.brightness) {
            out.push(*cell);
            out.push(*light);
        }
    }

    /// Rebuilds a frame from `write_cells` output. Fails when the size does not match.
    pub fn from_cells(
        width: u16,
        height: u16,
        data: &[u8],
    ) -> Option<FrameBuffer> {
        let count = width as usize * height as usize;
        if data.len() != count * 2 {
            return None;
        }
        let mut frame = FrameBuffer::new();
        frame.resize(width, height);
        for (i, pair) in data.as_chunks::<2>().0.iter().enumerate() {
            frame.cells[i] = pair[0];
            frame.brightness[i] = pair[1];
        }
        return Some(frame);
    }

    pub fn size(&self) -> (u16, u16) {
        return (self.width, self.height);
    }

    /// True when both buffers would show the same picture. Depth is not compared.
    pub fn same_image(
        &self,
        other: &FrameBuffer,
    ) -> bool {
        return self.width == other.width
            && self.height == other.height
            && self.cells == other.cells
            && self.brightness == other.brightness;
    }

    pub fn clear(&mut self) {
        self.cells.fill(0);
        self.brightness.fill(0);
        self.depth.fill(f32::INFINITY);
    }

    pub fn set(
        &mut self,
        x: i32,
        y: i32,
        z: f32,
        byte: u8,
    ) {
        self.set_lit(x, y, z, byte, 255);
    }

    pub fn set_lit(
        &mut self,
        x: i32,
        y: i32,
        z: f32,
        byte: u8,
        brightness: u8,
    ) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }

        let index = y as usize * self.width as usize + x as usize;

        if z >= self.depth[index] {
            return;
        }

        self.depth[index] = z;
        self.cells[index] = byte_to_braille(byte);
        self.brightness[index] = brightness;
    }

    pub fn set_braille(
        &mut self,
        x: i32,
        y: i32,
    ) {
        if x < 0 || y < 0 {
            return;
        }

        let cell_x = x as usize / 2;
        let cell_y = y as usize / 4;

        if cell_x >= self.width as usize || cell_y >= self.height as usize {
            return;
        }

        let sub_x = x as usize % 2;
        let sub_y = y as usize % 4;
        let bit_index = sub_y + sub_x * 4;
        let index = cell_y * self.width as usize + cell_x;

        self.cells[index] |= BRAILLE_DOTS[bit_index];
        self.brightness[index] = 255;
    }

    pub fn flush(
        &self,
        buf: &mut Buffer,
    ) {
        let style = Style::default();
        let height = self.height.min(buf.area.height);
        let width = self.width.min(buf.area.width);

        for y in 0..height {
            let start = y as usize * self.width as usize;
            let end = start + width as usize;
            let row: String = self.cells[start..end]
                .iter()
                .map(|cell| {
                    if *cell == 0 {
                        ' '
                    } else {
                        char::from_u32(BRAILLE_BASE + *cell as u32).unwrap_or(' ')
                    }
                })
                .collect();
            for (x, ch) in row.chars().enumerate() {
                let index = y as usize * self.width as usize + x;
                let brightness = self.brightness[index];
                let style = if brightness == 0 {
                    style
                } else {
                    Style::default().fg(Color::Rgb(brightness, brightness, brightness))
                };
                buf[(x as u16, y)].set_char(ch).set_style(style);
            }
        }
    }

    pub fn braille_size(&self) -> (usize, usize) {
        return (self.width as usize * 2, self.height as usize * 4);
    }

    pub fn text_size(
        text: &str,
        scale: usize,
    ) -> (usize, usize) {
        let glyph_w = 5usize;
        let glyph_h = 7usize;
        let scale = scale.max(1);
        let spacing = 1usize;
        let text_width = text.chars().count() * (glyph_w * scale + spacing).saturating_sub(spacing);

        return (text_width, glyph_h * scale);
    }

    pub fn draw_text(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        scale: usize,
    ) {
        let glyph_w = 5usize;
        let scale = scale.max(1);
        let spacing = 1usize;
        let mut x = x;

        for ch in text.chars() {
            self.draw_char(x, y, ch, scale);
            x += (glyph_w * scale + spacing) as i32;
        }
    }

    fn draw_char(
        &mut self,
        x: i32,
        y: i32,
        ch: char,
        scale: usize,
    ) {
        let glyph = glyph(ch);

        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..5 {
                if bits.as_bytes()[col] == b'1' {
                    self.draw_scaled_dot(x + (col * scale) as i32, y + (row * scale) as i32, scale);
                }
            }
        }
    }

    fn draw_scaled_dot(
        &mut self,
        x: i32,
        y: i32,
        scale: usize,
    ) {
        for dot_y in 0..scale {
            for dot_x in 0..scale {
                self.set_braille(x + dot_x as i32, y + dot_y as i32);
            }
        }
    }

    pub fn write_ppm(
        &self,
        path: impl AsRef<Path>,
        pixel_scale: usize,
    ) -> std::io::Result<()> {
        let pixel_scale = pixel_scale.max(1);
        let width = self.width as usize * 2 * pixel_scale;
        let height = self.height as usize * 4 * pixel_scale;
        let mut pixels = vec![0u8; width * height * 3];

        for cell_y in 0..self.height as usize {
            for cell_x in 0..self.width as usize {
                let cell = self.cells[cell_y * self.width as usize + cell_x];
                let brightness = self.brightness[cell_y * self.width as usize + cell_x];

                for sub_y in 0..4 {
                    for sub_x in 0..2 {
                        let bit_index = sub_y + sub_x * 4;

                        if cell & BRAILLE_DOTS[bit_index] == 0 {
                            continue;
                        }

                        let pixel_x = (cell_x * 2 + sub_x) * pixel_scale;
                        let pixel_y = (cell_y * 4 + sub_y) * pixel_scale;

                        for y in pixel_y..pixel_y + pixel_scale {
                            for x in pixel_x..pixel_x + pixel_scale {
                                let index = (y * width + x) * 3;
                                pixels[index] = brightness;
                                pixels[index + 1] = brightness;
                                pixels[index + 2] = brightness;
                            }
                        }
                    }
                }
            }
        }

        let mut file = std::fs::File::create(path)?;
        write!(file, "P6\n{} {}\n255\n", width, height)?;
        file.write_all(&pixels)?;
        return Ok(());
    }
}

fn glyph(ch: char) -> [&'static str; 7] {
    match ch.to_ascii_lowercase() {
        'a' => [
            "01110", "10001", "10001", "11111", "10001", "10001", "10001",
        ],
        'b' => [
            "11110", "10001", "10001", "11110", "10001", "10001", "11110",
        ],
        'c' => [
            "01111", "10000", "10000", "10000", "10000", "10000", "01111",
        ],
        'd' => [
            "11110", "10001", "10001", "10001", "10001", "10001", "11110",
        ],
        'e' => [
            "11111", "10000", "10000", "11110", "10000", "10000", "11111",
        ],
        'f' => [
            "11111", "10000", "10000", "11110", "10000", "10000", "10000",
        ],
        'g' => [
            "01111", "10000", "10000", "10111", "10001", "10001", "01111",
        ],
        'h' => [
            "10001", "10001", "10001", "11111", "10001", "10001", "10001",
        ],
        'i' => [
            "11111", "00100", "00100", "00100", "00100", "00100", "11111",
        ],
        'j' => [
            "00111", "00010", "00010", "00010", "00010", "10010", "01100",
        ],
        'k' => [
            "10001", "10010", "10100", "11000", "10100", "10010", "10001",
        ],
        'l' => [
            "10000", "10000", "10000", "10000", "10000", "10000", "11111",
        ],
        'm' => [
            "10001", "11011", "10101", "10101", "10001", "10001", "10001",
        ],
        'n' => [
            "10001", "11001", "10101", "10011", "10001", "10001", "10001",
        ],
        'o' => [
            "01110", "10001", "10001", "10001", "10001", "10001", "01110",
        ],
        'p' => [
            "11110", "10001", "10001", "11110", "10000", "10000", "10000",
        ],
        'q' => [
            "01110", "10001", "10001", "10001", "10101", "10010", "01101",
        ],
        'r' => [
            "11110", "10001", "10001", "11110", "10100", "10010", "10001",
        ],
        's' => [
            "01111", "10000", "10000", "01110", "00001", "00001", "11110",
        ],
        't' => [
            "11111", "00100", "00100", "00100", "00100", "00100", "00100",
        ],
        'u' => [
            "10001", "10001", "10001", "10001", "10001", "10001", "01110",
        ],
        'v' => [
            "10001", "10001", "10001", "10001", "10001", "01010", "00100",
        ],
        'w' => [
            "10001", "10001", "10001", "10101", "10101", "10101", "01010",
        ],
        'x' => [
            "10001", "10001", "01010", "00100", "01010", "10001", "10001",
        ],
        'y' => [
            "10001", "10001", "01010", "00100", "00100", "00100", "00100",
        ],
        'z' => [
            "11111", "00001", "00010", "00100", "01000", "10000", "11111",
        ],
        ':' => [
            "00000", "00100", "00100", "00000", "00100", "00100", "00000",
        ],
        '!' => [
            "00100", "00100", "00100", "00100", "00100", "00000", "00100",
        ],
        '(' => [
            "00010", "00100", "01000", "01000", "01000", "00100", "00010",
        ],
        ')' => [
            "01000", "00100", "00010", "00010", "00010", "00100", "01000",
        ],
        ' ' => [
            "00000", "00000", "00000", "00000", "00000", "00000", "00000",
        ],
        _ => [
            "11111", "00001", "00010", "00100", "00100", "00000", "00100",
        ],
    }
}

// Braille dot layout inside one terminal cell:
//
// ⠁ dot 1 = x0 y0    ⠈ dot 4 = x1 y0
// ⠂ dot 2 = x0 y1    ⠐ dot 5 = x1 y1
// ⠄ dot 3 = x0 y2    ⠠ dot 6 = x1 y2
// ⡀ dot 7 = x0 y3    ⢀ dot 8 = x1 y3
const BRAILLE_BASE: u32 = 0x2800;
const BRAILLE_DOTS: [u8; 8] = [
    0x01, // ⠁
    0x02, // ⠂
    0x04, // ⠄
    0x40, // ⡀
    0x08, // ⠈
    0x10, // ⠐
    0x20, // ⠠
    0x80, // ⢀
];

fn byte_to_braille(byte: u8) -> u8 {
    match byte {
        b' ' => 0,
        _ => 0xff, // ⣿
    }
}
