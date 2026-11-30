"""
Convert every .fbx in one directory (one character) to its own .glb.

All files are validated first; nothing is written if any check fails:
  - every file that contains a model has the same model
  - exactly one file has the model and no animation; its .glb keeps the model
  - every file's skeleton matches that model's skeleton
  - every other file has an animation, and its .glb keeps only skeleton + clip

Positions are compared in world space with --tolerance-mm (default 1).

    blender --background --python convert_fbx_dir.py -- IN_DIR OUT_DIR [--tolerance-mm N]
"""

import argparse
import os
import sys

import bpy
import numpy as np

parser = argparse.ArgumentParser(prog="convert_fbx_dir.py")
parser.add_argument("in_dir")
parser.add_argument("out_dir")
parser.add_argument("--tolerance-mm", type=float, default=1.0)
args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else [])
tolerance = args.tolerance_mm / 1000.0


def import_fbx(path):
    bpy.ops.wm.read_homefile(use_empty=True, use_factory_startup=True)
    bpy.ops.import_scene.fbx(filepath=path)
    armatures = [o for o in bpy.data.objects if o.type == "ARMATURE"]
    if len(armatures) != 1:
        raise ValueError(f"expected 1 armature, found {len(armatures)}")
    return armatures[0]


# Mixamo FBX files also carry the source character's "Take 001" action, which
# is not the downloaded animation. Since Blender 4.4 the action slot must also
# be bound or nothing animates.
def bind_action(armature):
    mixamo = [a for a in bpy.data.actions if "mixamo" in a.name.lower()]
    if not mixamo or armature.animation_data is None:
        return None
    action = mixamo[0]
    armature.animation_data.action = action
    if armature.animation_data.action_suitable_slots:
        armature.animation_data.action_slot = armature.animation_data.action_suitable_slots[0]
    return action


def animated_bones(action):
    bones = set()
    if action is None:
        return bones
    for layer in action.layers:
        for strip in layer.strips:
            for channelbag in strip.channelbags:
                for fcurve in channelbag.fcurves:
                    if fcurve.data_path.startswith('pose.bones["'):
                        bones.add(fcurve.data_path.split('"')[1])
    return bones


def world_vertices(mesh_objects):
    chunks = []
    for obj in sorted(mesh_objects, key=lambda o: o.name):
        co = np.empty(len(obj.data.vertices) * 3, dtype=np.float64)
        obj.data.vertices.foreach_get("co", co)
        co = co.reshape(-1, 3)
        m = np.array(obj.matrix_world)
        chunks.append(co @ m[:3, :3].T + m[:3, 3])
    return np.concatenate(chunks) if chunks else np.empty((0, 3))


def skeleton(armature):
    m = armature.matrix_world
    return {
        b.name: (
            b.parent.name if b.parent else None,
            np.array(m @ b.head_local),
            np.array(m @ b.tail_local),
        )
        for b in armature.data.bones
    }


def inspect(path):
    armature = import_fbx(path)
    meshes = [o for o in bpy.data.objects if o.type == "MESH"]
    return {
        "model": world_vertices(meshes) if meshes else None,
        "skeleton": skeleton(armature),
        "animated_bones": animated_bones(bind_action(armature)),
    }


def max_distance(a, b):
    return float(np.max(np.linalg.norm(a - b, axis=1))) if len(a) else 0.0


def compare_models(name, info, ref_name, ref):
    if info.shape != ref.shape:
        return [f"{name}: model differs from {ref_name} "
                f"({len(info)} vertices vs {len(ref)})"]
    d = max_distance(info, ref)
    if d > tolerance:
        return [f"{name}: model differs from {ref_name} "
                f"(vertices up to {d * 1000:.2f} mm apart)"]
    return []


def compare_skeletons(name, skel, ref_name, ref):
    errors = []
    missing, extra = sorted(ref.keys() - skel.keys()), sorted(skel.keys() - ref.keys())
    if missing:
        errors.append(f"{name}: skeleton lacks bones of {ref_name}: {', '.join(missing)}")
    if extra:
        errors.append(f"{name}: skeleton has bones not in {ref_name}: {', '.join(extra)}")
    for bone in sorted(skel.keys() & ref.keys()):
        parent, head, tail = skel[bone]
        ref_parent, ref_head, ref_tail = ref[bone]
        if parent != ref_parent:
            errors.append(f"{name}: bone {bone!r} has parent {parent!r}, {ref_name} has {ref_parent!r}")
            continue
        d = max(np.linalg.norm(head - ref_head), np.linalg.norm(tail - ref_tail))
        if d > tolerance:
            errors.append(f"{name}: bone {bone!r} is {d * 1000:.2f} mm from its position in {ref_name}")
    return errors


def validate(infos):
    errors = []
    model_files = [n for n, i in infos.items() if i["model"] is not None]
    if not model_files:
        return None, ["no file contains a model"]

    ref_model = model_files[0]
    for name in model_files[1:]:
        errors += compare_models(name, infos[name]["model"], ref_model, infos[ref_model]["model"])

    bases = [n for n in model_files if not infos[n]["animated_bones"]]
    if len(bases) != 1:
        found = ", ".join(bases) if bases else "none"
        errors.append(f"expected exactly 1 file with the model and no Mixamo animation, found: {found}")
        return None, errors
    base = bases[0]

    ref_skel = infos[base]["skeleton"]
    for name, info in infos.items():
        if name == base:
            continue
        if not info["animated_bones"]:
            errors.append(f"{name}: has no animation")
            continue
        errors += compare_skeletons(name, info["skeleton"], base, ref_skel)
        unknown = sorted(info["animated_bones"] - ref_skel.keys())
        if unknown:
            errors.append(f"{name}: animates bones not in {base}: {', '.join(unknown)}")
    return base, errors


def export(path, out_path, keep_model):
    armature = import_fbx(path)
    bind_action(armature)
    if not keep_model:
        for obj in [o for o in bpy.data.objects if o is not armature]:
            bpy.data.objects.remove(obj, do_unlink=True)
        bpy.data.orphans_purge(do_recursive=True)

    bpy.ops.object.select_all(action="SELECT")
    bpy.ops.export_scene.gltf(
        filepath=out_path,
        export_format="GLB",
        use_selection=True,
        export_animation_mode="ACTIVE_ACTIONS",
    )


def main():
    names = sorted(f for f in os.listdir(args.in_dir) if f.lower().endswith(".fbx"))
    infos = {}
    errors = []
    for name in names:
        print(f"Inspecting {name}")
        try:
            infos[name] = inspect(os.path.join(args.in_dir, name))
        except Exception as e:
            errors.append(f"{name}: {e}")

    base, validation_errors = validate(infos) if infos else (None, ["no .fbx files"])
    errors += validation_errors
    if errors:
        print(f"\nERROR in {args.in_dir} (tolerance {args.tolerance_mm} mm), nothing written:",
              file=sys.stderr)
        for e in errors:
            print(f"  - {e}", file=sys.stderr)
        sys.exit(1)

    os.makedirs(args.out_dir, exist_ok=True)
    for name in names:
        out_name = os.path.splitext(name)[0].strip().replace(" ", "_") + ".glb"
        kind = "model" if name == base else "animation"
        print(f"Exporting {name} -> {out_name} ({kind})")
        export(os.path.join(args.in_dir, name), os.path.join(args.out_dir, out_name), name == base)


main()
