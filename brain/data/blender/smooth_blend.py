# The smooth-blend kit for Blender (brain/src/agent/blender.rs puts it in front of every Blender code run).
# Smooth blend: a 3D shape is a list of simple shapes that melt into each other (add), carve each other (cut) or trim to
# an overlap (keep). The kit samples the distance to the surface on a grid and wraps a mesh around it (surface nets;
# numpy only, which Blender ships). save_model() saves what was made as a GLB in the 3D models folder, in smooth-blend
# or mesh by how it was built, so Files can show either kind.
import bpy as _bpy
import numpy as _np
import os as _os
import re as _re
import time as _time
import types as _types

_FOLDERS = {"blend": _os.path.join(MODELS_DIR, "smooth-blend"), "mesh": _os.path.join(MODELS_DIR, "mesh")}
_MADE = []
_BEFORE = set(o.name for o in _bpy.data.objects)  # what was there before this run, so save_model knows what is new


def _v(a):
    return _np.asarray(a, float)


# ---- shapes: each gives the distance from points P (N x 3) to its surface (inside is below 0) ----
def _sphere(c, r):
    c = _v(c)
    return lambda P: _np.linalg.norm(P - c, axis=1) - r


def _ellipsoid(c, radii):
    c = _v(c); r = _v(radii)

    def f(P):
        q = (P - c) / r
        k0 = _np.linalg.norm(q, axis=1); k1 = _np.linalg.norm(q / r, axis=1)
        return k0 * (k0 - 1) / _np.maximum(k1, 1e-9)
    return f


def _box(c, size, round=0.0):
    c = _v(c); h = _v(size) / 2 - round

    def f(P):
        q = _np.abs(P - c) - h
        return _np.linalg.norm(_np.maximum(q, 0), axis=1) + _np.minimum(q.max(axis=1), 0) - round
    return f


def _capsule(a, b, r, r2=None):
    a = _v(a); b = _v(b); r2 = r if r2 is None else r2; ba = b - a; L = max(float(ba @ ba), 1e-12)

    def f(P):
        h = _np.clip(((P - a) @ ba) / L, 0, 1)
        return _np.linalg.norm(P - a - _np.outer(h, ba), axis=1) - (r + (r2 - r) * h)
    return f


def _cylinder(a, b, r):
    a = _v(a); b = _v(b); ba = b - a; L = max(float(_np.sqrt(ba @ ba)), 1e-12); u = ba / L

    def f(P):
        t = (P - a) @ u; rad = _np.linalg.norm(P - a - _np.outer(t, u), axis=1)
        d = _np.stack([rad - r, _np.abs(t - L / 2) - L / 2], 1)
        return _np.linalg.norm(_np.maximum(d, 0), axis=1) + _np.minimum(d.max(axis=1), 0)
    return f


def _torus(c, R, r, axis="z"):
    c = _v(c); ax = {"x": 0, "y": 1, "z": 2}[axis]; o = [i for i in range(3) if i != ax]

    def f(P):
        q = P - c
        return _np.sqrt((_np.linalg.norm(q[:, o], axis=1) - R) ** 2 + q[:, ax] ** 2) - r
    return f


def _smin(a, b, k):
    if k <= 0:
        return _np.minimum(a, b)
    h = _np.clip(0.5 + 0.5 * (b - a) / k, 0, 1)
    return b * (1 - h) + a * h - k * h * (1 - h)


def _smax(a, b, k):
    return -_smin(-a, -b, k)


def _field(steps, P, mirror_x):
    if mirror_x:
        P = P.copy(); P[:, 0] = _np.abs(P[:, 0])
    d = _np.full(len(P), 1e9)
    for s in steps:
        op = s.get("op", "add")
        if op == "paint":
            continue
        sd = s["shape"](P); k = float(s.get("blend", 0) or 0)
        if op == "add":
            d = _smin(sd, d, k)
        elif op == "cut":
            d = _smax(d, -sd, k)
        elif op == "keep":
            d = _smax(d, sd, k)
        else:
            raise ValueError("op must be add, cut, keep or paint, not %r" % op)
    return d


def _surface(d, lo, step):
    """Surface nets: one point per grid cell the surface passes through, four-sided faces across each crossing edge."""
    nx, ny, nz = d.shape
    inside = d < 0
    sums = _np.zeros((nx - 1, ny - 1, nz - 1, 3)); counts = _np.zeros((nx - 1, ny - 1, nz - 1))
    faces = []
    for ax in range(3):
        a = [slice(None)] * 3; b = [slice(None)] * 3
        a[ax] = slice(0, -1); b[ax] = slice(1, None)
        d0 = d[tuple(a)]; d1 = d[tuple(b)]
        cross = inside[tuple(a)] != inside[tuple(b)]
        idx = _np.argwhere(cross)
        if not len(idx):
            continue
        v0 = d0[cross]; v1 = d1[cross]
        t = v0 / _np.where(v0 == v1, 1e-12, v0 - v1)
        pt = idx.astype(float); pt[:, ax] += t
        o1, o2 = [i for i in range(3) if i != ax]
        # each edge touches the 4 cells around it: (o1-1|o1, o2-1|o2)
        for d1o in (0, 1):
            for d2o in (0, 1):
                c = idx.copy(); c[:, o1] -= d1o; c[:, o2] -= d2o
                ok = (c[:, o1] >= 0) & (c[:, o2] >= 0) & (c[:, o1] < [nx, ny, nz][o1] - 1) & (c[:, o2] < [nx, ny, nz][o2] - 1) & (c[:, ax] < [nx, ny, nz][ax] - 1)
                cc = c[ok]
                _np.add.at(sums, (cc[:, 0], cc[:, 1], cc[:, 2]), pt[ok])
                _np.add.at(counts, (cc[:, 0], cc[:, 1], cc[:, 2]), 1)
        inner = (idx[:, o1] >= 1) & (idx[:, o2] >= 1) & (idx[:, o1] <= [nx, ny, nz][o1] - 2) & (idx[:, o2] <= [nx, ny, nz][o2] - 2)
        e = idx[inner]; flip = inside[tuple(a)][cross][inner]
        quad = []
        for d1o, d2o in ((1, 1), (0, 1), (0, 0), (1, 0)):
            c = e.copy(); c[:, o1] -= d1o; c[:, o2] -= d2o
            quad.append(c)
        q = _np.stack(quad, 1)  # (n, 4, 3) cells, wound so the face looks along o1 x o2 (+ax, but -y for ax 1)
        if ax == 1:
            flip = ~flip
        q = _np.where(flip[:, None, None], q, q[:, ::-1])  # outward: away from the inside end of the edge
        faces.append(q)
    has = counts > 0
    ids = -_np.ones(counts.shape, _np.int64); ids[has] = _np.arange(int(has.sum()))
    verts = sums[has] / counts[has][:, None] * step + lo
    if not faces:
        return verts, _np.zeros((0, 4), _np.int64)
    q = _np.concatenate(faces)
    f = ids[q[..., 0], q[..., 1], q[..., 2]]
    return verts, f[(f >= 0).all(1)]


def _build(name, steps, bounds=None, step=None, mirror_x=False):
    """Make a Blender object from smooth-blend steps. steps: dicts with op (add, cut, keep or paint), shape,
    blend (how far it melts in; 0 = a sharp edge) and colour (r, g, b from 0 to 1). bounds: two corners of a box
    around the whole thing (left out: worked out from the shapes' size). step: grid size (left out: about 1/120 of
    the biggest side). mirror_x: build the +x half and mirror it (faces, animals)."""
    steps = [dict(s) for s in steps]
    if bounds is None:
        raise ValueError("bounds is needed: two corners of a box around the whole thing, like ((-1,-1,0),(1,1,2))")
    lo = _np.minimum(_v(bounds[0]), _v(bounds[1])); hi = _np.maximum(_v(bounds[0]), _v(bounds[1]))
    span = float((hi - lo).max())
    if not step:
        step = span / 120
    step = max(float(step), span / 400)  # at most 400 points a side, so memory stays small
    lo = lo - 2 * step; hi = hi + 2 * step  # room, so a shape touching the box still closes
    axes = [_np.arange(lo[i], hi[i] + step, step) for i in range(3)]
    shp = tuple(len(x) for x in axes)
    d = _np.empty(shp, _np.float32)
    nyz = shp[1] * shp[2]; per = max(1, int(2_000_000 // nyz))
    YZ = _np.stack(_np.meshgrid(axes[1], axes[2], indexing="ij"), -1).reshape(-1, 2)
    for i0 in range(0, shp[0], per):
        xs = axes[0][i0:i0 + per]
        P = _np.column_stack([_np.repeat(xs, nyz), _np.tile(YZ, (len(xs), 1))])
        d[i0:i0 + len(xs)] = _field(steps, P, mirror_x).reshape(len(xs), shp[1], shp[2])
    verts, faces = _surface(d, lo, step)
    if not len(faces):
        raise ValueError("Nothing to make: no shape crosses the bounds box (check bounds and the add steps)")
    # colour: the nearest added (or painted) shape at each point; later ones win ties
    V = verts.copy()
    if mirror_x:
        V[:, 0] = _np.abs(V[:, 0])
    best = _np.full(len(V), 1e9); col = _np.full((len(V), 3), 0.7)
    for s in steps:
        if s.get("op", "add") not in ("add", "paint") or "colour" not in s and "color" not in s:
            continue
        c = _v(s.get("colour", s.get("color")))[:3]
        sd = s["shape"](V); win = sd <= best + 1e-6
        col[win] = c; best = _np.where(win, sd, best)
    me = _bpy.data.meshes.new(name)
    me.vertices.add(len(verts)); me.vertices.foreach_set("co", verts.astype(_np.float32).ravel())
    me.loops.add(faces.size); me.loops.foreach_set("vertex_index", faces.astype(_np.int32).ravel())
    me.polygons.add(len(faces)); me.polygons.foreach_set("loop_start", (_np.arange(len(faces)) * 4).astype(_np.int32))
    me.update(); me.validate()
    me.polygons.foreach_set("use_smooth", _np.ones(len(me.polygons), bool))
    ca = me.color_attributes.new("Colour", "FLOAT_COLOR", "POINT")
    rgba = _np.column_stack([col, _np.ones(len(col))]).astype(_np.float32)
    if len(ca.data) == len(rgba):
        ca.data.foreach_set("color", rgba.ravel())
    me.update()
    mat = _bpy.data.materials.new(name + " colour")
    mat.use_nodes = True
    nt = mat.node_tree; bsdf = nt.nodes.get("Principled BSDF")
    if bsdf is not None:
        at = nt.nodes.new("ShaderNodeVertexColor"); at.layer_name = "Colour"
        nt.links.new(at.outputs["Color"], bsdf.inputs["Base Color"])
    me.materials.append(mat)
    ob = _bpy.data.objects.new(name, me)
    ob["made_as"] = "smooth blend"
    _bpy.context.scene.collection.objects.link(ob)
    _MADE.append(ob.name)
    return ob


blend = _types.SimpleNamespace(sphere=_sphere, ellipsoid=_ellipsoid, box=_box, capsule=_capsule, cylinder=_cylinder,
                               torus=_torus, build=_build)


def save_model(name, objects=None):
    """Save 3D work as a GLB in the 3D models folder (Files shows it). objects: names or objects; left out: what
    blend.build made in this run, else every mesh made in this run (all the parts, not only the last one, which is
    all Blender keeps selected), else the selected objects, else every mesh in the scene."""
    if objects is None:
        made = [_bpy.data.objects[n] for n in _MADE if n in _bpy.data.objects]
        new = [o for o in _bpy.context.scene.objects if o.type == "MESH" and o.name not in _BEFORE]
        obs = made or new or list(_bpy.context.selected_objects) or [o for o in _bpy.context.scene.objects if o.type == "MESH"]
    else:
        obs = [(_bpy.data.objects[o] if isinstance(o, str) else o) for o in ([objects] if isinstance(objects, (str, _bpy.types.Object)) else objects)]
    obs = [o for o in obs if o is not None]
    if not obs:
        raise ValueError("Nothing to save: no objects")
    way = "blend" if any(o.get("made_as") == "smooth blend" for o in obs) else "mesh"
    folder = _FOLDERS[way]
    _os.makedirs(folder, exist_ok=True)
    stem = _re.sub(r"[^A-Za-z0-9_-]+", "-", str(name).strip()).strip("-")[:60] or "model"  # no spaces: the path stays one word in the reply
    path = _os.path.join(folder, stem + ".glb")
    if _os.path.exists(path):
        path = _os.path.join(folder, "%s-%s.glb" % (stem, _time.strftime("%Y-%m-%d-%H%M%S")))
    for o in _bpy.context.scene.objects:
        o.select_set(False)
    for o in obs:
        o.select_set(True)
    _bpy.context.view_layer.objects.active = obs[0]
    _bpy.ops.export_scene.gltf(filepath=path, export_format="GLB", use_selection=True)
    print("Saved %s (%s)" % (path, "smooth blend" if way == "blend" else "mesh"))
    return path
