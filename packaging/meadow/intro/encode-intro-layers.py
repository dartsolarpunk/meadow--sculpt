# python3 encode-intro-layers.py RENDERED_DIR crates/oxy-app/assets/intro  (needs Pillow with WebP)
# The printed positions go in LAYERS in crates/oxy-app/src/splash.rs.
# Crop each rendered intro layer to its visible pixels and write it as lossy WebP with alpha.
# The hummingbird's BIRD_FRAMES wing-stroke frames (bird_0.png ...) share one crop and are packed
# into a grid of BIRD_COLUMNS columns in bird.webp, frame j at column j % BIRD_COLUMNS, row
# j // BIRD_COLUMNS (kept under 2048 pixels a side for small GPUs), a little more compressed: the smeared wings
# are noisy and the frames flash by.
import sys, os
from PIL import Image
BIRD_FRAMES, BIRD_COLUMNS = 8, 4
src, dst = sys.argv[1], sys.argv[2]
def save(im, name, quality=85, alpha_quality=90):
    path = os.path.join(dst, name + '.webp')
    im.save(path, 'WEBP', quality=quality, alpha_quality=alpha_quality, method=6)
    return os.path.getsize(path)
for l in ['tree', 'meadow', 'bloom', 'bfly_a', 'bfly_b']:
    f = os.path.join(src, l + '.png')
    if not os.path.exists(f):
        continue
    im = Image.open(f).convert('RGBA')
    bb = im.getbbox()
    print(f'{l}: at ({bb[0]}, {bb[1]}), {save(im.crop(bb), l)} bytes')
frames = [Image.open(os.path.join(src, f'bird_{j}.png')).convert('RGBA') for j in range(BIRD_FRAMES)]
boxes = [im.getbbox() for im in frames]
bb = (min(b[0] for b in boxes), min(b[1] for b in boxes), max(b[2] for b in boxes), max(b[3] for b in boxes))
w, h = bb[2] - bb[0], bb[3] - bb[1]
rows = (BIRD_FRAMES + BIRD_COLUMNS - 1) // BIRD_COLUMNS
atlas = Image.new('RGBA', (w * BIRD_COLUMNS, h * rows), (0, 0, 0, 0))
for j, im in enumerate(frames):
    atlas.paste(im.crop(bb), ((j % BIRD_COLUMNS) * w, (j // BIRD_COLUMNS) * h))
print(f'bird: at ({bb[0]}, {bb[1]}), {BIRD_FRAMES} frames of {w}x{h}, {save(atlas, "bird", 72, 60)} bytes')
