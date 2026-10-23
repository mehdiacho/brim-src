"""Draw Brim's icon (a rimmed black pill on a dark tile) without any image library.

Writes packaging/brim.ico (PNG-compressed frames) and the MSIX logo PNGs in packaging/assets.
Run with: python packaging/make_icons.py
"""

import math
import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))


def rounded_rect_sdf(px, py, cx, cy, hw, hh, r):
    qx = abs(px - cx) - (hw - r)
    qy = abs(py - cy) - (hh - r)
    outside = math.hypot(max(qx, 0.0), max(qy, 0.0))
    return outside + min(max(qx, qy), 0.0) - r


def over(dst, src):
    """Composite straight-alpha src (r, g, b, a) over dst."""
    sr, sg, sb, sa = src
    dr, dg, db, da = dst
    a = sa + da * (1 - sa)
    if a <= 0:
        return (0.0, 0.0, 0.0, 0.0)
    mix = lambda s, d: (s * sa + d * da * (1 - sa)) / a
    return (mix(sr, dr), mix(sg, dg), mix(sb, db), a)


def render(size, tile=True):
    s = float(size)
    rows = []
    for y in range(size):
        row = bytearray()
        for x in range(size):
            px, py = x + 0.5, y + 0.5
            c = (0.0, 0.0, 0.0, 0.0)
            if tile:
                d = rounded_rect_sdf(px, py, s / 2, s / 2, s * 0.46, s * 0.46, s * 0.2)
                cov = min(max(0.5 - d, 0.0), 1.0)
                t = py / s
                shade = 0.11 - 0.06 * t
                c = over(c, (shade, shade, shade + 0.015, cov))
            # The pill: wider than tall, sitting a little above centre on the tile.
            pw, ph = (s * 0.34, s * 0.12) if tile else (s * 0.47, s * 0.2)
            cy = s * 0.42 if tile else s / 2
            d = rounded_rect_sdf(px, py, s / 2, cy, pw, ph, ph)
            cov = min(max(0.5 - d, 0.0), 1.0)
            rim_w = max(s * 0.035, 1.0)
            rim = min(max(d + rim_w + 0.5, 0.0), 1.0)
            light = 0.92 * rim
            c = over(c, (light, light, light + 0.02 * rim, cov))
            # A small live dot inside the pill, right of centre.
            if size >= 32:
                dd = math.hypot(px - (s / 2 + pw * 0.55), py - cy) - ph * 0.38
                dcov = min(max(0.5 - dd, 0.0), 1.0)
                c = over(c, (0.42, 0.86, 0.55, dcov))
            r, g, b, a = c
            row += bytes((int(r * 255 + 0.5), int(g * 255 + 0.5), int(b * 255 + 0.5), int(a * 255 + 0.5)))
        rows.append(bytes(row))
    return rows


def png(rows, size):
    raw = b''.join(b'\x00' + r for r in rows)
    chunk = lambda t, d: struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d) & 0xFFFFFFFF)
    ihdr = struct.pack('>IIBBBBB', size, size, 8, 6, 0, 0, 0)
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', ihdr) + chunk(b'IDAT', zlib.compress(raw, 9)) + chunk(b'IEND', b'')


def main():
    assets = os.path.join(HERE, 'assets')
    os.makedirs(assets, exist_ok=True)
    for name, size in [('Square44x44Logo', 44), ('Square150x150Logo', 150), ('StoreLogo', 50)]:
        with open(os.path.join(assets, name + '.png'), 'wb') as f:
            f.write(png(render(size), size))
    # Unplated taskbar/Start icon for the package.
    with open(os.path.join(assets, 'Square44x44Logo.targetsize-44_altform-unplated.png'), 'wb') as f:
        f.write(png(render(44), 44))

    frames = [(n, png(render(n), n)) for n in (16, 24, 32, 48, 64, 256)]
    header = struct.pack('<HHH', 0, 1, len(frames))
    offset = 6 + 16 * len(frames)
    entries, blobs = b'', b''
    for n, data in frames:
        entries += struct.pack('<BBBBHHII', n % 256, n % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
        blobs += data
    with open(os.path.join(HERE, 'brim.ico'), 'wb') as f:
        f.write(header + entries + blobs)
    print('icons written')


if __name__ == '__main__':
    main()
