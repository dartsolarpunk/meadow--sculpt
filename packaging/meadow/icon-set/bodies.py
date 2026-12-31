"""The human icons: smoothed mannequins made from the app's own base meshes (Blender Human Base Meshes, CC0)."""
import os
import struct

import numpy as np

from clay import SILVER, ramp

MESHES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "crates", "oxy-app", "assets", "base_meshes")


def _lz4(src, size):
    out, i = bytearray(), 0
    while i < len(src):
        tok = src[i]
        i += 1
        n = tok >> 4
        if n == 15:
            while True:
                b = src[i]
                i += 1
                n += b
                if b != 255:
                    break
        out += src[i:i + n]
        i += n
        if i >= len(src):
            break
        off = src[i] | src[i + 1] << 8
        i += 2
        n = tok & 15
        if n == 15:
            while True:
                b = src[i]
                i += 1
                n += b
                if b != 255:
                    break
        n += 4
        start = len(out) - off
        if off >= n:
            out += out[start:start + n]
        else:
            for k in range(n):
                out.append(out[start + k])
    assert len(out) == size
    return bytes(out)


def load(name):
    """Points and triangles of an .oxb file's first piece."""
    data = open(os.path.join(MESHES, name), "rb").read()
    count, pos = struct.unpack_from("<I", data, 16)[0], 20
    for _ in range(count):
        tag, raw, packed, _crc = struct.unpack_from("<4sQQI", data, pos)
        pos += 24
        if tag == b"PIEC":
            b = _lz4(data[pos:pos + packed], raw)
            at = 4 + struct.unpack_from("<I", b)[0] + 1
            v, t = struct.unpack_from("<II", b, at)
            p = np.frombuffer(b, "<f4", v * 3, at + 8).reshape(v, 3).astype(np.float64)
            return p, np.frombuffer(b, "<u4", t * 3, at + 8 + v * 12).reshape(t, 3).astype(int)
        pos += packed
    raise ValueError("no piece in " + name)


def smooth(p, tris, rounds, weight):
    """Laplacian smoothing, `weight` per point (0 keeps it)."""
    e = np.concatenate([tris[:, [0, 1]], tris[:, [1, 2]], tris[:, [2, 0]]])
    e = np.concatenate([e, e[:, ::-1]])
    n = np.maximum(np.bincount(e[:, 0], minlength=len(p)), 1)[:, None]
    for _ in range(rounds):
        s = np.stack([np.bincount(e[:, 0], p[e[:, 1], k], len(p)) for k in range(3)], -1) / n
        p = p + (s - p) * weight[:, None]
    return p


def draw(p, tris, keep, size, centre, view, turn=0.0):
    """Rasterise the triangles whose corners all pass `keep`, seen from the front (turned by `turn` degrees)."""
    a = np.radians(turn)
    q = np.stack([p[:, 0] * np.cos(a) + p[:, 2] * np.sin(a), p[:, 1], -p[:, 0] * np.sin(a) + p[:, 2] * np.cos(a)], -1)
    fn = np.cross(q[tris[:, 1]] - q[tris[:, 0]], q[tris[:, 2]] - q[tris[:, 0]])
    nrm = np.zeros_like(q)
    for k in range(3):
        for c in range(3):
            nrm[:, c] += np.bincount(tris[:, k], fn[:, c], len(q))
    nrm /= np.maximum(np.linalg.norm(nrm, axis=1, keepdims=True), 1e-9)
    px = (q[:, 0] - centre[0]) / view * size + size / 2
    py = size / 2 - (q[:, 1] - centre[1]) / view * size
    zb = np.full((size, size), -1e9)
    nb = np.zeros((size, size, 3))
    yb = np.zeros((size, size, 2))
    for t in tris[keep[tris].all(1)]:
        x, y = px[t], py[t]
        x0, x1 = max(int(x.min()), 0), min(int(x.max()) + 2, size)
        y0, y1 = max(int(y.min()), 0), min(int(y.max()) + 2, size)
        if x0 >= x1 or y0 >= y1:
            continue
        d = (y[1] - y[2]) * (x[0] - x[2]) + (x[2] - x[1]) * (y[0] - y[2])
        if abs(d) < 1e-9:
            continue
        gx, gy = np.meshgrid(np.arange(x0, x1) + 0.5, np.arange(y0, y1) + 0.5)
        w0 = ((y[1] - y[2]) * (gx - x[2]) + (x[2] - x[1]) * (gy - y[2])) / d
        w1 = ((y[2] - y[0]) * (gx - x[2]) + (x[0] - x[2]) * (gy - y[2])) / d
        w2 = 1 - w0 - w1
        z = w0 * q[t[0], 2] + w1 * q[t[1], 2] + w2 * q[t[2], 2]
        ok = (w0 >= -1e-6) & (w1 >= -1e-6) & (w2 >= -1e-6) & (z > zb[y0:y1, x0:x1])
        if ok.any():
            zb[y0:y1, x0:x1][ok] = z[ok]
            nb[y0:y1, x0:x1][ok] = (w0[..., None] * nrm[t[0]] + w1[..., None] * nrm[t[1]] + w2[..., None] * nrm[t[2]])[ok]
    m = zb > -1e8
    n = nb[m] / np.maximum(np.linalg.norm(nb[m], axis=1, keepdims=True), 1e-9)
    L = np.array([-0.5, 0.62, 0.6]) / np.linalg.norm([-0.5, 0.62, 0.6])
    H = L + np.array([0, 0, 1])
    H /= np.linalg.norm(H)
    lum = 0.14 + 0.2 * (0.5 + 0.5 * n[:, 1]) + 0.6 * np.clip(n @ L, 0, 1) + 0.2 * np.clip(n @ H, 0, 1) ** 30 + 0.22 * (1 - np.clip(n[:, 2], 0, 1)) ** 3
    out = np.zeros((size, size, 4), np.float32)
    out[m, :3] = ramp(lum, SILVER)
    out[m, 3] = 1
    return out


def torso(which, size, view, cy, rounds):
    """A front view of one body; the caller trims it to a bust with a 2D mask."""
    p, t = load(f"human_{which}.oxb")
    h = p[:, 1].max() - p[:, 1].min()
    p[:, 1] -= p[:, 1].min()
    p = smooth(p, t, rounds, np.full(len(p), 0.4)) / h
    keep = (p[:, 1] > 0.36) & (p[:, 1] < (0.885 if which == "male" else 0.9))
    return draw(p, t, keep, size, (0.0, cy), view)
