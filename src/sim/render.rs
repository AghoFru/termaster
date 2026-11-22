use crate::captions::{SceneCaption, draw_scene_overlay};
use crate::game::scene::place_snake;
use crate::geometry::{EdgePool, FrameBuffer, LightPool, TrianglePool};
use crate::groups::PolyGroups;
use crate::points::PointPool;
use crate::scene::{SceneFile, build_runtime_scene};
use crate::sim::state::FrameKey;
use crate::world::CameraPos;
use glam::Vec3;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Triangles drawn between two checks of the cancel flag.
const CANCEL_CHECK_TRIANGLES: usize = 4096;

/// The read-only part of a scene. Every renderer shares one copy through `Arc`.
pub struct SceneStatic {
    groups: PolyGroups,
    edges: EdgePool,
    triangles: TrianglePool,
    lights: LightPool,
    caption: Option<SceneCaption>,
    pivot: Vec3,
    points: PointPool,
}

impl SceneStatic {
    pub fn new(
        points: PointPool,
        edges: EdgePool,
        triangles: TrianglePool,
        groups: PolyGroups,
        lights: LightPool,
        caption: Option<SceneCaption>,
    ) -> Arc<Self> {
        let pivot = groups.scene_center();
        return Arc::new(Self {
            groups,
            edges,
            triangles,
            lights,
            caption,
            pivot,
            points,
        });
    }

    pub fn from_scene_file(scene: &SceneFile) -> color_eyre::Result<Arc<Self>> {
        let (points, edges, triangles, groups, lights) = build_runtime_scene(scene)?;
        return Ok(Self::new(
            points,
            edges,
            triangles,
            groups,
            lights,
            scene.caption.clone(),
        ));
    }

    pub fn triangle_count(&self) -> usize {
        return self.triangles.len();
    }

    pub fn point_count(&self) -> usize {
        return self.points.base_x.len();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderOutcome {
    Done,
    Cancelled,
}

/// Per-thread scratch for rendering. The base mesh is shared, the projected arrays are not.
pub struct Renderer {
    scene: Arc<SceneStatic>,
    points: PointPool,
}

impl Renderer {
    pub fn new(scene: Arc<SceneStatic>) -> Self {
        let points = scene.points.clone();
        return Self { scene, points };
    }

    /// Renders the frame for `key`. Stops early, between triangle slices, when `cancel` is set.
    pub fn render(
        &mut self,
        key: &FrameKey,
        frame: &mut FrameBuffer,
        cancel: &AtomicBool,
    ) -> RenderOutcome {
        let scene = &*self.scene;
        match &key.state.snake {
            Some(snake) => place_snake(&scene.groups, snake, key.state.anim_tick, &mut self.points),
            None => {
                let transform = key.state.user_transform(scene.pivot);
                scene
                    .groups
                    .apply_tick(key.state.anim_tick, transform, &mut self.points);
            }
        }

        let origin = CameraPos {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let screen_width = key.width as f32 * 2.0;
        let screen_height = key.height as f32 * 4.0;
        self.points
            .world_to_screen(origin, screen_width, screen_height);
        frame.resize(key.width, key.height);
        frame.clear();

        let total = scene.triangles.len();
        let mut start = 0;
        while start < total {
            if cancel.load(Ordering::Relaxed) {
                return RenderOutcome::Cancelled;
            }
            let end = (start + CANCEL_CHECK_TRIANGLES).min(total);
            scene
                .triangles
                .draw_range(frame, &self.points, &scene.lights, start..end);
            start = end;
        }
        scene.edges.draw_wire(frame, &self.points);
        draw_scene_overlay(frame, scene.caption.as_ref());
        return RenderOutcome::Done;
    }
}
