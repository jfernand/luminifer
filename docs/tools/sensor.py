#!/usr/bin/env python3
"""Is a camera's 4K mode real? Compares one 4K and one 1080p frame of the same still scene
(saved with optic-cam --snapshot): field of view, edge width and pixel-noise statistics.
The box arguments pick the region to measure, in 4K coordinates (x0 y0 x1 y1).
Usage: python3 -I docs/tools/sensor.py 4k.png 1080p.png [x0 y0 x1 y1]"""
import statistics as st, sys
from PIL import Image, ImageChops, ImageFilter, ImageStat

four, hd = Image.open(sys.argv[1]), Image.open(sys.argv[2])
box = tuple(int(v) for v in sys.argv[3:7]) if len(sys.argv) >= 7 else (1350, 520, 2800, 1100)
half = tuple(v // 2 for v in box)

# Field of view: the 4K frame shrunk to 1080p should match the 1080p frame if both
# show the whole sensor, and a centre crop should match if 1080p is a crop.
shrunk = four.resize(hd.size, Image.BOX)
crop = four.crop((960, 540, 2880, 1620))
print(f"4K shrunk vs 1080p: mean abs difference {ImageStat.Stat(ImageChops.difference(shrunk, hd)).mean[0]:.2f}")
print(f"4K centre crop vs 1080p: mean abs difference {ImageStat.Stat(ImageChops.difference(crop, hd)).mean[0]:.2f}")

def edge_widths(im, region, scale):
    im = im.crop(region); w, h = im.size; px = im.load(); out = []
    for y in range(0, h, 3):
        row = [px[x, y] for x in range(w)]
        for x in range(4, w - 5):
            g = abs(row[x + 1] - row[x])
            if g < 8 or g < abs(row[x] - row[x - 1]) or g < abs(row[x + 2] - row[x + 1]):
                continue
            step = abs(row[x + 4] - row[x - 3])
            if step >= 70:
                out.append(step / g * scale)  # edge width, in 4K pixels
    return out

a, b = edge_widths(four, box, 1.0), edge_widths(hd, half, 2.0)
if a and b:
    print(f"edge width (4K px): 4K median {st.median(a):.2f}, 1080p median {st.median(b):.2f}, ratio {st.median(b) / st.median(a):.2f}")
else:
    print("edge width: no sharp edges in this region (defocused or blank scene)")

def noise(im, region):
    im = im.crop(region); smooth = im.filter(ImageFilter.BoxBlur(3))
    w, h = im.size; p, s = im.load(), smooth.load(); r = {}
    for y in range(3, h - 3):
        for x in range(3, w - 3):
            if s[x, y] > 150 and max(abs(s[x + dx, y + dy] - s[x, y]) for dx, dy in ((3, 0), (-3, 0), (0, 3), (0, -3))) < 4:
                r[(x, y)] = p[x, y] - s[x, y]
    def corr(dx):
        pairs = [(v, r[(x + dx, y)]) for (x, y), v in r.items() if (x + dx, y) in r]
        a = [q[0] for q in pairs]; b = [q[1] for q in pairs]; ma, mb = st.mean(a), st.mean(b)
        return sum((u - ma) * (v - mb) for u, v in pairs) / len(pairs) / (st.pstdev(a) * st.pstdev(b))
    return st.pstdev(list(r.values())), corr(1), corr(2)

for name, im, region in (("4K", four, (box[0] - 100, box[1] - 70, box[2] + 150, box[3] + 50)), ("1080p", hd, None)):
    region = region or tuple(v // 2 for v in (box[0] - 100, box[1] - 70, box[2] + 150, box[3] + 50))
    sd, c1, c2 = noise(im, region)
    print(f"{name:6} pixel noise sd {sd:.2f}, neighbour correlation lag1 {c1:+.2f}, lag2 {c2:+.2f}")
