use crate::geometry::FrameBuffer;
use crate::sim::state::FrameKey;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use std::fmt::Write;
use std::time::{Duration, Instant};

/// Where finished frames go: the terminal, or a memory sink for the bench.
pub trait Presenter {
    /// Size of the output in terminal cells.
    fn viewport(&mut self) -> (u16, u16);

    /// Shows `frame`, which was rendered for `key`, with `hud` lines on top.
    fn present(
        &mut self,
        key: &FrameKey,
        frame: &FrameBuffer,
        hud: &str,
    ) -> std::io::Result<()>;
}

/// Writes the frame and HUD into one in-memory ratatui buffer, which is the same work the
/// terminal path does before it writes bytes. Nothing reaches stdout.
pub struct SinkPresenter {
    buffer: Buffer,
    pub presents: u64,
}

impl SinkPresenter {
    pub fn new(
        width: u16,
        height: u16,
    ) -> Self {
        return Self {
            buffer: Buffer::empty(Rect::new(0, 0, width, height)),
            presents: 0,
        };
    }
}

impl Presenter for SinkPresenter {
    fn viewport(&mut self) -> (u16, u16) {
        return (self.buffer.area.width, self.buffer.area.height);
    }

    fn present(
        &mut self,
        _key: &FrameKey,
        frame: &FrameBuffer,
        hud: &str,
    ) -> std::io::Result<()> {
        draw_into(&mut self.buffer, frame, hud);
        self.presents += 1;
        return Ok(());
    }
}

pub fn draw_into(
    buffer: &mut Buffer,
    frame: &FrameBuffer,
    hud: &str,
) {
    frame.flush(buffer);
    for (row, line) in hud.lines().enumerate() {
        if row as u16 >= buffer.area.height {
            break;
        }
        buffer.set_string(0, row as u16, line, Style::default());
    }
}

/// Counts presents and ticks per second for the FPS and TPS lines.
pub struct RateCounter {
    window_start: Instant,
    frames: u32,
    ticks: u32,
    pub fps: u32,
    pub tps: u32,
}

impl RateCounter {
    pub fn new() -> Self {
        return Self {
            window_start: Instant::now(),
            frames: 0,
            ticks: 0,
            fps: 0,
            tps: 0,
        };
    }

    pub fn frame(&mut self) {
        self.frames += 1;
        self.roll();
    }

    pub fn tick(&mut self) {
        self.ticks += 1;
        self.roll();
    }

    fn roll(&mut self) {
        if self.window_start.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.fps = self.frames;
        self.tps = self.ticks;
        self.frames = 0;
        self.ticks = 0;
        self.window_start = Instant::now();
    }

    /// Writes the FPS and TPS lines into `out`, reusing its allocation.
    pub fn write_lines(
        &self,
        out: &mut String,
    ) {
        out.clear();
        let _ = write!(out, "FPS: {}\nTPS: {}", self.fps, self.tps);
    }
}
