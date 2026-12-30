#!/usr/bin/env python3
"""Make the Coral demo project (crates/oxy-app/assets/demo/coral.oxb) from the game's own files.

    git clone https://github.com/dartsolarpunk/coral
    python3 packaging/demo/make-demo.py /path/to/coral

Needs Node 22, Pillow and the Rust toolchain. Coral is DART Meadow's own character; the only things used
from the game are her model, coat and laser headset.
"""
import json, os, subprocess, sys, tempfile
from pathlib import Path

from PIL import Image

repo = Path(__file__).resolve().parents[2]
coral = Path(sys.argv[1]).resolve()
work = Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else Path(tempfile.mkdtemp(prefix="coral-demo-"))
work.mkdir(parents=True, exist_ok=True)

for name in ["coral-coat-2048.webp", "coral-relief-2048.jpg", "coral-hair-1024.webp"]:
    image = Image.open(coral / "assets" / name).convert("RGBA")
    (work / f"{name}.rgba").write_bytes(image.tobytes())
    (work / f"{name}.json").write_text(json.dumps({"width": image.width, "height": image.height}))

subprocess.run(["node", repo / "packaging/demo/export-coral.mjs", coral, work, work], check=True)
out = repo / "crates/oxy-app/assets/demo/coral.oxb"
out.parent.mkdir(parents=True, exist_ok=True)
subprocess.run(
    ["cargo", "run", "--release", "-p", "oxy-cli", "--example", "coral_demo", "--", work, out],
    check=True, cwd=repo, env=os.environ,
)
print(f"{out.relative_to(repo)}: {out.stat().st_size / 1e6:.2f} MB")
