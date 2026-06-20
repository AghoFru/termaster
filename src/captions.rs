use crate::geometry::FrameBuffer;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SceneCaption {
    Text(String),
    Positioned {
        text: String,
        #[serde(default)]
        anchor: CaptionAnchor,
        #[serde(default)]
        offset: CaptionOffset,
        #[serde(default)]
        layout: CaptionLayout,
    },
}

impl SceneCaption {
    pub fn positioned(
        text: impl Into<String>,
        anchor: CaptionAnchor,
        offset: CaptionOffset,
        layout: CaptionLayout,
    ) -> Self {
        return Self::Positioned {
            text: text.into(),
            anchor,
            offset,
            layout,
        };
    }

    pub fn text(&self) -> &str {
        return match self {
            Self::Text(text) => text,
            Self::Positioned { text, .. } => text,
        };
    }

    pub fn anchor(&self) -> CaptionAnchor {
        return match self {
            Self::Text(_) => CaptionAnchor::Bottom,
            Self::Positioned { anchor, .. } => *anchor,
        };
    }

    pub fn offset(&self) -> CaptionOffset {
        return match self {
            Self::Text(_) => CaptionOffset::default(),
            Self::Positioned { offset, .. } => *offset,
        };
    }

    pub fn layout(&self) -> CaptionLayout {
        return match self {
            Self::Text(_) => CaptionLayout::default(),
            Self::Positioned { layout, .. } => *layout,
        };
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum CaptionAnchor {
    Top,
    Center,
    Bottom,
}

impl Default for CaptionAnchor {
    fn default() -> Self {
        return Self::Bottom;
    }
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct CaptionOffset {
    pub x: i32,
    pub y_height_percent: f32,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct CaptionLayout {
    pub cell_height: f32,
    pub max_width_percent: f32,
}

impl Default for CaptionLayout {
    fn default() -> Self {
        return Self {
            cell_height: 2.0,
            max_width_percent: 0.9,
        };
    }
}

pub fn draw_scene_overlay(
    frame_buffer: &mut FrameBuffer,
    caption: Option<&SceneCaption>,
) {
    if let Some(caption) = caption {
        let text = caption.text();
        let offset = caption.offset();
        let layout = caption.layout();
        let (screen_width, screen_height) = frame_buffer.braille_size();
        let max_width =
            (screen_width as f32 * layout.max_width_percent.clamp(0.1, 1.0)).round() as usize;
        let target_scale = ((layout.cell_height.max(0.25) * 4.0) / 7.0)
            .round()
            .max(1.0) as usize;
        let (lines, scale) = fit_caption_lines(text, target_scale, max_width, screen_height);
        let block_height = caption_block_height(lines.len(), scale);
        let offset_x = offset.x * 2;
        let offset_y =
            (screen_height as f32 * offset.y_height_percent.clamp(-1.0, 1.0)).round() as i32;
        let center_y = match caption.anchor() {
            CaptionAnchor::Top => block_height as i32 / 2 + 4,
            CaptionAnchor::Center => screen_height as i32 / 2,
            CaptionAnchor::Bottom => screen_height as i32 - block_height as i32 / 2 - 4,
        }
        .saturating_add(offset_y);
        let y = (center_y - block_height as i32 / 2)
            .clamp(0, (screen_height.saturating_sub(block_height)) as i32);

        let line_step = (7 * scale + scale.max(1)) as i32;
        for (line_index, line) in lines.iter().enumerate() {
            let (line_width, _) = FrameBuffer::text_size(line, scale);
            let x = ((screen_width as i32 - line_width as i32) / 2 + offset_x)
                .clamp(0, (screen_width.saturating_sub(line_width)) as i32);

            frame_buffer.draw_text(line, x, y + line_index as i32 * line_step, scale);
        }
    }
}

fn fit_caption_lines(
    text: &str,
    target_scale: usize,
    max_width: usize,
    screen_height: usize,
) -> (Vec<String>, usize) {
    for scale in (1..=target_scale.max(1)).rev() {
        let lines = wrap_caption_text(text, max_width, scale);
        let widest = lines
            .iter()
            .map(|line| FrameBuffer::text_size(line, scale).0)
            .max()
            .unwrap_or(0);

        if widest <= max_width && caption_block_height(lines.len(), scale) <= screen_height {
            return (lines, scale);
        }
    }

    return (vec![text.to_string()], 1);
}

fn wrap_caption_text(
    text: &str,
    max_width: usize,
    scale: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();

    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };

        if FrameBuffer::text_size(&candidate, scale).0 <= max_width || current.is_empty() {
            current = candidate;
            continue;
        }

        lines.push(current);
        current = word.to_string();
    }

    if !current.is_empty() {
        lines.push(current);
    }

    if lines.is_empty() {
        lines.push(String::new());
    }

    return lines;
}

fn caption_block_height(
    line_count: usize,
    scale: usize,
) -> usize {
    if line_count == 0 {
        return 0;
    }

    let line_height = 7 * scale;
    let line_gap = scale.max(1);
    return line_count * line_height + (line_count - 1) * line_gap;
}
