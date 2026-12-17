#!/usr/bin/env -S uv run --quiet --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow>=10"]
# ///
"""Side-by-side video of two `termaster client` runs on the same key trace.

Each run saves the frames it drew (`--frames-dir`) and a log (`--log-json`). The video shows, at
each moment, the newest frame each run had drawn. A key marker flashes when a key is pressed, and
each panel shows how long its latest key took to reach the screen.

Usage:
  uv run scripts/compose-speculation-video.py \
      --left-frames A-frames --left-log A-log.json --left-label "Speculation on" \
      --right-frames B-frames --right-log B-log.json --right-label "Speculation off" \
      --rtt-ms 250 --out speculation.mp4
"""

from __future__ import annotations

import argparse
import bisect
import json
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

FPS = 30
PANEL_MAX_W = 760
PANEL_MAX_H = 430
MARGIN = 24
HEADER = 100
FOOTER = 58


@dataclass
class Run:
    label: str
    frame_paths: list[Path]
    shown_ns: list[int]  # draw time of each frame, sorted
    key_ns: list[int]  # key press time
    key_shown_ns: list[int | None]  # first draw showing each key, or None
    key_latency_ms: list[float | None]


def load_run(frames_dir: Path, log_path: Path, label: str) -> Run:
    frame_paths = sorted(frames_dir.glob("*.ppm"))
    log = json.loads(log_path.read_text())
    presents = log["presents"]
    if len(frame_paths) != len(presents):
        sys.exit(
            f"{label}: {len(frame_paths)} frames but {len(presents)} presents in the log"
        )
    shown_ns = [int(p["flushed_ns"]) for p in presents]
    versions = [int(p["version"]) for p in presents]
    if shown_ns != sorted(shown_ns):
        sys.exit(f"{label}: presents are not in time order")
    key_ns, key_shown, key_ms = [], [], []
    for key in log["inputs"]:
        at = int(key["at_ns"])
        # A press that changes nothing has no version. It gets a marker, but no latency.
        version = key.get("version")
        shown = None
        if version is not None:
            # The first draw whose state includes this key. Versions only grow, so search them.
            index = bisect.bisect_left(versions, int(version))
            shown = shown_ns[index] if index < len(shown_ns) else None
        key_ns.append(at)
        key_shown.append(shown)
        key_ms.append(None if shown is None else (shown - at) / 1e6)
    return Run(label, frame_paths, shown_ns, key_ns, key_shown, key_ms)


def shift(run: Run, delta_ns: int) -> None:
    """Moves a run's clock. Separate runs have separate clock origins."""
    run.shown_ns = [t + delta_ns for t in run.shown_ns]
    run.key_ns = [t + delta_ns for t in run.key_ns]
    run.key_shown_ns = [None if t is None else t + delta_ns for t in run.key_shown_ns]


def latest_index(times: list[int], now: int) -> int | None:
    index = bisect.bisect_right(times, now) - 1
    return index if index >= 0 else None


def panel_image(run: Run, now: int, cache: dict[Path, Image.Image]) -> tuple[Image.Image, str]:
    index = latest_index(run.shown_ns, now)
    if index is None:
        return Image.new("RGB", (PANEL_MAX_W, PANEL_MAX_H), (0, 0, 0)), "waiting for the first frame"
    path = run.frame_paths[index]
    if path not in cache:
        cache[path] = Image.open(path).convert("RGB")
    image = cache[path].copy()
    image.thumbnail((PANEL_MAX_W, PANEL_MAX_H), Image.Resampling.LANCZOS)
    last_key = None
    for shown, ms in zip(run.key_shown_ns, run.key_latency_ms):
        if shown is not None and shown <= now and ms is not None:
            last_key = ms
    note = "no key shown yet" if last_key is None else f"last key on screen: {last_key:.1f} ms"
    return image, note


def pressed_recently(run: Run, now: int, window_ns: int) -> bool:
    return any(now - window_ns < at <= now for at in run.key_ns)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--left-frames", type=Path, required=True)
    parser.add_argument("--left-log", type=Path, required=True)
    parser.add_argument("--left-label", required=True)
    parser.add_argument("--right-frames", type=Path, required=True)
    parser.add_argument("--right-log", type=Path, required=True)
    parser.add_argument("--right-label", required=True)
    parser.add_argument("--rtt-ms", type=int, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if shutil.which("ffmpeg") is None:
        sys.exit("ffmpeg is needed to write the video")

    left = load_run(args.left_frames, args.left_log, args.left_label)
    right = load_run(args.right_frames, args.right_log, args.right_label)
    # Both runs replay the same key trace, so the first key is the common time zero.
    shift(right, left.key_ns[0] - right.key_ns[0])
    start = left.key_ns[0] - 500_000_000
    end = max(left.shown_ns[-1], right.shown_ns[-1]) + 1_000_000_000
    total = (end - start) * FPS // 1_000_000_000

    font = ImageFont.load_default(size=22)
    small = ImageFont.load_default(size=17)
    big = ImageFont.load_default(size=30)
    width = PANEL_MAX_W * 2 + MARGIN * 3
    height = HEADER + PANEL_MAX_H + FOOTER + MARGIN
    cache: dict[Path, Image.Image] = {}
    work = Path(tempfile.mkdtemp(prefix="speculation-video-"))
    try:
        for n in range(total):
            now = start + n * 1_000_000_000 // FPS
            canvas = Image.new("RGB", (width, height), (18, 18, 22))
            draw = ImageDraw.Draw(canvas)
            draw.text((MARGIN, 14), "Same key trace, same client and host. The only difference is "
                      "speculative frames.", fill=(220, 220, 220), font=small)
            draw.text((MARGIN, 42), f"Simulated round trip {args.rtt_ms} ms, delay applied to "
                      "both directions of each run.", fill=(180, 180, 180), font=small)
            for slot, run in enumerate((left, right)):
                x = MARGIN + slot * (PANEL_MAX_W + MARGIN)
                image, note = panel_image(run, now, cache)
                draw.text((x, HEADER - 34), run.label, fill=(255, 255, 255), font=font)
                canvas.paste(image, (x, HEADER))
                draw.text((x, HEADER + PANEL_MAX_H + 8), note, fill=(230, 200, 90), font=font)
                if pressed_recently(run, now, 150_000_000):
                    draw.text((x + PANEL_MAX_W - 90, HEADER - 34), "KEY", fill=(255, 90, 90),
                              font=big)
            t_ms = (now - start) / 1e6
            draw.text((MARGIN, height - 36), f"t = {t_ms / 1000:5.2f} s", fill=(160, 160, 160),
                      font=small)
            canvas.save(work / f"{n:06d}.png")
        subprocess.run(
            [
                "ffmpeg", "-loglevel", "error", "-y", "-framerate", str(FPS),
                "-i", str(work / "%06d.png"), "-c:v", "libx264", "-pix_fmt", "yuv420p",
                "-crf", "20", str(args.out),
            ],
            check=True,
        )
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print(f"wrote {args.out} ({total} frames at {FPS} fps)")
    for run in (left, right):
        measured = [ms for ms in run.key_latency_ms if ms is not None]
        if measured:
            measured.sort()
            print(f"{run.label}: keys {len(measured)}, median {measured[len(measured) // 2]:.1f} ms")


if __name__ == "__main__":
    main()
