# Pick the frames of a burst sheet that changed, crop them to a region, and lay them out in a grid.
# usage: frames.py sheet.png out.png frame_h x0 x1 [cols] [max] [y1]
import sys
from PIL import Image, ImageChops

sheet, out, fh, x0, x1 = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5])
cols = int(sys.argv[6]) if len(sys.argv) > 6 else 3
most = int(sys.argv[7]) if len(sys.argv) > 7 else 24
y1 = int(sys.argv[8]) if len(sys.argv) > 8 else fh
im = Image.open(sheet).convert('RGB')
n = im.height // fh
frames = [im.crop((x0, i * fh, x1, i * fh + y1)) for i in range(n)]
# Ignore the time stamp corner when comparing.
def body(f):
    return f.crop((0, 18, f.width, f.height)) if x0 < 80 else f
keep = [0]
for i in range(1, n):
    if ImageChops.difference(body(frames[i]), body(frames[i - 1])).getbbox():
        keep.append(i)
keep = keep[:most]
w, h = x1 - x0, y1
rows = (len(keep) + cols - 1) // cols
grid = Image.new('RGB', (cols * (w + 4), rows * (h + 4)), (255, 0, 255))
for k, i in enumerate(keep):
    grid.paste(frames[i], ((k % cols) * (w + 4), (k // cols) * (h + 4)))
grid.save(out)
print(f'{n} frames, {len(keep)} changed: {keep}')
