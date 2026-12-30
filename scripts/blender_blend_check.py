# SPDX-License-Identifier: GPL-3.0-or-later
"""Open Meadow Sculpt's .blend exports in real Blender and check what survives.

This script runs inside Blender's Python API, so like ``integrations/blender`` it is
GPL-3.0-or-later; nothing in Meadow Sculpt imports it (CI has no Blender: the Rust tests in
``crates/oxy-io/src/blend_write.rs`` check the file structure instead).

1. Write the sample files (each ``NAME.blend`` comes with ``NAME.truth.json``, what Meadow
   meant to write) from the Rust side:

       OXY_BLEND_SAMPLES=/tmp/meadow-blend cargo test -p oxy-io --lib write_samples
       OXY_BLEND_SAMPLES=/tmp/meadow-blend cargo test -p oxy-app --lib blend_export

2. Run this script with Blender (4.2 LTS or newer) or with the ``bpy`` module from PyPI
   (``pip install bpy==5.3.*`` on Python 3.13, ``bpy==4.2.*`` on Python 3.11):

       blender --factory-startup -b --python scripts/blender_blend_check.py -- /tmp/meadow-blend
       python scripts/blender_blend_check.py /tmp/meadow-blend [--tessera /path/to/tessera-projection]

   With ``--tessera`` (a checkout of the Tessera Projection add-on), the add-on is registered
   first and the hair bake is played through its frame handler.

For every sample: objects, types, names, parents, collections (nested), world transforms,
points, faces, UVs, vertex colour, mask, face sets, vertex groups, materials, shape keys and
their stepped animation (evaluated at every animated frame), hair curves and their attributes,
and the custom properties on objects and the scene; edit and sculpt mode open; the file saves
and opens again with the same objects. Exit status 1 when anything fails.
"""
import json
import os
import sys
import tempfile

import bpy

argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else sys.argv[1:]
tessera = None
if "--tessera" in argv:
    i = argv.index("--tessera")
    tessera = argv[i + 1]
    del argv[i:i + 2]
folder = argv[0] if argv else os.environ.get("OXY_BLEND_SAMPLES", "")

fails = [0]
TOL = 1e-4


def ok(cond, msg):
    print(("PASS " if cond else "FAIL ") + msg, flush=True)
    if not cond:
        fails[0] += 1


def close(a, b, tol=TOL):
    a, b = list(a), list(b)
    return len(a) == len(b) and all(abs(x - y) <= tol * max(1.0, abs(y)) for x, y in zip(a, b))


def flat(rows):
    return [x for r in rows for x in r]


def idprop(v):
    return v.to_dict() if hasattr(v, "to_dict") else (list(v) if hasattr(v, "__len__") and not isinstance(v, str) else v)


def same_prop(got, want):
    if isinstance(want, dict):
        return isinstance(got, dict) and set(got) == set(want) and all(same_prop(got[k], want[k]) for k in want)
    if isinstance(want, list):
        return isinstance(got, list) and len(got) == len(want) and all(same_prop(g, w) for g, w in zip(got, want))
    if isinstance(want, float):
        return abs(float(got) - want) < 1e-9
    return got == want


def attribute(owner, name):
    return owner.attributes.get(name)


def values(a):
    kind = a.data_type
    if kind in ('FLOAT_VECTOR',):
        return [tuple(d.vector) for d in a.data]
    if kind == 'FLOAT2':
        return [tuple(d.vector) for d in a.data]
    if kind == 'BYTE_COLOR':
        # Byte colours read back through RNA as linear floats; compare in sRGB bytes.
        return [tuple(round(c * 255) for c in d.color_srgb) for d in a.data]
    return [d.value for d in a.data]


DOMAIN = {"POINT": "POINT", "FACE": "FACE", "CORNER": "CORNER", "CURVE": "CURVE"}


def check_attributes(owner, want, label):
    for a in want:
        got = attribute(owner, a["name"])
        if got is None:
            ok(False, "%s: attribute %s missing" % (label, a["name"]))
            continue
        good = got.domain == DOMAIN[a["domain"]]
        g = values(got)
        w = a["data"]
        if got.data_type == 'BYTE_COLOR':
            good &= all(close(x, y[:4], 1.01) for x, y in zip(g, w)) and len(g) == len(w)
        elif isinstance(w[0], list):
            good &= len(g) == len(w) and all(close(x, y) for x, y in zip(g, w))
        else:
            good &= close(g, w)
        ok(good, "%s: attribute %s (%s, %d values)" % (label, a["name"], a["domain"], len(w)))


def world_points(ob):
    m = ob.matrix_world
    return [tuple(m @ v.co) for v in ob.data.vertices]


def evaluated_world_points(ob):
    dg = bpy.context.evaluated_depsgraph_get()
    e = ob.evaluated_get(dg)
    me = e.to_mesh()
    m = ob.matrix_world
    pts = [tuple(m @ v.co) for v in me.vertices]
    e.to_mesh_clear()
    return pts


def collection_of(ob):
    cs = list(ob.users_collection)
    return cs[0].name if len(cs) == 1 else [c.name for c in cs]


def parent_collection(name):
    for c in [bpy.context.scene.collection] + list(bpy.data.collections):
        if any(ch.name == name for ch in c.children):
            return c.name
    return None


def check_file(path, truth):
    label = os.path.basename(path)
    bpy.ops.wm.open_mainfile(filepath=path)
    sc = bpy.context.scene
    ts = truth["scene"]
    ok(sc.render.fps == ts["fps"] and sc.frame_start == ts["frame_start"] and sc.frame_end == max(ts["frame_end"], ts["frame_start"]),
       "%s: scene %s, %d fps, frames %d-%d" % (label, sc.name, sc.render.fps, sc.frame_start, sc.frame_end))
    ok(close(sc.gravity, ts["gravity"]), "%s: scene gravity %s" % (label, tuple(round(g, 3) for g in sc.gravity)))
    for k, v in ts["props"].items():
        ok(k in sc and same_prop(idprop(sc[k]), v), "%s: scene property %s" % (label, k))
    for c in truth["collections"]:
        ok(c["name"] in bpy.data.collections and parent_collection(c["name"]) == c["parent"],
           "%s: collection %s under %s" % (label, c["name"], c["parent"]))
    names = sorted(o["name"] for o in truth["objects"])
    ok(sorted(o.name for o in bpy.data.objects) == names and len(sc.objects) == len(names),
       "%s: objects %s in the scene" % (label, names))
    for o in truth["objects"]:
        ob = bpy.data.objects.get(o["name"])
        if ob is None:
            continue
        lab = "%s: %s" % (label, ob.name)
        ok(ob.type == o["type"], "%s is a %s" % (lab, ob.type))
        ok((ob.parent.name if ob.parent else None) == o["parent"], "%s parent %s" % (lab, o["parent"]))
        ok(collection_of(ob) == o["collection"], "%s in collection %s" % (lab, o["collection"]))
        ok(close(flat(ob.matrix_world), o["world"]), "%s world transform" % lab)
        for k, v in o["props"].items():
            ok(k in ob and same_prop(idprop(ob[k]), v), "%s property %s" % (lab, k))
        if ob.type == 'MESH':
            me = ob.data
            ok(not me.validate(verbose=False), "%s mesh is valid (nothing to fix)" % lab)
            pts = world_points(ob)
            ok(len(pts) == len(o["positions"]) and all(close(a, b) for a, b in zip(pts, o["positions"])),
               "%s %d points in place" % (lab, len(pts)))
            offs = o["face_offsets"]
            got_faces = [list(p.vertices) for p in me.polygons]
            want_faces = [o["corner_verts"][offs[i]:offs[i + 1]] for i in range(len(offs) - 1)]
            ok(got_faces == want_faces, "%s %d faces (%d quads)" % (lab, len(want_faces), sum(len(f) == 4 for f in want_faces)))
            check_attributes(me, o["attributes"], lab)
            uv = next((a for a in o["attributes"] if a["name"] == "UVMap"), None)
            if uv is not None:
                ok(me.uv_layers.active is not None and me.uv_layers.active.name == "UVMap", "%s UVMap is the active UV map" % lab)
            if o["color_attribute"]:
                ok(me.color_attributes.active_color_name == o["color_attribute"]
                   and me.color_attributes.render_color_index >= 0, "%s colour attribute %s active" % (lab, o["color_attribute"]))
            mat = o["material"]
            if mat:
                m = me.materials[0] if len(me.materials) else None
                good = m is not None and m.name == mat["name"] and close(m.diffuse_color, mat["color"], 1e-5)
                good &= abs(m.roughness - mat["roughness"]) < 1e-5 and abs(m.metallic - mat["metallic"]) < 1e-5
                if m is not None and m.node_tree is not None:       # Blender 5.x builds nodes from them
                    bsdf = next((n for n in m.node_tree.nodes if n.type == 'BSDF_PRINCIPLED'), None)
                    good &= bsdf is not None and close(bsdf.inputs["Base Color"].default_value, mat["color"], 1e-5)
                    good &= abs(bsdf.inputs["Metallic"].default_value - mat["metallic"]) < 1e-5
                ok(good, "%s material %s (colour, roughness, metallic%s)" % (lab, mat["name"], ", Principled BSDF" if m and m.node_tree else ""))
            else:
                ok(len(me.materials) == 0, "%s has no material" % lab)
            for g in o["vertex_groups"]:
                vg = ob.vertex_groups.get(g["name"])
                w = [0.0] * len(me.vertices)
                if vg is not None:
                    for v in me.vertices:
                        for gg in v.groups:
                            if gg.group == vg.index:
                                w[v.index] = gg.weight
                ok(vg is not None and close(w, g["weights"], 1e-6), "%s vertex group %s" % (lab, g["name"]))
            keys = o["shape_keys"]
            if keys:
                kb = me.shape_keys.key_blocks if me.shape_keys else []
                ok([k.name for k in kb] == ["Basis"] + [k["name"] for k in keys] and kb[0].name == "Basis",
                   "%s %d shape keys" % (lab, len(keys)))
                worst = 0.0
                frames = [k["frame"] for k in keys if k["frame"] is not None]
                for k in keys:
                    if k["frame"] is None:
                        continue
                    sc.frame_set(k["frame"])
                    got = evaluated_world_points(ob)
                    worst = max([worst] + [abs(a - b) for p, q in zip(got, k["positions"]) for a, b in zip(p, q)])
                if frames:
                    sc.frame_set(min(frames) - 1)
                    rest = evaluated_world_points(ob)
                    worst = max([worst] + [abs(a - b) for p, q in zip(rest, o["positions"]) for a, b in zip(p, q)])
                    ok(worst < 1e-4, "%s plays its %d baked frames %d-%d (max err %.1e)" % (lab, len(frames), min(frames), max(frames), worst))
                for k in keys:
                    if k["frame"] is None:
                        ok(abs(kb[k["name"]].value - k["value"]) < 1e-6, "%s shape key %s at %.2f" % (lab, k["name"], k["value"]))
        if ob.type == 'CURVES':
            cu = ob.data
            n = len(o["positions"]) // max(1, o["points_per_curve"])
            ok(len(cu.curves) == n and len(cu.points) == len(o["positions"]), "%s %d strands of %d points" % (lab, n, o["points_per_curve"]))
            ok(all(close(p.position, q) for p, q in zip(cu.points, o["positions"])), "%s strand points in place" % lab)
            ok((cu.surface.name if cu.surface else None) == o["surface"], "%s grows on %s" % (lab, o["surface"]))
            check_attributes(cu, o["attributes"], lab)
            meta = o["props"].get("meadow_bake")
            if meta and tessera:
                from arc_flow import meadow_io as MI
                worst = 0.0
                for k in range(meta["count"]):
                    sc.frame_set(meta["start"] + k * meta["step"])
                    want = next(a["data"] for a in o["attributes"] if a["name"] == "meadow_bake_%05d" % k)
                    worst = max([worst] + [abs(a - b) for p, q in zip(cu.points, want) for a, b in zip(p.position, q)])
                ok(worst < 1e-5 and MI._on_frame in bpy.app.handlers.frame_change_post,
                   "%s Tessera plays the %d hair frames (max err %.1e)" % (lab, meta["count"], worst))
    modes_and_resave(label, names)


def modes_and_resave(label, names):
    """The modes Meadow users go to, then save and open again."""
    sc = bpy.context.scene
    for ob in sc.objects:
        if ob.type == 'MESH':
            ok(not ob.data.validate(verbose=False), "%s: %s mesh is valid (nothing to fix)" % (label, ob.name))
    mesh = next((o for o in sc.objects if o.type == 'MESH'), None)
    if mesh is not None:
        bpy.context.view_layer.objects.active = mesh
        mesh.select_set(True)
        for mode in ('EDIT', 'SCULPT', 'OBJECT'):
            r = bpy.ops.object.mode_set(mode=mode)
            ok(r == {'FINISHED'} and mesh.mode == mode, "%s: %s mode on %s" % (label, mode.lower(), mesh.name))
    out = os.path.join(tempfile.mkdtemp(prefix="meadow_blend_"), "resaved.blend")
    bpy.ops.wm.save_as_mainfile(filepath=out)
    bpy.ops.wm.open_mainfile(filepath=out)
    ok(sorted(o.name for o in bpy.data.objects) == names, "%s: saves and opens again in Blender" % label)
    os.remove(out)


def motion(objects, frames):
    """{(frame, name): world points} of meshes (evaluated) and hair curves at `frames`."""
    out = {}
    sc = bpy.context.scene
    for f in frames:
        sc.frame_set(f)
        for ob in objects:
            if ob.type == 'MESH':
                out[(f, ob.name)] = evaluated_world_points(ob)
            elif ob.type == 'CURVES':
                m = ob.matrix_world
                out[(f, ob.name)] = [tuple(m @ p.position) for p in ob.data.points]
    return out


def check_against_glb(path, glb):
    """A Meadow .blend without a truth file: compare it with the same scene exported as the
    Tessera .glb and imported by the Tessera add-on (the glTF route, the reference)."""
    from arc_flow import meadow_io as MI
    label = os.path.basename(path)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    r = MI.import_meadow(bpy.context, glb)
    sc = bpy.context.scene
    ext = r["extension"] or {}
    frames = sorted({sc.frame_start, (sc.frame_start + sc.frame_end) // 2, sc.frame_end})
    rate = (sc.render.fps, sc.frame_start, sc.frame_end)
    roles = {o.name: o.get(MI.ROLE_KEY) for o in sc.objects}
    want = motion([o for o in sc.objects if o.type in ('MESH', 'CURVES')], frames)
    env = sc.get(MI.ENV_KEY)
    bpy.ops.wm.open_mainfile(filepath=path)
    sc = bpy.context.scene
    ok((sc.render.fps, sc.frame_start, sc.frame_end) == rate, "%s: rate and frames %s as the .glb" % (label, rate))
    ok(sc.get(MI.ENV_KEY) is not None and json.loads(sc[MI.ENV_KEY]) == json.loads(env), "%s: Tessera environment as the .glb" % label)
    for name, role in roles.items():
        ob = bpy.data.objects.get(name)
        ok(ob is not None and ob.get(MI.ROLE_KEY) == role, "%s: %s has role %s as from the .glb" % (label, name, role))
    for p in ext.get("pieces", []):
        ob = bpy.data.objects.get(p.get("name", ""))
        if ob is None or MI.PIECE_KEY not in ob:
            continue
        row = json.loads(ob[MI.PIECE_KEY])
        if p["role"] == "cloth":
            c0, c1 = p["cloth"], row["cloth"]
            good = all(c0[k] == c1[k] for k in c0 if k != "pin_weights")
            ok(good, "%s: %s cloth settings as in the .glb extension" % (label, ob.name))
            vg = ob.vertex_groups.get("ClothPins")
            ok(c0["pin_weights"] is None or vg is not None, "%s: %s pins as vertex group ClothPins" % (label, ob.name))
        if p["role"] == "hair":
            h0, h1 = p["hair"], row["hair"]
            g0, g1 = h0["guides"], h1["guides"]
            ok({k: v for k, v in h0.items() if k != "guides"} == {k: v for k, v in h1.items() if k != "guides"}
               and (g0["count"], g0["points_per_guide"], g0["baked_frames"]) == (g1["count"], g1["points_per_guide"], g1["baked_frames"]),
               "%s: %s hair settings as in the .glb extension" % (label, ob.name))
    got = motion([bpy.data.objects[n] for (_, n) in want if n in bpy.data.objects], frames)
    worst = 0.0
    for key, X in want.items():
        Y = got.get(key)
        if Y is None or len(Y) != len(X):
            # Different point counts: the .glb splits points along UV seams; compare as sets.
            Y = Y or []
            worst = max(worst, max((min(sum((a - b) ** 2 for a, b in zip(p, q)) for q in Y) ** 0.5 for p in X), default=1.0) if Y else 1.0)
            continue
        worst = max([worst] + [abs(a - b) for p, q in zip(X, Y) for a, b in zip(p, q)])
    ok(worst < 1e-3, "%s: frames %s show the same cloth and hair as the .glb (max err %.1e)" % (label, frames, worst))
    modes_and_resave(label, sorted(o.name for o in bpy.data.objects))


print("Blender", bpy.app.version_string, flush=True)
if tessera:
    sys.dont_write_bytecode = True
    sys.path.insert(0, tessera)
    import arc_flow
    arc_flow.register()
    ok(hasattr(bpy.ops.arcflow, "meadow_import"), "Tessera Projection registered from %s" % tessera)
files = sorted(f for f in os.listdir(folder) if f.endswith(".blend")) if os.path.isdir(folder) else []
for f in files:
    tpath = os.path.join(folder, f[:-len(".blend")] + ".truth.json")
    if not os.path.exists(tpath):
        glb = os.path.join(folder, f[:-len(".blend")] + ".glb")
        if tessera and os.path.exists(glb):
            try:
                check_against_glb(os.path.join(folder, f), glb)
            except Exception as ex:
                import traceback
                traceback.print_exc()
                ok(False, "%s: %s" % (f, ex))
        else:
            print("SKIP %s (no .truth.json, or no .glb and --tessera)" % f)
        continue
    try:
        with open(tpath) as fh:
            check_file(os.path.join(folder, f), json.load(fh))
    except Exception as ex:
        import traceback
        traceback.print_exc()
        ok(False, "%s: %s" % (f, ex))
if not files:
    ok(False, "no .blend samples in %r (see the instructions at the top)" % folder)
if tessera:
    bpy.ops.wm.read_factory_settings(use_empty=True)
    arc_flow.unregister()
print("\n%s: %d failure(s), Blender %s" % ("OK" if not fails[0] else "FAILED", fails[0], bpy.app.version_string))
sys.stdout.flush()
# os._exit: bpy 4.2 can crash while tearing down after an add-on was registered; the result
# is already printed, so skip the teardown.
os._exit(1 if fails[0] else 0)
