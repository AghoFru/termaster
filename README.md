# termaster

termaster is a terminal app that draws 3D scenes and a small 3D snake game. It renders the frames
for the keys you are likely to press next, so a key that is predicted right shows at once.
It can also run over SSH. A host renders predicted frames ahead of time, and a client next to
your terminal shows the one that matches your key.

## How it works

The engine tracks the exact state of the scene: the camera, the animation tick, and the game.
While you wait, worker threads render the states your next keys would produce. When a key
arrives and a finished frame matches the new state, termaster shows that frame at once. When no
frame matches, it renders the frame as usual. It never shows a frame for a state that is not the
real state.

## Install

termaster is not on crates.io. Build it from a clone with Rust installed:

```bash
git clone https://github.com/AghoFru/termaster
cd termaster
cargo install --path . --locked
```

This installs the `termaster` command.

## Usage

Run the command from the root of the clone. The magnolia scene loads `assets/magnolia.obj`
from the current directory. `termaster --help` lists every command.

```bash
termaster                    # torus field
termaster --scene donut
termaster --scene magnolia   # heavy scene, 390k triangles
termaster --scene snake      # 3D snake game
termaster export --scene snake --seconds 8 --video snake.gif   # render a video of the game
```

![Snake game rendered by termaster export, with a scripted player](docs/images/snake-demo.gif)

The scene name comes only from `--scene`. Scene names are not accepted as bare words.

Keys: Left and Right turn the scene. Up and Down tilt it. `w` and `s` move it nearer and
farther, and `a` and `d` move it sideways. Space pauses, and `q` quits. In the snake game, Left
and Right (or `a` and `d`) turn the snake.

Useful flags:

- `--hud` shows the hit share and latency of the last keys.
- `--no-predict` runs the plain engine, which renders each state when it arrives.
- `--workers N` sets the number of speculative render threads. The default is the core count
  minus 2, up to 6.

## Remote play over SSH

Install termaster on the host too. Then run the client on your machine, with the SSH command
that starts the host:

```bash
termaster client --scene snake -- ssh -tt user@host termaster serve
```

The host and the client must run the same termaster version, because the client simulates the
game to know the real state.

## Results

These numbers come from [docs/input-prediction.md](docs/input-prediction.md), Measurement 4.
The method is real OpenSSH over a loopback link with a fixed delay (netem), 20 seconds per arm,
on Linux x86_64. The delay is the round trip (RTT). Latency is the time from the key press to
the frame on the terminal's screen.

Snake, clean link, median and 95th percentile latency (ms), and the share of keys shown from a
predicted frame:

| RTT | Plain SSH | termaster client | Keys shown from a predicted frame |
| ---: | ---: | ---: | ---: |
| 100 | 109.9 / 117.9 | 0.6 / 1.2 | 98% |
| 250 | 261.8 / 269.8 | 0.8 / 1.3 | 97% |

![Snake over SSH, key to screen latency by round trip](docs/images/snake-ssh-latency.png)

The trade-offs are real:

- The client sends about 3 to 10 times the bytes of plain SSH in the snake game. This matters on a
  slow link.
- At RTT 500 the client is slower than plain SSH on the clean link for the snake game (95th
  percentile 1574.4 ms against 521.6 ms), and on every row with 5 ms jitter and 1% packet loss.
- Wrong frames: 0 in 6,978 checked frames, and 0 desyncs.
- Terminal benchmarks do not include GPU paint or display scan-out, which add about one display
  refresh to every arm.

Without SSH, the same idea in the local terminal cuts the median key-to-screen time on the heavy
scene from 35.6 ms to 2.9 ms. That is `bench-e2e` in Measurement 2 of the same doc.

## More

- [docs/input-prediction.md](docs/input-prediction.md): the design, the benchmarks, and the limits.
