# Speculative input prediction

Termaster renders frames for the likely next inputs before they arrive. When a real key
arrives and a finished frame matches the new state, the engine shows that frame at once.
When no frame matches, the engine renders the frame as before. The engine never shows a frame
for a state that is not the real state.

## Controls

| Key | Action |
|---|---|
| Left, Right | Turn the scene (yaw, 5 degree steps, wraps after a full turn) |
| Up, Down | Tilt the scene (pitch, 5 degree steps, limit +-60 degrees) |
| w, s | Move the scene nearer or farther (limit +-12 steps) |
| a, d | Move the scene sideways (limit +-16 steps) |
| space | Pause or resume the animation |
| q | Quit |

Flags: `--no-predict` uses the plain engine. `--hud` shows the prediction line (hit or miss
of the last key, its latency, the hit share, the render estimate, the cache, and the jobs).
`--workers N` sets the speculative pool size (default: cores minus 2, at most 6).

## Design

### 1. State that is cheap to copy

`WorldState` (src/sim/state.rs) holds the whole dynamic state of one tick: the animation tick,
the pause flag, and four integer camera steps. It is 16 bytes and `Copy`.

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
one of the 9 actions. The context buckets separate a fresh press from a held key, so the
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
most 16 hypotheses and at most 48 branches and 6 windows. Each branch carries its deadline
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

### Tests

- Predictor: probabilities sum to 1, a held key is learned, a fresh press and a held key
  give different predictions, counts stay bounded.
- Merging: equal effects merge, commuting paths merge, the idle fallback is always planned.
- Scheduler: ranking by window, deadline and lane admission, job and plan bounds.
- Never a wrong frame: the engine runs a key trace with the predictor, with a perfect
  predictor, and with every guess forced wrong. A checking presenter renders its own
  reference for each presented state and compares the images. Every frame must match, and the
  final camera must equal the camera from the trace.

## Measurement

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

- Input-to-frame latency: from the time a key arrives to the time the first frame that holds
  the key is presented. Keys that change nothing (at a limit) are not counted.
- Frame time: the time between frames that advance the animation. A pause resets it, so a
  paused scene does not count as a long frame. A skipped tick does count.
- Hit share: hits divided by the key presses that changed the state.
- CPU cores: process CPU time divided by wall time.
- RSS: resident memory at the end of the run.

## Results

Release build, commit 88d36f8, Apple M1 Ultra (aarch64, NEON paths). Viewport 200x56 cells.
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

- Faster: on the heavy scenes the learned predictor cuts median input-to-frame latency from
  9.6 ms to 0.1 ms (magnolia) and from 28.7 ms to 0.1 ms (torus field), against the stronger
  plain baseline. A hit costs only the present. A miss costs one render, so p95 and p99 stay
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
  a render takes 0.1 ms.

## Limits

- One machine and one trace, with one run per arm. The Mac ran other work during the runs.
  Repeated short runs moved p99 values by a few ms.
- The trace is scripted to look like a person, not recorded from one. Real users may press
  new keys more often, which lowers the hit share.
- The baseline renders a frame on one thread. A renderer that splits one frame over the
  same 6 cores could cut the plain latency too. This work does not compare against that.
- The predictor models the first key in each tick window. A second key in the same window
  is a miss.
- Latency ends when the frame is in the ratatui buffer. Terminal write time is the same for
  both engines and is not measured.
- The `bench-fast` and `bench-real` features now mean "tick as fast as possible" with the
  plain engine. Group updates are now part of the render, so they no longer measure the old
  group-update loop alone.
- Rendering is checked on aarch64 (NEON) by the bench and on x86_64 (baseline and AVX-512)
  by the test suite. The bench numbers are from aarch64 only.

## Prior art

- Outatime (Lee et al., MobiSys 2015) renders speculative frames on a cloud server for the
  likely future inputs of a mobile client and sends them one round trip ahead. It predicts
  movement with a Markov model and corrects small misses with image-based rendering. For
  impulse inputs it renders several outcomes and rolls back the server state on a miss. This
  engine uses the same idea in one process, to hide render time instead of network time. It
  does not correct a near miss with image warping: a miss renders the true frame.
- GGPO rollback netcode predicts the remote player's input (usually "same as last"), runs the
  game ahead, and rolls back and re-simulates when the guess was wrong. It shows predicted
  frames and corrects them later. This engine never shows a predicted frame that turns out
  wrong, so it hides less latency on a miss but never shows a correction.
- RetroArch Run-Ahead runs an emulator several frames ahead and reloads a saved state every
  frame, to remove the game's own input lag. It needs a cheap save and load of the whole
  state, as this engine needs a cheap `WorldState` copy.
