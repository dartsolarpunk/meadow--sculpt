# python3 encode-intro-layers.py RENDERED_DIR crates/oxy-app/assets/intro  (needs Pillow with WebP)
# The printed positions go in LAYERS in crates/oxy-app/src/intro.rs.
# Crop each rendered intro layer to its visible pixels and write it as lossy WebP with alpha.
import sys, os
from PIL import Image
src, dst = sys.argv[1], sys.argv[2]
for l in ['tree', 'meadow', 'bloom', 'bird', 'bfly_a', 'bfly_b']:
    im = Image.open(os.path.join(src, l + '.png')).convert('RGBA')
    bb = im.getbbox()
    im.crop(bb).save(os.path.join(dst, l + '.webp'), 'WEBP', quality=85, alpha_quality=90, method=6)
    print(f'{l}: at ({bb[0]}, {bb[1]}), {os.path.getsize(os.path.join(dst, l + ".webp"))} bytes')
