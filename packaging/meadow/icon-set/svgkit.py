"""Shared drawing helpers for the Meadow icon set: SVG building blocks and a renderer.

SVG is rasterised with librsvg (the renderer GNOME and most Linux desktops use), loaded through ctypes so that no
Python binding is needed: `librsvg2-2` and `libcairo2` are the only system packages. numpy and Pillow do the rest.
"""
import ctypes
import ctypes.util
import math
import random

import numpy as np
from PIL import Image

_libs = None


def _load():
    global _libs
    if _libs is None:
        cairo = ctypes.CDLL(ctypes.util.find_library("cairo") or "libcairo.so.2")
        rsvg = ctypes.CDLL(ctypes.util.find_library("rsvg-2") or "librsvg-2.so.2")
        gobj = ctypes.CDLL(ctypes.util.find_library("gobject-2.0") or "libgobject-2.0.so.0")
        p, i, d = ctypes.c_void_p, ctypes.c_int, ctypes.c_double
        cairo.cairo_image_surface_create.restype = p
        cairo.cairo_image_surface_create.argtypes = [i, i, i]
        cairo.cairo_create.restype = p
        cairo.cairo_create.argtypes = [p]
        cairo.cairo_image_surface_get_data.restype = ctypes.POINTER(ctypes.c_ubyte)
        cairo.cairo_image_surface_get_data.argtypes = [p]
        cairo.cairo_image_surface_get_stride.argtypes = [p]
        for f in ("cairo_surface_flush", "cairo_surface_destroy", "cairo_destroy"):
            getattr(cairo, f).argtypes = [p]
        rsvg.rsvg_handle_new_from_data.restype = p
        rsvg.rsvg_handle_new_from_data.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(p)]
        rsvg.rsvg_handle_render_document.argtypes = [p, p, ctypes.POINTER(d * 4), ctypes.POINTER(p)]
        gobj.g_object_unref.argtypes = [p]
        _libs = cairo, rsvg, gobj
    return _libs


def render(svg, w, h=None):
    """Render SVG text to a float RGBA array (0..1, straight alpha) of w x h pixels."""
    h = h or w
    cairo, rsvg, gobj = _load()
    data = svg.encode()
    err = ctypes.c_void_p()
    handle = rsvg.rsvg_handle_new_from_data(data, len(data), ctypes.byref(err))
    if not handle:
        raise ValueError("librsvg could not read the SVG")
    surf = cairo.cairo_image_surface_create(0, w, h)
    cr = cairo.cairo_create(surf)
    vp = (ctypes.c_double * 4)(0, 0, w, h)
    ok = rsvg.rsvg_handle_render_document(handle, cr, ctypes.byref(vp), ctypes.byref(err))
    cairo.cairo_surface_flush(surf)
    stride = cairo.cairo_image_surface_get_stride(surf)
    buf = np.ctypeslib.as_array(cairo.cairo_image_surface_get_data(surf), (h, stride)).copy()
    cairo.cairo_destroy(cr)
    cairo.cairo_surface_destroy(surf)
    gobj.g_object_unref(handle)
    if not ok:
        raise ValueError("librsvg could not render the SVG")
    bgra = buf[:, :w * 4].reshape(h, w, 4).astype(np.float32) / 255.0
    a = bgra[..., 3:4]
    rgb = np.where(a > 0, bgra[..., 2::-1] / np.maximum(a, 1e-6), 0.0)
    return np.concatenate([np.clip(rgb, 0, 1), a], -1)


def to_image(arr):
    return Image.fromarray((np.clip(arr, 0, 1) * 255 + 0.5).astype(np.uint8), "RGBA")


def from_image(img):
    return np.asarray(img.convert("RGBA"), np.float32) / 255.0


def over(top, under):
    """Composite straight-alpha `top` over `under`."""
    ta, ua = top[..., 3:4], under[..., 3:4]
    a = ta + ua * (1 - ta)
    rgb = (top[..., :3] * ta + under[..., :3] * ua * (1 - ta)) / np.maximum(a, 1e-6)
    return np.concatenate([rgb, a], -1)


def shrink(arr, size):
    """Area-average down to `size` (premultiplied, so edges keep their colour)."""
    prem = np.concatenate([arr[..., :3] * arr[..., 3:4], arr[..., 3:4]], -1)
    chans = [np.asarray(Image.fromarray(prem[..., k], "F").resize((size, size), Image.Resampling.LANCZOS))
             for k in range(4)]
    out = np.clip(np.stack(chans, -1), 0, 1)
    a = out[..., 3:4]
    return np.concatenate([np.clip(out[..., :3] / np.maximum(a, 1e-4), 0, 1), a], -1)


class Svg:
    """An SVG document under construction: `add` markup, `defs` for gradients, filters and clips."""

    def __init__(self, box):
        self.box, self.defs, self.body, self.n = box, [], [], 0

    def uid(self, stem="i"):
        self.n += 1
        return f"{stem}{self.n}"

    def add(self, s):
        self.body.append(s)

    def grad(self, stops, x1=0, y1=0, x2=0, y2=1, units=None):
        """A linear gradient; stops = [(offset, colour[, opacity])]. Returns its url()."""
        g = self.uid("g")
        u = ' gradientUnits="userSpaceOnUse"' if units else ""
        self.defs.append(f'<linearGradient id="{g}" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}"{u}>{_stops(stops)}'
                         "</linearGradient>")
        return f"url(#{g})"

    def radial(self, stops, cx=0.5, cy=0.5, r=0.5, fx=None, fy=None, units=None):
        g = self.uid("r")
        u = ' gradientUnits="userSpaceOnUse"' if units else ""
        f = f' fx="{fx}" fy="{fy}"' if fx is not None else ""
        self.defs.append(f'<radialGradient id="{g}" cx="{cx}" cy="{cy}" r="{r}"{f}{u}>{_stops(stops)}</radialGradient>')
        return f"url(#{g})"

    def blur(self, sd):
        f = self.uid("b")
        self.defs.append(f'<filter id="{f}" x="-60%" y="-60%" width="220%" height="220%">'
                         f'<feGaussianBlur stdDeviation="{sd}"/></filter>')
        return f"url(#{f})"

    def clip(self, d, extra=""):
        c = self.uid("c")
        self.defs.append(f'<clipPath id="{c}"><path d="{d}" {extra}/></clipPath>')
        return f"url(#{c})"

    def text(self):
        x, y, w, h = self.box
        return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{x} {y} {w} {h}">'
                f'<defs>{"".join(self.defs)}</defs>{"".join(self.body)}</svg>')


def _stops(stops):
    return "".join(f'<stop offset="{s[0]}" stop-color="{s[1]}"' + (f' stop-opacity="{s[2]}"' if len(s) > 2 else "") + "/>"
                   for s in stops)


def poly(pts, close=True):
    return "M" + "L".join(f"{x:.2f},{y:.2f}" for x, y in pts) + ("Z" if close else "")


__all__ = ["Svg", "render", "to_image", "from_image", "over", "shrink", "poly", "math", "random", "np", "Image"]
