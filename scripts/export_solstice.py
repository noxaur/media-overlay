"""blender -b docs/vinyl-3d/Solstice.blend --python-exit-code 1 -P scripts/export_solstice.py"""
import math
from pathlib import Path
import struct
import sys

import bpy

root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root / "scripts"))
from solstice_parts import KEYCAPS, KEY_COUNTS, key_row, keycap, part

bpy.context.scene.frame_set(1)
unit = 0.000762


class Mesh:
    def __init__(self):
        self.vertices = {}
        self.indices = []

    def vertex(self, x, y, z, material):
        # Signed hundredths of a drawing unit, relative to the record face.
        key = (round(x * 100), round(y * 100), round(z * 100), material)
        return self.vertices.setdefault(key, len(self.vertices))

    def save(self, name):
        path = root / "assets" / "solstice" / (name + ".mesh")
        with path.open("wb") as f:
            f.write(struct.pack("<I", len(self.vertices)))
            for v in self.vertices:
                f.write(struct.pack("<4h", *v))
            f.write(struct.pack(f"<{len(self.indices)}H", *self.indices))


def add(group, obj):
    graph = bpy.context.evaluated_depsgraph_get()
    evaluated = obj.evaluated_get(graph)
    mesh = evaluated.to_mesh()
    mesh.calc_loop_triangles()
    material = obj.active_material.name if obj.active_material else ""
    kind = 1 if "walnut" in material else 2 if material.startswith(("Stainless", "Anodised")) else 0
    if material.startswith("Clear cast acrylic"):
        kind = 6
    ids = []
    for v in mesh.vertices:
        x, y, z = evaluated.matrix_world @ v.co / unit
        ids.append(group.vertex(-y, -x, z - 15.9, kind))
    if kind == 6:
        # The acrylic bake includes transmission through the entire bracket.
        # Only its upper surface should contribute to the blended projection.
        normal_matrix = evaluated.matrix_world.to_3x3().inverted().transposed()
    for tri in mesh.loop_triangles:
        if kind == 6 and (normal_matrix @ tri.normal).normalized().z < 0.5:
            continue
        indices = [ids[i] for i in tri.vertices]
        if len(set(indices)) == 3:
            group.indices.extend(indices)
    evaluated.to_mesh_clear()


groups = {}
for obj in bpy.context.scene.objects:
    name = part(obj) if obj.type in {"MESH", "CURVE", "FONT"} else None
    if name and name not in {"cabinet", "keybed", "key"}:
        add(groups.setdefault(name, Mesh()), obj)
for shape in KEYCAPS:
    with keycap(shape):
        add(groups.setdefault(f"key-{shape}", Mesh()), bpy.data.objects["Keycap"])
# The cabinet and bed for each row length: the bed stretched toward the dial, the pocket carved to fit.
for count in KEY_COUNTS:
    with key_row(count):
        for obj in bpy.context.scene.objects:
            name = part(obj) if obj.type in {"MESH", "CURVE", "FONT"} else None
            if name in {"cabinet", "keybed"}:
                add(groups.setdefault(f"{name}{count}", Mesh()), obj)

# Match the procedural pressing's outer radius. The record, bright reveal and
# turned aluminium rim share one wall so there are no gaps as the deck tilts.
rim = groups["platter"] = Mesh()
for top, bottom, material in [(0, -2.7, 3), (-2.7, -3.4, 4), (-3.4, -9.3, 5)]:
    for i in range(192):
        corners = []
        for j in (i, i + 1):
            a = math.tau * j / 192
            for z in (top, bottom):
                corners.append(rim.vertex(math.cos(a) * 202.857, math.sin(a) * 202.857, z, material))
        a, b, c, d = corners
        rim.indices.extend((a, b, c, c, b, d))
        if top == 0:
            rim.indices.extend((a, c, rim.vertex(0, 0, 0, 3)))

for name, mesh in groups.items():
    mesh.save(name)
