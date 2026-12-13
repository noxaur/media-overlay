"""Shared partition of the parked Solstice rig for texture and mesh exports."""
import bpy

fastener = bpy.data.objects["Pulley fastener"]
hub = {fastener, *fastener.children_recursive}


def part(obj):
    if obj.name in {"Level index", "Studio surface"}:
        return None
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
