# termaster

termaster draws 3D scenes in the terminal. Over SSH, the host renders the frames your next keys
will produce, so a key can show on screen before the network round trip ends.

![Speculation off and on at 250 ms round trip. A key press flashes KEY, and the panel shows key to screen time.](docs/images/speculation-rtt250.gif)

[Full resolution video, 22 s (MP4)](docs/videos/speculation-rtt250.mp4)

## Results at 250 ms round trip

Snake game at 250 ms round trip. Median of 3 runs, 20 s each. The delay comes from
`termaster delay-pipe`, applied in both directions.

| Run | Median key to screen | p95 | p99 | Keys shown from a predicted frame | Wrong frames | Link KB/s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Speculation on | 1.5 ms | 3.6 ms | 4.7 ms | 100% | 0 of about 640 checked | 4307 |
| Speculation off (client, no branches) | 382 ms | 1225 ms | 1434 ms | 0% | 0 of about 250 checked | 137 |
| Plain output, no speculation | 263 ms | 271 ms | 272 ms | n/a | n/a | 331 |

Speculation on sends about 13 times the bytes of plain output. Speculation off is slower than
plain output. The cause is not isolated yet.

The side-by-side video is [docs/videos/speculation-rtt250.mp4](docs/videos/speculation-rtt250.mp4).
The left panel has speculation. The right panel does not. Lag between the panels is the latency.

Linux SSH numbers and the full method are in [docs/input-prediction.md](docs/input-prediction.md).

## Install

Install with Rust. termaster is not on crates.io.

```sh
git clone https://github.com/AghoFru/termaster
cd termaster
cargo install --path . --locked
```

Video export needs `ffmpeg`.

## Quickstart

Run these from the clone. The magnolia scene reads `assets/magnolia.obj` from the current
directory.

```sh
termaster --scene snake                     # play snake
termaster --scene magnolia                  # heavy scene, 390k triangles
termaster connect user@host --scene snake   # play on a host over SSH
termaster export --scene snake --seconds 8 --video snake.gif
```

For `connect`, install termaster on the host too. Use `--remote-bin PATH` if its binary is not
on the `PATH`. `termaster --help` lists every command and flag.

## Play snake

| Key | Action |
| --- | --- |
| Left, Right (or a, d) | Turn the snake |
| Space | Pause or resume |
| q | Quit |

The snake eats the food and grows. Running into itself restarts the game. The game code is in
[src/game/snake.rs](src/game/snake.rs).

## Write your own 3D scene

Add termaster as a path or git dependency. This code spins a torus. The full example, with a
second object, is [examples/minimal_scene.rs](examples/minimal_scene.rs).

```rust
use std::f32::consts::PI;
use termaster::Scene;
use termaster::geometry::TriangleRenderMode;
use termaster::groups::GroupTransform;
use termaster::scene::{SceneGroup, SceneLight, Shape};
use termaster::world::WorldPos;

fn main() -> color_eyre::Result<()> {
    let torus = Shape::Torus {
        center: WorldPos::new(0.0, 0.0, 1.5),
        major_segments: 24,
        minor_segments: 12,
        major_radius: 0.5,
        minor_radius: 0.18,
        triangle_render_mode: TriangleRenderMode::Fill,
    };
    let spin = GroupTransform::rotate_y_translate(PI / 90.0, WorldPos::new(0.0, 0.0, 0.0));
    let light = SceneLight::Directional {
        direction: WorldPos::new(-0.3, -0.8, 0.5),
        intensity: 0.9,
    };
    let scene = Scene {
        groups: vec![SceneGroup { transform: spin, objects: vec![torus] }],
        lights: vec![light],
        caption: None,
    };
    return termaster::run(scene);
}
```

Run the full example with `cargo run --release --example minimal_scene`. A custom scene plays
with the same renderer. Speculation for your own game logic is not public yet. Only the
built-in scenes and the snake game use it.

## What it does

- **Predicts your next key.** The engine renders the states your likely next keys produce. When
  your key matches, it shows that frame at once. A miss renders the frame as usual.
- **Never shows a wrong frame.** Every shown frame matches a fresh render of the same state. The
  tests and the remote benchmark check this.
- **Works over SSH.** The client keeps the game clock and shows the predicted frame locally.
  Plain SSH waits for the host's frame.
- **Simple counts, no machine learning.** The predictor keeps a table of what you pressed
  next, for each key you pressed last. It also tracks how long ago that key was pressed and
  whether you are holding it. It updates the table after each key, and it has no model to train.

## Docs

- [Speculative input prediction](docs/input-prediction.md): design, benchmarks, and limits.
- [Side-by-side video](docs/videos/speculation-rtt250.mp4): made by
  `scripts/compose-speculation-video.py`.

## License

MIT. See [LICENSE](LICENSE).
