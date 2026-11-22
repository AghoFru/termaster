# Speculative input prediction

Termaster renders frames for the likely next inputs before they arrive. When a real key
arrives and a finished frame matches the new state, the engine shows that frame at once.
When no frame matches, the engine renders the frame as before. The engine never shows a frame
for a state that is not the real state.

The same idea runs at three levels, each measured on its own:

1. In process: worker threads render the likely next states, and the engine presents the
   matching one. Measured by `bench-predict`.
2. In a terminal: the real app in a pseudo-terminal, read by a terminal emulator core.
   Measured by `bench-e2e`.
3. Over SSH: a host renders the likely next states one round trip ahead and sends them to a
   small client next to the terminal. Measured by `bench-remote`.

## Controls

| Key | Action |
|---|---|
| Left, Right | Turn the scene (yaw, 5 degree steps, wraps after a full turn) |
| Up, Down | Tilt the scene (pitch, 5 degree steps, limit +-60 degrees) |
| w, s | Move the scene nearer or farther (limit +-12 steps) |
| a, d | Move the scene sideways (limit +-16 steps) |
| space | Pause or resume the animation |
| q | Quit |

In the snake game (`--scene snake`), Left and Right (or a and d) turn the snake. Space
pauses, q quits.

Flags:

- `--no-predict` uses the plain engine. `--plain-loop on-change` makes it render only when the
  state changes.
- `--hud` shows the prediction line (hit or miss of the last key, its latency, the hit share,
  the render estimate, the cache, and the jobs).
- `--workers N` sets the speculative pool size (default: cores minus 2, at most 6).
- `--record FILE` saves the keys of a live session as a trace. `--trace FILE` replays a
  trace in the benches and in `export`.
- `--frame-id` writes the state version in the last cells of each frame, for `bench-e2e`.

## Design

### 1. State that is cheap to copy

`WorldState` (src/sim/state.rs) holds the whole dynamic state of one tick: the animation tick,
the pause flag, four integer camera steps, and the snake game state when the game runs. It is
144 bytes, `Copy`, and has no heap data. A test keeps it at 192 bytes or less.

The group transforms were state that `update_groups` changed in place. They are now a pure
function of the animation tick (`PolyGroups::apply_tick`). The angle is computed in f64 from
the tick, so a speculative copy needs only the tick, not the group arrays.

The static mesh is shared. `PointPool` keeps its base positions behind `Arc`, so a clone
copies only the per-frame arrays. `SceneStatic` (src/sim/render.rs) holds the groups, the
triangles, the edges, the lights, and the base points, and every render thread shares one
copy through `Arc`.

Every state field is an integer. Equal input sequences give bit-equal states, so the engine
compares states exactly. A full yaw turn returns to an equal state and can hit the cache.

### 2. Inputs take effect when they arrive

A key changes the state the moment it arrives. The tick (32 ms) only advances the animation.
The plain engine uses the same rule, so both engines show the same states and only the
render timing differs.

### 3. Predictor

`Predictor` (src/sim/predictor.rs) is a count model of the first key in each tick window:
P(next outcome | last key, ticks since that key, hold length). The outcome is "no key" or
one of the 11 actions. The context buckets separate a fresh press from a held key, so the
model learns the key-repeat delay and the repeat rate. It has priors for "no key" and
"same key", it learns online, and it halves a row when the row passes 256 counts. There is no
ML dependency.

### 4. Merging

The planner applies each action to the state and compares the results. Actions with the same
effect merge into one branch, and their probabilities add. Examples: Up at the pitch limit
gives the same state as no key. Yaw then tick gives the same state as tick then yaw. A
paused tick gives the same state.

### 5. Budget scheduler

`Planner::plan` (src/sim/plan.rs) expands the futures window by window, with a beam of at
most 16 hypotheses and at most 48 branches and 12 windows (the local engine uses 4, the
remote host up to 12). Each branch carries its deadline
window. The list is sorted by window first (the next tick's outcomes first), then by input
branches before tick branches, then by probability. The "no key" chain is always in the list
as a fallback, because a key near a tick boundary can land in either window and a missed
tick frame is a visible stall.

`admit` simulates the worker lanes with the measured render time (an exponential average)
and admits a branch only when a lane can start it before its deadline. A fixed pool of
worker threads renders the admitted branches. The job queue holds one job per worker, so at
most two jobs per worker are in flight. All frame buffers are allocated at start: the cache
size plus two per worker plus one.

Each real input or tick replans from the confirmed state. Jobs for states that are no longer
in the plan get a cancel flag. A worker checks the flag every 4096 triangles, so wrong work
stops early (preemption). When a worker finishes, the engine fills the free lane at once.

### 6. Hit path and frame cache

`FrameCache` (src/sim/cache.rs) is a fixed-size LRU of finished frames. The key is the full
`FrameKey`: the state and the viewport size. A lookup compares the full key, never only a
hash, so a frame for another state cannot come back.

Each time the engine thread wakes, it applies every due tick and every queued key in time
order, and then presents once. After a slow miss, it skips the states that are already old,
as the plain engine does. Without this rule, a run of misses under key repeat rendered each
old state in turn and fell behind (p99 latency 356 ms at a forced 20% hit rate).

When the state changes, the engine looks up the frame for the new key:

- Hit: a finished frame exists. The engine presents it, then replans.
- In flight: a worker renders this exact key. The engine waits for it.
- Miss: the engine replans first, so the workers start on the next tick, then it renders
  the frame on its own thread and presents it.

Replanning touches planned frames from the least to the most urgent, so the most urgent frame
is the newest in the LRU.

### 7. The snake game

`--scene snake` is a small 3D game on the normal engine path (src/game). The snake moves on a
12 by 12 wrapping grid, one cell every 6 ticks (192 ms). Its segments are filled spheres, the
food is a spinning torus, and the floor is a grid of line segments. A chase camera follows the
head. Left and Right turn relative to the current heading. The turn applies at the next move,
but the camera turns at once, so a key changes the picture on the next frame. A second press
of the same turn before the move changes nothing, and the planner merges it. Eating grows the
snake. Running into itself restarts the game.

The game state is part of `WorldState`, so speculation, the cache, and `export` work as for
the other scenes. `export --scene snake` renders a video of the scripted player.

The scripted player (src/game/player.rs) plays like a person. After each move it picks a safe
turn toward the food. It presses after a reaction time of 60 to 185 ms, and one press in ten
is late (200 to 260 ms) and lands one move later. On a tie it takes the turn half the time, as
on a staircase path. Some presses are double taps, and a few are random turns. In 60 s it
presses 200 keys (one every 9.6 ticks), scores 43, and crashes 3 times.

### Tests

- Predictor: probabilities sum to 1, a held key is learned, a fresh press and a held key
  give different predictions, counts stay bounded.
- Merging: equal effects merge, commuting paths merge, the idle fallback is always planned.
- Scheduler: ranking by window, deadline and lane admission, job and plan bounds.
- Never a wrong frame: the engine runs a key trace with the predictor, with a perfect
  predictor, and with every guess forced wrong. A checking presenter renders its own
  reference for each presented state and compares the images. Every frame must match, and the
  final camera must equal the camera from the trace.
- Game: moves and wraps, a repeated turn is a no-op, eating grows, a crash restarts, equal
  seeds give equal games, and the scripted player scores and presses often.
- Remote: the cell diff round-trips and rejects bad input, messages over the size limit fail,
  the client skips login noise before the host marker, and a long-shown frame stays
  available as a diff base. The end-to-end join maps keys to the first frame that holds them.

## Measurement 1: in process (`bench-predict`)

`cargo run --release -- bench-predict` replays a seeded, human-like key trace in real time
with no terminal output. Each arm runs in its own child process, so CPU and memory are per
arm. Frames go to an in-memory ratatui buffer, which is the same work the terminal path does
before it writes bytes.

The trace has idle gaps, short taps, and held keys with a 220 to 300 ms repeat delay and a
repeat every 30 to 36 ms, which is close to a terminal key repeat.

Arms:

- `plain-spin`: the plain engine with the original render loop, which renders again at
  once also when nothing changed.
- `plain`: the plain engine that sleeps until the state changes. This is a stronger baseline.
- `predict`: speculation with the learned predictor.
- `perfect`: speculation with the true next key from the trace.
- `forced-N`: the true branches are kept with N% chance and replaced by a wrong state of the
  same cost otherwise.

Measures:

- Input-to-frame latency: from the time the key event enters the engine's channel to the
  time the first frame that holds the key is in the in-memory ratatui buffer. No terminal
  takes part. Keys that change nothing (at a limit) are not counted.
- Frame time: the time between frames that advance the animation. A pause resets it, so a
  paused scene does not count as a long frame. A skipped tick does count.
- Hit share: hits divided by the key presses that changed the state.
- CPU cores: process CPU time divided by wall time.
- RSS: resident memory at the end of the run.

### Results

These rows are from commit 88d36f8, before the snake game. Release build, Apple M1 Ultra (aarch64, NEON paths). Viewport 200x56 cells.
One 20 s trace, seed 1, with 226 key events. 53 of them press a key at its limit and change
nothing, so latency and hit share use the other 173. Tick 32 ms, 6 speculative workers. The
Mac ran other work at the same time (load average 5 to 6 on 20 cores).

| Scene | Triangles | One frame on one core |
|---|---|---|
| donut (light) | 1,024 | 0.10 ms |
| magnolia (heavy) | 389,632 | 8.6 ms |
| torus-field-large (heaviest, 12x12x12 tori) | 995,328 | 20.5 ms |

Latency is input-to-frame in ms. Frame time is in ms (ideal: 32). Hit share is for key
presses that changed the state. CPU is in cores. RSS is in MB.

| Scene | Arm | Latency p50 / p95 / p99 | Frame p99 / max | Hit share | CPU | RSS |
|---|---|---|---|---|---|---|
| donut | plain-spin | 0.2 / 0.3 / 0.4 | 36.6 / 36.9 | n/a | 0.99 | 3 |
| donut | plain | 0.8 / 1.7 / 3.0 | 40.1 / 42.0 | n/a | 0.03 | 3 |
| donut | predict | 0.4 / 1.1 / 1.6 | 40.8 / 43.2 | 94% | 0.06 | 8 |
| donut | perfect | 0.4 / 1.1 / 2.2 | 40.1 / 40.8 | 99% | 0.04 | 8 |
| donut | forced-20 | 0.8 / 2.2 / 2.6 | 40.4 / 42.0 | 23% | 0.06 | 8 |
| donut | forced-40 | 0.6 / 2.0 / 2.5 | 41.1 / 42.0 | 40% | 0.06 | 8 |
| donut | forced-60 | 0.6 / 1.3 / 3.1 | 40.8 / 43.1 | 62% | 0.05 | 8 |
| donut | forced-80 | 0.5 / 1.5 / 2.2 | 41.5 / 42.3 | 79% | 0.05 | 8 |
| magnolia | plain-spin | 13.3 / 17.3 / 17.5 | 44.4 / 45.1 | n/a | 0.99 | 102 |
| magnolia | plain | 9.6 / 16.1 / 20.2 | 41.7 / 42.4 | n/a | 0.39 | 99 |
| magnolia | predict | 0.1 / 9.5 / 10.5 | 41.2 / 41.8 | 93% | 1.15 | 123 |
| magnolia | perfect | 0.1 / 0.2 / 9.3 | 40.6 / 41.5 | 98% | 0.72 | 130 |
| magnolia | forced-20 | 9.4 / 14.4 / 18.6 | 46.8 / 51.1 | 23% | 1.03 | 124 |
| magnolia | forced-40 | 9.2 / 12.3 / 16.0 | 48.6 / 52.0 | 39% | 0.96 | 123 |
| magnolia | forced-60 | 0.2 / 10.1 / 13.3 | 50.8 / 51.8 | 61% | 0.86 | 125 |
| magnolia | forced-80 | 0.1 / 9.7 / 10.7 | 48.0 / 50.0 | 80% | 0.78 | 123 |
| torus-field-large | plain-spin | 31.2 / 40.8 / 42.6 | 44.1 / 45.3 | n/a | 0.99 | 89 |
| torus-field-large | plain | 28.7 / 40.0 / 43.4 | 45.0 / 49.7 | n/a | 0.74 | 77 |
| torus-field-large | predict | 0.1 / 21.2 / 21.8 | 41.0 / 64.2 | 92% | 2.40 | 132 |
| torus-field-large | perfect | 0.1 / 0.2 / 0.3 | 37.3 / 37.8 | 99% | 1.53 | 143 |
| torus-field-large | forced-20 | 23.0 / 39.5 / 43.5 | 60.7 / 72.8 | 20% | 2.15 | 131 |
| torus-field-large | forced-40 | 21.3 / 38.4 / 42.7 | 58.3 / 73.1 | 33% | 2.02 | 137 |
| torus-field-large | forced-60 | 5.8 / 32.1 / 37.7 | 58.4 / 75.2 | 60% | 1.85 | 141 |
| torus-field-large | forced-80 | 0.1 / 22.2 / 31.5 | 56.0 / 62.8 | 81% | 1.71 | 141 |

To reproduce: `cargo run --release -- bench-predict --seconds 20`.

What the numbers show:

- Faster: on the heavy scenes the learned predictor cuts the median in-process latency (key
  event in the engine channel to frame in an in-memory buffer) from 9.6 ms to 0.1 ms
  (magnolia) and from 28.7 ms to 0.1 ms (torus field), against the stronger plain baseline.
  This 0.1 ms does not include the terminal. Measurement 2 adds it. A hit costs only the
  present. A miss costs one render, so p95 and p99 stay
  near one frame time (9.5 ms and 21 ms). Most misses are the first press of a new key after
  idle time, which the model cannot know.
- Smoother: only where a frame takes a large share of the tick. On the torus field the
  perfect predictor brings frame p99 from 45.0 ms to 37.3 ms. The learned predictor brings
  p99 to 41.0 ms, but its worst frame is longer (64 ms against 50 ms) because a missed key
  just before a tick also delays that tick. On magnolia and the donut, frame time does not
  change: the render fits in the tick, and the remaining jitter (about 40 ms p99) is
  thread wake-up delay on the loaded Mac. The plain-spin arm, which never sleeps, has less
  of it on the donut.
- Hit rate matters: at 60% or less, speculation does not help latency much and makes frame
  time worse (p99 47 to 61 ms against 42 to 45 ms), because wrong work keeps the cores busy
  while the engine thread renders the misses. At 80% the latency gain is back.
- Cost: 3 to 4 times the CPU of the plain engine on the heavy scenes (1.15 against 0.39
  cores, 2.40 against 0.74 cores), and 24 to 55 MB more memory (frame buffers and per-worker
  projection arrays). On the light scene the cost is near zero, and so is the gain, because
  a donut frame renders in 0.10 ms on one core.

## Measurement 2: in a terminal (`bench-e2e`)

`cargo run --release -- bench-e2e --seconds 20` starts the real app in a pseudo-terminal of
200x56 cells, with `alacritty_terminal` (the emulator core of Alacritty) on the other side.
It types the trace as the key bytes a terminal sends (arrow keys, letters), at the trace
times. The app writes its state version in the last 10 cells of the last row (`--frame-id`).
Terminal output goes in row-major order, so when the emulator core shows a new id, it has
parsed the whole frame before it. Both processes read the same monotonic clock.

Every latency starts when the harness writes the key bytes into the pseudo-terminal:

- Ready: the app has the frame for the state that holds the key (found, waited for, or
  rendered), before it presents it.
- Flushed: the app has written the frame's terminal bytes and flushed them.
- Drawn: the emulator core has parsed those bytes onto its screen grid.

Drawn does not include the GPU paint and the display scan-out of a real terminal window. That
adds about one display refresh (8 to 17 ms at 60 to 120 Hz), the same for every arm.

Release build, commit 0962201, Apple M1 Ultra, 6 workers, seed 1, 20 s per arm. The Mac ran
other work (load average 12 to 14 on 20 cores). Snake: 76 keys, 66 change the state. Torus
field: 226 keys, 173 change the state. No key was lost and every changed state was drawn.
"plain" is the plain engine that renders on change.

| Scene | Arm | Ready p50 / p95 / p99 ms | Flushed p50 / p95 / p99 ms | Drawn p50 / p95 / p99 ms | Hit share | Output KB/s |
|---|---|---|---|---|---|---|
| snake | plain | 0.2 / 0.3 / 0.8 | 0.7 / 0.9 / 1.5 | 0.7 / 0.9 / 1.5 | n/a | 307 |
| snake | predict | 0.1 / 0.3 / 0.4 | 0.6 / 0.8 / 0.9 | 0.6 / 0.8 / 0.9 | 82% | 295 |
| snake | perfect | 0.1 / 0.3 / 0.4 | 0.6 / 1.2 / 1.3 | 0.6 / 1.2 / 1.4 | 97% | 307 |
| snake | forced-20 | 0.2 / 0.7 / 0.8 | 0.7 / 1.5 / 2.5 | 0.7 / 1.6 / 2.5 | 20% | 281 |
| snake | forced-40 | 0.2 / 0.5 / 0.7 | 0.7 / 1.2 / 1.3 | 0.7 / 1.1 / 1.3 | 52% | 302 |
| snake | forced-60 | 0.1 / 0.3 / 0.4 | 0.6 / 0.9 / 0.9 | 0.6 / 0.9 / 0.9 | 61% | 290 |
| snake | forced-80 | 0.1 / 0.3 / 0.3 | 0.6 / 0.9 / 1.1 | 0.6 / 0.9 / 1.0 | 86% | 293 |
| torus-field-large | plain | 32.8 / 44.7 / 46.6 | 35.6 / 47.7 / 49.8 | 35.6 / 47.7 / 49.9 | n/a | 4797 |
| torus-field-large | predict | 0.1 / 21.3 / 22.9 | 2.9 / 23.9 / 25.8 | 2.9 / 23.9 / 25.7 | 94% | 5547 |
| torus-field-large | perfect | 0.1 / 2.3 / 21.9 | 3.0 / 5.0 / 24.3 | 3.0 / 5.0 / 24.3 | 98% | 5578 |
| torus-field-large | forced-20 | 26.5 / 44.3 / 48.1 | 29.1 / 46.9 / 51.1 | 29.1 / 46.9 / 51.1 | 18% | 4992 |
| torus-field-large | forced-40 | 22.9 / 43.0 / 46.3 | 25.5 / 45.2 / 48.4 | 25.5 / 45.2 / 48.4 | 32% | 5160 |
| torus-field-large | forced-60 | 12.6 / 36.3 / 46.7 | 15.2 / 39.4 / 49.1 | 15.3 / 39.4 / 49.1 | 53% | 5375 |
| torus-field-large | forced-80 | 0.2 / 25.0 / 40.2 | 3.4 / 27.3 / 42.5 | 3.4 / 27.3 / 42.5 | 73% | 5509 |

What the numbers show:

- The terminal adds about 3 ms per frame on the heavy scene. The app writes about 5 MB/s of
  colored braille, and the pty buffer is small, so the app's write returns only after the
  emulator has read almost all of it. That is why flushed and drawn are within 0.1 ms.
- On the heavy scene the learned predictor cuts median key-to-drawn latency from 35.6 ms to
  2.9 ms. p95 and p99 stay near one render plus the write (24 to 26 ms against 48 to 50 ms).
- The snake frame renders in about 0.1 ms, so key-to-drawn is under 1.5 ms at p99 in every
  arm. Local speculation has nothing to hide in this game. The game matters for the SSH
  case below.
- At 60% hits or less the heavy scene gains little, as in measurement 1.


## Measurement 3: over SSH (`bench-remote`)

Plain SSH cannot hide the round trip: the terminal draws only what the host sends. So the
remote version splits the app in two.

- The host (`termaster serve`) runs where the app runs. It receives each key with its tick
  window, and a "window closed" message every tick. It keeps the confirmed state, plans from
  it with the same predictor and planner, and renders branches far enough ahead to cover one
  round trip plus one tick. It sends each frame with its full state, as a run-length diff of
  cells against the frame the client last reported on screen.
- The client (`termaster client -- <transport>`) runs next to the terminal. It owns the tick
  clock and runs the same game simulation, so it always knows its exact state. On a key or a
  tick it draws the stored frame whose state equals its own state, or it waits for the host.
  It never draws a frame for another state.
- Reconciliation: for every closed window the host sends the confirmed state and a hash of a
  fresh render of it. The client counts a desync when that state differs from its own, and
  a wrong frame when the cells it showed for that state differ from the fresh render.

Method. Linux x86_64 (Fedora 43, OpenSSH 10.0p2, 32 threads, shared with other work at load
average 6.5 to 14.5). `scripts/remote-ssh-bench.sh` makes a user, network, and mount
namespace with no root rights. It adds `tc netem delay` of half the round trip on the
loopback device, so a round trip gets the full delay. It runs a real, unprivileged sshd on
127.0.0.1 and connects with the real ssh client. Both arms use `ssh -tt`, so OpenSSH sets
TCP_NODELAY in both. The harness is the same as in measurement 2, on the client side.

- plain-ssh: `ssh -tt host termaster --scene S --no-predict --plain-loop on-change`. The
  terminal output crosses SSH.
- client: `termaster client --scene S -- ssh -tt host termaster serve`, with 6 host workers.

Definitions:

- Key to drawn: as in measurement 2, from the key bytes written into the local terminal to
  the frame on the emulator's screen.
- Hit share: keys that changed the state whose frame was already on the client when the key
  came, divided by all keys that changed the state.
- Link KB/s: payload bytes from the host per second, before SSH encryption: terminal output
  for plain SSH, protocol messages for the client.
- Wrong frames: shown frames whose cells differ from a fresh host render of the same state,
  out of all shown frames the client could check.

Release build, commit 58019bd, 20 s per arm, seed 1, 200x56 cells. The RTT column is the
netem setting. The client measured 61, 102, and 252 ms (snake) and 60, 106, and 257 ms
(torus field) at the application level.

| RTT ms | Scene | Arm | Key to drawn p50 / p95 / p99 ms | Hit share | Link KB/s | Wrong frames | Desyncs |
|---|---|---|---|---|---|---|---|
| 50 | snake | plain-ssh | 60.6 / 70.3 / 71.2 | n/a | 338 | n/a | n/a |
| 50 | snake | client | 0.5 / 1.0 / 1.1 | 100% | 1415 | 0 of 645 | 0 |
| 100 | snake | plain-ssh | 112.4 / 120.3 / 120.8 | n/a | 334 | n/a | n/a |
| 100 | snake | client | 0.5 / 20.5 / 32.9 | 94% | 1698 | 0 of 629 | 0 |
| 250 | snake | plain-ssh | 261.7 / 268.9 / 270.0 | n/a | 356 | n/a | n/a |
| 250 | snake | client | 45.5 / 272.2 / 276.5 | 38% | 1250 | 0 of 459 | 0 |
| 50 | torus-field-large | plain-ssh | 89.1 / 103.6 / 108.7 | n/a | 5276 | n/a | n/a |
| 50 | torus-field-large | client | 2.2 / 49.1 / 90.7 | 75% | 4049 | 0 of 426 | 0 |
| 100 | torus-field-large | plain-ssh | 138.2 / 153.7 / 157.1 | n/a | 5543 | n/a | n/a |
| 100 | torus-field-large | client | 2.4 / 258.3 / 299.6 | 61% | 2693 | 0 of 479 | 0 |
| 250 | torus-field-large | plain-ssh | 315.5 / 578.4 / 695.2 | n/a | 4482 | n/a | n/a |
| 250 | torus-field-large | client | 220.6 / 590.6 / 688.0 | 8% | 1359 | 0 of 374 | 0 |

What the numbers show:

- The client hides the round trip when the guess is right. In the snake game at RTT 50 every
  key hit, and key to drawn fell from 60.6 ms to 0.5 ms at p50 and from 71.2 ms to 1.1 ms at
  p99. At RTT 100 it hit 94% and p50 stayed at 0.5 ms.
- The gain falls with the round trip. The host must guess every key in the last round trip.
  At RTT 250 that is 8 tick windows, the snake hit share falls to 38%, and p95 and p99 equal
  plain SSH. A miss costs at least a round trip, as in plain SSH.
- The heavy scene gains at the median at every RTT, but its tails are worse than plain at RTT
  100 (p99 299.6 against 157.1 ms). One frame takes 20 ms on one core, and the 6 host workers
  also render one verification frame per window, so a miss waits behind speculative work.
- Bytes: in the snake game the client takes 4 to 5 times the link of plain SSH (1.3 to 1.7
  MB/s against 0.34 MB/s), because it sends frames for states that do not happen. In the heavy
  scene it takes less than plain SSH (1.4 to 4.0 MB/s against 4.5 to 5.5 MB/s): cell diffs
  are smaller than colored terminal output, and the host cannot render more branches.
- No wrong frame and no desync in 3,012 checked frames. Before a fix in commit 58019bd, the
  client dropped 102 frames at RTT 250 because it had evicted the diff base the host named.
  Those frames were dropped, never shown.

To reproduce on Linux: `scripts/remote-ssh-bench.sh WORK_DIR target/release/termaster --rtts
50,100,250 --scenes snake,torus-field-large --seconds 20`.


## Limits

- One machine per measurement, one trace, and one run per arm. Both machines ran other work
  during the runs. Repeated short runs moved p99 values by a few ms locally.
- The traces are scripted to look like a person, not recorded from one. `--record` saves a
  live session, but no such session was used for the tables.
- Drawn ends when the emulator core has parsed the frame. GPU paint and display scan-out of a
  real terminal window are not measured. They add about one display refresh to every arm.
- The SSH delay is a constant netem delay on loopback: no jitter, no loss, and no bandwidth
  limit. On a slow link, the extra bytes of the client in the snake game would matter.
- The client runs the game simulation, so client and host need the same game code. It does
  no rendering.
- The predictor models the first key in each tick window. A second key in the same window is
  a miss.
- The baseline renders a frame on one thread. A renderer that splits one frame over the same
  cores could cut the plain latency too. This work does not compare against that.
- On the heavy scene over SSH the host is short of cores. The verification renders, one per
  window, cost about 0.6 of a core there and make the tails worse.
- The in-process table is from commit 88d36f8. Later commits added the game and the remote
  path, and did not change the local hit path.
- The `bench-fast` and `bench-real` features now mean "tick as fast as possible" with the
  plain engine.
- The local benches ran on aarch64 (NEON paths), the SSH bench on x86_64 (baseline target).
  The test suite passes on both, and on x86_64 with AVX-512.

## Prior art

- Outatime (Lee et al., MobiSys 2015) renders speculative frames on a cloud server for the
  likely future inputs of a mobile client and sends them one round trip ahead. It predicts
  movement with a Markov model and corrects small misses with image-based rendering. For
  impulse inputs it renders several outcomes and rolls back the server state on a miss. This
  engine uses the same idea in one process, to hide render time, and between the host and the
  client, to hide the SSH round trip. It does not correct a near miss with image warping: a
  miss waits for the true frame.
- GGPO rollback netcode predicts the remote player's input (usually "same as last"), runs the
  game ahead, and rolls back and re-simulates when the guess was wrong. It shows predicted
  frames and corrects them later. This engine never shows a predicted frame that turns out
  wrong, so it hides less latency on a miss but never shows a correction.
- Mosh (Winstein and Balakrishnan, USENIX ATC 2012) predicts the effect of typed keys on
  the client and shows it before the server answers, underlined until confirmed. It repairs
  wrong guesses on screen. The Termaster client never shows a guess: it shows only frames the
  host rendered for the exact state, so it has no repairs, and it hides less on a miss.
- RetroArch Run-Ahead runs an emulator several frames ahead and reloads a saved state every
  frame, to remove the game's own input lag. It needs a cheap save and load of the whole
  state, as this engine needs a cheap `WorldState` copy.
