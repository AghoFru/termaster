# termaster

termaster draws 3D scenes in the terminal and draws your next frame before you press the key.
Over SSH, a host renders the frames your next keys would produce, and a client next to your
terminal shows the one that matches.

## Install

termaster is not on crates.io. Build it from a clone with Rust installed:

```sh
git clone https://github.com/AghoFru/termaster
cd termaster
cargo install --path . --locked
```

Tested on macOS (Apple silicon) and Linux (x86_64). Video export needs `ffmpeg` on your path.

## Quickstart

Run these from the root of the clone. The magnolia scene reads `assets/magnolia.obj` from the
current directory.

```sh
termaster --scene snake                # 3D snake game
termaster --scene magnolia             # heavy scene, 390k triangles
termaster --help                       # every command and flag
```

Remote play over SSH. Install termaster on the host too, and run the same version on both:

```sh
termaster client --scene snake -- ssh -tt user@host termaster serve
```

Render a video of the game:

```sh
termaster export --scene snake --seconds 8 --video snake.gif
```

![Snake game rendered by termaster export, with a scripted player](docs/images/snake-demo.gif)

## What it does

- **Predicts your next key:** the engine renders the states your likely next keys produce and
  shows one at once when your key matches. A miss renders the frame as usual.
- **Checked for wrong frames:** in the remote benchmark, 0 of 6,978 checked frames differed from
  a fresh render of the same state.
- **Works over SSH:** the client keeps the game clock and shows the predicted frame locally.
  Plain SSH waits for the host's frame.
- **No ML:** the predictor counts how often each key follows the last one.

## Results

Snake over SSH on a clean link, 20 seconds per run, on Linux with a fixed round-trip delay:
at 250 ms, the median key-to-screen time falls from 262 ms to 0.8 ms, and 97% of the keys that
change the game show a predicted frame. The cost is 3 to 10 times the bytes of plain SSH in the
snake game. At 500 ms, the client's 95th percentile is slower than plain SSH.

![Snake over SSH, key to screen latency by round trip](docs/images/snake-ssh-latency.png)

Method, all runs, and limits: [docs/input-prediction.md](docs/input-prediction.md).

## Docs

- [Speculative input prediction](docs/input-prediction.md): design, benchmarks, and limits.

## License

Not set yet.
