"""Runs inside Blender, see blender.rs. Writes what the open file shows as a GLB file, and a few facts as JSON."""
import json
import sys

import bpy

SOLID = {"MESH", "CURVE", "SURFACE", "META", "FONT"}
MOST = 6_000_000  # faces; above this, smoothing modifiers are switched off
SMOOTHING = {"SUBSURF", "MULTIRES", "REMESH"}

out, facts = sys.argv[sys.argv.index("--") + 1:][:2]
scene, layer = bpy.context.scene, bpy.context.view_layer
if bpy.context.object and bpy.context.object.mode != "OBJECT":
    bpy.ops.object.mode_set(mode="OBJECT")


def shown():
    return [o for o in layer.objects if o.type in SOLID and o.visible_get()]


# Helpers, such as the bodies that cut holes, are usually shown as wires only
if any(o.display_type not in {"WIRE", "BOUNDS"} for o in shown()):
    for o in shown():
        if o.display_type in {"WIRE", "BOUNDS"}:
            o.hide_set(True)


def faces():
    total, graph = 0, bpy.context.evaluated_depsgraph_get()
    for o in shown():
        if o.type == "MESH":
            total += len(o.evaluated_get(graph).data.polygons)
    return total


count = faces()
if count > MOST:
    for o in shown():
        for m in o.modifiers:
            if m.type in SMOOTHING:
                m.show_viewport = False
    layer.update()

# Names of the settings differ between Blender versions, so pass only those this one knows
wanted = {"filepath": out, "export_format": "GLB", "use_visible": bool(shown()), "use_active_scene": True,
          "export_apply": True, "export_yup": False, "export_image_format": "NONE", "export_animations": False,
          "export_cameras": False, "export_lights": False, "export_extras": False, "export_texcoords": False,
          "export_skins": False, "export_morph": False}
known = bpy.ops.export_scene.gltf.get_rna_type().properties.keys()
bpy.ops.export_scene.gltf(**{k: v for k, v in wanted.items() if k in known})
units = scene.unit_settings
# "Metric, metres, scale 1" is how every new file starts, and says nothing about what the numbers mean
chosen = units.system == "IMPERIAL" or units.system == "METRIC" and (
    abs(units.scale_length - 1) > 1e-6 or units.length_unit not in {"METERS", "ADAPTIVE"})
with open(facts, "w", encoding="utf-8") as f:
    json.dump({"real_units": chosen, "scale": units.scale_length, "objects": len(shown())}, f)
