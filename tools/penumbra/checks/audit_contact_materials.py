#!/usr/bin/env python3
"""Bind archived optical contacts to exact authored material intent, without editing the design."""
import argparse
import cmath
import math
from collections import Counter, defaultdict
import hashlib
import json
from pathlib import Path
import re
import zipfile


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def key(target):
    return json.dumps(target, sort_keys=True, separators=(",", ":"))


def linear_rgb8(x):
    t = x / 255.0
    return t / 12.92 if t <= 0.04045 else ((t + 0.055) / 1.055) ** 2.4


def power_reflectance(cos_i, m):
    cos_t = cmath.sqrt(1 - (1 - cos_i * cos_i) / (m * m))
    return (abs((cos_i - m * cos_t) / (cos_i + m * cos_t)) ** 2 +
            abs((m * cos_i - cos_t) / (m * cos_i + cos_t)) ** 2) / 2


def demonstrate_ambiguity(color, glass_index):
    """Two mathematical families, never fitted/written as material constants."""
    gap_normal = []
    gap_oblique = []
    for c in color:
        air_f0 = linear_rgb8(c)
        if not 0 < air_f0 < 1:
            raise ValueError("fixture requires bounded nonzero saved RGB for each metal channel")
        q = math.sqrt(air_f0) / 2
        n = [(1 - q) / (1 + q), (1 + q) / (1 - q)]
        choices = [complex(v, math.sqrt((air_f0 * (v + 1)**2 - (v - 1)**2) / (1 - air_f0))) for v in n]
        if max(abs(power_reflectance(1, m) - air_f0) for m in choices) > 2e-15:
            raise ValueError("same-air reflectance control failed")
        for angle, differences in ((1.0, gap_normal), (0.5, gap_oblique)):
            a, b = [power_reflectance(angle, m / glass_index) for m in choices]
            if not all(0 <= r <= 1 for r in (a, b)):
                raise ValueError("nonpassive mathematical control")
            differences.append(abs(a - b))
    return max(gap_normal), max(gap_oblique)


def origin_labels(inventory, shot, retained):
    by_id = {key(r["stable_target"]): r for r in inventory}
    if len(by_id) != len(inventory) or any(r["ordinal"] != i or r["stable_target"] is None for i, r in enumerate(inventory)):
        raise ValueError("ambiguous or reordered native inventory")
    glass_keys = [key(x["target"]) for x in shot["optics"]]
    if len(set(glass_keys)) != len(glass_keys):
        raise ValueError("nonunique saved optical targets")
    opaque_keys = [key(r["stable_target"]) for r in inventory if key(r["stable_target"]) not in set(glass_keys)]
    rows = (retained / "private-retained-manifest.txt").read_text().splitlines()
    expected = [f"glass shell-{i:02}.world32" for i in range(len(glass_keys))]
    expected += [f"opaque opaque-{i:03}.world32" for i in range(len(opaque_keys))]
    if rows != expected:
        raise ValueError("retained manifest does not match optical binding and opaque inventory order")
    glass_manifest = json.loads((retained / "private-manifest.json").read_text())
    if [key(r["stable_target"]) for r in glass_manifest] != glass_keys:
        raise ValueError("retained glass targets do not match the saved setup")
    lookup = {}
    groups = defaultdict(list)
    for row, target in zip(rows, glass_keys + opaque_keys):
        role, name = row.split()
        path = retained / name
        n = by_id[target]["triangles"]
        with path.open("rb") as f:
            if f.read(8) != b"PENCERT1" or path.stat().st_size != 8 + n * 36:
                raise ValueError("retained mesh encoding or triangle count drifted")
        sha = digest(path)
        lookup[name] = (target, sha)
        if role == "opaque":
            groups[sha].append(name)
    return by_id, lookup, groups


def material_for(body, appearance, doc, stage):
    target = body["stable_target"]
    # Model look precedence is body, then component, then material; the
    # supported corpus below has no inherited material assignment table.
    if doc.get("materials") or doc.get("material_looks"):
        raise ValueError("archive has material inheritance; this bounded reference does not guess it")
    match = appearance.get("bodies", {}).get(target["definition"])
    inherited = appearance.get("components", {}).get(str(target["component"]))
    look = match if match is not None else inherited
    if look is None or list(look["color"]) != list(body["color"]) or look.get("opacity", 1) != body["opacity"]:
        raise ValueError("saved appearance cannot be uniquely verified against native body color/opacity")
    if body["face_appearances"] != 0:
        raise ValueError("contact face has per-face overrides; whole-body material resolution is unsafe")
    k = key(target)
    result = {
        "saved_body_look_verified": True,
        "color_srgb8": look["color"],
        "opacity": look.get("opacity", 1.0),
        "body_pbr": look.get("pbr"),
        "catalog_surface_bound": k in {key(b["target"]) for b in stage.get("surfaces", [])},
        "clear_coat_bound": k in {key(b["target"]) for b in stage.get("coats", [])},
        "optics_bound": k in {key(b["target"]) for b in stage.get("optics", [])},
        "per_face_appearances": body["face_appearances"],
    }
    result["base_model"] = (
        "explicit_opaque_pbr" if result["body_pbr"] is not None else "plain_saved_rgb_only"
    )
    return result


def audit(design, native, master, retained, contacts, contact_types):
    before = {p: digest(p) for p in (design, native, master, contacts, contact_types)}
    shot = json.loads(master.read_text())
    s = shot["setup"]
    with zipfile.ZipFile(design) as archive:
        if archive.getinfo("document.json").file_size > 32 << 20:
            raise ValueError("bounded archive parser")
        doc = json.loads(archive.read("document.json"))
    if doc["render"]["setups"][shot["name"]] != s:
        raise ValueError("supplied render settings are not the saved archive settings")
    inventory = json.loads(native.read_text())["bodies"]
    if len(inventory) != 511 or len(s["optics"]) != 30:
        raise ValueError("this receipt requires the full Opus optical inventory")
    imap, labels, opaque_by_sha = origin_labels(inventory, s, retained)
    optics = {key(r["target"]): r["optics"] for r in s["optics"]}
    previous = {
        tuple(r["private_labels"]): r for r in json.loads(contacts.read_text())
        if r["classification"] == "contact_confirmed_both"
    }
    contact_kinds = {
        tuple(r["labels"]): r for r in json.loads(contact_types.read_text()) if r["precision"] == "f32"
    }
    if len(previous) != 3 or set(previous) != set(contact_kinds):
        raise ValueError("expected three paired contact certificates")
    private = []
    for (glass, opaque), contact in previous.items():
        if not re.fullmatch(r"shell-[0-9]{2}", glass) or not re.fullmatch(r"other-[0-9]{3}", opaque):
            raise ValueError("invalid private receipt label")
        old, = [r for r in contact["diagnostics"] if r["precision"] == "f32" and r["indices_found"]]
        g, gh = labels[f"{glass}.world32"]
        names = opaque_by_sha[old["subject_sha256"]]
        if len(names) != 1 or old["shell_sha256"] != gh:
            raise ValueError("contact geometry does not resolve uniquely to retained world payload")
        other, _ = labels[names[0]]
        checked = contact_kinds[(glass, opaque)]
        mode = "transverse" if checked["counts"][0] else "shared_support_face"
        if mode == "shared_support_face" and (checked["support_planes"] == 0 or checked["counts"][1] == 0):
            raise ValueError("unqualified shared support face")
        material = material_for(imap[other], doc["appearances"], doc, s)
        if material["optics_bound"] or material["opacity"] != 1.0:
            raise ValueError("coincident subject is not verified opaque")
        if material["body_pbr"] is None or material["body_pbr"]["metallic"] != 1.0:
            raise ValueError("expected the original contact bodies to use explicit rough metal PBR")
        solid_glass = optics[g]
        rn, ro = demonstrate_ambiguity(material["color_srgb8"], solid_glass["ior"])
        private.append({"type": mode, "stable_target": imap[other]["stable_target"], "material": material,
                        "same_air_F0_divergence_in_glass_normal": rn, "same_air_F0_divergence_in_glass_60deg": ro})
        if digest(retained / names[0]) != old["subject_sha256"] or digest(retained / f"{glass}.world32") != gh:
            raise ValueError("retained evidence changed")
    if any(digest(p) != h for p, h in before.items()):
        raise ValueError("one archived input changed")
    summary = {}
    for kind in sorted({p["type"] for p in private}):
        rows = [r["material"] for r in private if r["type"] == kind]
        summary[kind] = {
            "contact_bodies": len(rows),
            "verified_saved_base_models": dict(Counter(r["base_model"] for r in rows)),
            "bound_catalog_surfaces": sum(r["catalog_surface_bound"] for r in rows),
            "bound_clear_coats": sum(r["clear_coat_bound"] for r in rows),
            "per_face_appearances": sum(r["per_face_appearances"] for r in rows),
            "minimum_authored_roughness": min(r["body_pbr"]["roughness"] for r in rows),
            "maximum_authored_roughness": max(r["body_pbr"]["roughness"] for r in rows),
            "max_in_glass_normal_reflectance_divergence_from_same_air_F0": max(
                r["same_air_F0_divergence_in_glass_normal"] for r in private if r["type"] == kind),
            "max_in_glass_60deg_reflectance_divergence_from_same_air_F0": max(
                r["same_air_F0_divergence_in_glass_60deg"] for r in private if r["type"] == kind),

        }
    return {
        "source_unchanged": True, "rendered": False, "contact_bindings_exact": True,
        "mathematical_index_candidates_are_not_authored_optical_constants": True,
        "complex_index_inferred_or_written": False,
        "method": "camera-relative retained payload SHA binding to stable archived material and native inventory",
        "contact_types": summary,
    }, private


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    for n in ("design", "native", "master", "retained", "contacts", "contact_types"):
        cli.add_argument(n, type=Path)
    cli.add_argument("--private-output", type=Path)
    arg = cli.parse_args()
    result, private = audit(arg.design, arg.native, arg.master, arg.retained, arg.contacts, arg.contact_types)
    if arg.private_output:
        with arg.private_output.open("x") as f:
            json.dump(private, f, indent=2)
    print(json.dumps(result, indent=2))
