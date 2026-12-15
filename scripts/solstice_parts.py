"""Shared partition of the parked Solstice rig for texture and mesh exports."""
from contextlib import contextmanager

import bmesh
import bpy
import numpy as np
from mathutils import Vector

UNIT = 0.000762
# The cabinet holds two to four keys in one row. Previous and Next are the two the rig models;
# the Spotify key and the heart extend the row toward the volume dial.
KEY_COUNTS = range(2, 5)

fastener = bpy.data.objects["Pulley fastener"]
hub = {fastener, *fastener.children_recursive}
# One key is modelled once and drawn at every slot. Its legend is printed at run time per key.
key_pivot = bpy.data.objects["Previous  •  press Z"]
key = {key_pivot, *key_pivot.children_recursive}
# Previous and Next are modelled apart only to set the pitch.
twin_pivot = bpy.data.objects["Next  •  press Z"]
twin = {twin_pivot, *twin_pivot.children_recursive}
bed = bpy.data.objects["Key bed"]
walnut = bpy.data.objects["Walnut  /  carved shoulder and cradle"]


def part(obj):
    if obj.name in {"Level index", "Studio surface"}:
        return None
    if obj in key:
        return "key" if obj.name.startswith("Keycap") else None
    if obj in twin:
        return None
    if obj == bed:
        return "keybed"
    # The pickup swings between the floor of the recess and the carved top.
    # Keep the actual contour of the shoulder as the occluder at every angle.
    if obj.name.startswith(("Walnut  /  lower rail", "Heel  /", "Beam rest",
                            "Cartridge pad", "Concealed bearing", "Thrust washer")):
        return "cradle"
    if obj in hub:
        return "hub"
    if obj.name.startswith(("Bent wire", "Loop anchor", "Aluminium spine")):
        return "drive"
    return {"01.1": "cabinet", "01.2": "cabinet", "01.3": "drive",
            "01.5": "arm"}.get(obj.users_collection[0].name[:4])


def along(obj):
    return -obj.matrix_world.translation.y / UNIT


def pitch():
    return along(twin_pivot) - along(key_pivot)


def toward_dial(slots):
    """World offset that moves something `slots` key pitches toward the volume dial."""
    return Vector((0, pitch() * slots * UNIT, 0))


def grain(obj):
    """Copy the walnut's top-down grain projection onto `obj`, so faces it carves out of the walnut keep the grain."""
    me, world = walnut.data, walnut.matrix_world
    uv = me.uv_layers["Continuous grain"].data
    points, coords = [], []
    for p in me.polygons:
        if (world.to_3x3() @ p.normal).normalized().z > 0.99:
            for i in p.loop_indices:
                w = world @ me.vertices[me.loops[i].vertex_index].co
                points.append((w.x, w.y, 1.0))
                coords.append(tuple(uv[i].uv))
    fit = np.linalg.lstsq(np.array(points), np.array(coords), rcond=None)[0]
    layer = obj.data.uv_layers.new(name="Continuous grain")
    for loop in obj.data.loops:
        w = obj.matrix_world @ obj.data.vertices[loop.vertex_index].co
        layer.data[loop.index].uv = tuple(np.array((w.x, w.y, 1.0)) @ fit)


# Keycap shapes by which end of the row they sit at. Only the row's two ends are rounded.
KEYCAPS = ("dial", "middle", "pulley")


@contextmanager
def keycap(shape):
    """The modelled keycap shaped for a place in the row.

    The rig models Previous and Next as a split pair: each cap is rounded on its outer end and nearly
    square where it meets the other. The Previous cap, rounded toward the dial, ends the row there; its
    mirror image ends it at the pulley; keys between are square at both ends.
    """
    cap = bpy.data.objects["Keycap"]
    modelled = cap.data
    if shape == "dial":
        yield
        return
    bm = bmesh.new()
    bm.from_mesh(modelled)
    everything = lambda: bm.verts[:] + bm.edges[:] + bm.faces[:]
    if shape == "pulley":
        bmesh.ops.scale(bm, vec=(-1, 1, 1), verts=bm.verts[:])
        bmesh.ops.reverse_faces(bm, faces=bm.faces[:])
    else:
        # The rounded end is at negative local x: keep the square end and mirror it.
        bmesh.ops.bisect_plane(bm, geom=everything(), plane_co=(0, 0, 0), plane_no=(-1, 0, 0), clear_outer=True)
        bmesh.ops.mirror(bm, geom=everything(), axis="X", merge_dist=1e-7)
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces[:])
    shaped = modelled.copy()
    bm.to_mesh(shaped)
    bm.free()
    try:
        cap.data = shaped
        bpy.context.view_layer.update()
        yield
    finally:
        cap.data = modelled
        bpy.data.meshes.remove(shaped)
        bpy.context.view_layer.update()


@contextmanager
def key_row(count):
    """The key bed stretched toward the dial to hold `count` keys, with its pocket carved to match.

    The bed's dial end moves whole, so its bevels keep their radius. The walnut's pocket is cut again by
    the stretched bed's outline, raised through the top. Everything is put back afterwards.
    """
    extra = count - 2
    world = bed.matrix_world
    local = world.inverted_safe().to_3x3() @ toward_dial(extra)
    centre = world.translation.y
    saved = [v.co.copy() for v in bed.data.vertices]
    shape = cutter = carve = None
    # Everything below is undone in `finally`, even when setting it up fails part way.
    try:
        for v in bed.data.vertices:
            if (world @ v.co).y > centre:
                v.co += local
        if extra:
            shape = bed.data.copy()
            cutter = bed.copy()
            cutter.data = shape
            cutter.parent = None
            cutter.matrix_world = world.copy()
            bpy.context.scene.collection.objects.link(cutter)
            up = world.inverted_safe().to_3x3() @ Vector((0, 0, 20 * UNIT))
            middle = sum(((world @ v.co).z for v in bed.data.vertices), 0.0) / len(bed.data.vertices)
            for v in cutter.data.vertices:
                if (world @ v.co).z > middle:
                    v.co += up
            for layer in list(cutter.data.uv_layers):
                cutter.data.uv_layers.remove(layer)
            grain(cutter)
            cutter.data.materials.clear()
            cutter.data.materials.append(walnut.material_slots[0].material)
            cutter.hide_render = True
            carve = walnut.modifiers.new("Key pocket", "BOOLEAN")
            carve.operation = "DIFFERENCE"
            carve.solver = "EXACT"
            carve.object = cutter
        bpy.context.view_layer.update()
        yield
    finally:
        if carve:
            walnut.modifiers.remove(carve)
        if cutter:
            bpy.data.objects.remove(cutter)
        if shape:
            bpy.data.meshes.remove(shape)
        for v, co in zip(bed.data.vertices, saved):
            v.co = co
        bpy.context.view_layer.update()
