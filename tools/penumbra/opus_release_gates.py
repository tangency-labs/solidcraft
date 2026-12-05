#!/usr/bin/env python3
"""Read-only inventory and benchmark gates for Opus IV and Opus V.

These are admission/intent checks. They do not prove mesh blob identity,
raster correctness, physical accuracy, or a release-quality image.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import stat

import opus_v_vehicle

BASE = {
    "body_count": 511,
    "triangles": 729874,
    "texture_assignments": 104,
    "clearcoats": 6,
    "optical_bodies": 30,
    "transparent_shadow_requests": 30,
    "area_lights": 4,
    "point_lights": 5,
    "spot_lights": 2,
    "aging_layers": 7,
}
OUTPUT = {"width": 3840, "height": 2160, "samples": 256, "depth": 16, "tone_map": "aces_fitted"}
GROUPS = {"optical", "materials", "mechanical", "vehicle", "backdrop"}

DEFAULT_EVIDENCE = Path(__file__).with_name("evidence").resolve()
SOURCE_AUTHORITY_NAME = "opus-full-original-audit.json"
SOURCE_AUTHORITY_PIN = "9afc569e239b7b7eb25362c186e8e2b58499338a6ce443fbe6ee3158e5d0bc28"
CAPTURE_LIMIT = 16 << 20
AUTHORITY_LIMIT = 256 << 10
SHA256 = re.compile(r"[a-f0-9]{64}\Z")


class Refused(ValueError):
    """The evidence cannot support the requested claim."""


def need(test, message):
    if not test:
        raise Refused(message)


def object_without_duplicate_keys(pairs):
    out = {}
    for k, v in pairs:
        need(k not in out, "duplicate JSON key")
        out[k] = v
    return out


def _read_json(path, trusted_pin, limit):
    """Hash and decode one bounded snapshot, never hash then reopen by path."""
    if trusted_pin is not None:
        need(type(trusted_pin) is str and SHA256.fullmatch(trusted_pin), "invalid capture pin")
    need(path.is_file() and not path.is_symlink(), "capture is not a regular file")
    flags = os.O_RDONLY | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_NOFOLLOW", 0)
    fd = os.open(path, flags)
    with os.fdopen(fd, "rb") as file:
        meta = os.fstat(file.fileno())
        need(stat.S_ISREG(meta.st_mode) and 0 < meta.st_size <= limit, "capture exceeds its byte budget")
        raw = file.read(limit + 1)
    need(len(raw) <= limit and len(raw) == meta.st_size, "capture length changed or exceeds its byte budget")
    if trusted_pin is not None:
        need(hashlib.sha256(raw).hexdigest() == trusted_pin, "capture does not match the authorized pin")

    def bad(_):
        raise Refused("nonfinite JSON value")

    def finite_float(value):
        answer = float(value)
        need(math.isfinite(answer), "nonfinite JSON value")
        return answer

    try:
        return json.loads(raw, object_pairs_hook=object_without_duplicate_keys,
                          parse_constant=bad, parse_float=finite_float)
    except RecursionError as exc:
        raise Refused("capture JSON nesting exceeds the parser budget") from exc


def read(path, trusted_pin=None, *, limit=CAPTURE_LIMIT):
    """Read an object-shaped inventory, settings, or evidence receipt."""
    answer = _read_json(path, trusted_pin, limit)
    need(type(answer) is dict, "capture must be a JSON object")
    return answer


def read_native_readback(path, trusted_pin=None):
    """Read the four ordered responses of the historical Opus V staging RPC."""
    rows = _read_json(path, trusted_pin, CAPTURE_LIMIT)
    need(type(rows) is list and len(rows) == 4 and all(type(r) is dict for r in rows),
         "native readback must contain four ordered JSON responses")
    need(type(rows[0].get("bodies")) is list and bool(rows[0]["bodies"]),
         "native readback first response must be a nonempty scene inventory")
    for row, name in zip(rows[1:], ("OPUS Master", "Opus V", "Opus V - finite-light compatibility"),
                         strict=True):
        need(row.get("name") == name and type(row.get("setup")) is dict,
             "native readback settings are missing, malformed, or reordered")
    return rows


def pin(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)


def scene_index(inventory):
    out = {}
    for ordinal, row in enumerate(inventory["bodies"]):
        need(type(row.get("ordinal")) is int and row["ordinal"] == ordinal,
             "missing or reordered capture ordinal")
        target = row.get("stable_target")
        need(isinstance(target, dict) and bool(target), "missing stable target")
        key = pin(target)
        need(key not in out, "duplicate stable target")
        need(type(row.get("triangles")) is int and row["triangles"] > 0, "invalid triangle count")
        out[key] = {k: v for k, v in row.items() if k != "ordinal"}
    return out


def bindings(setup, role, index):
    out = {}
    for b in setup.get(role, []):
        key = pin(b["target"])
        need(key in index and key not in out, f"{role}: unknown or duplicate target")
        out[key] = b
    return out


def signature(index, setup, maps):
    need(setup["job"]["method"] == "gpu_path", "not a saved GPU path job")
    options = setup["job"]["options"]
    lighting = options["lighting"]
    punctual = lighting["punctual_lights"]
    area = lighting["area_lights"]
    optics = [b["optics"] for b in maps["optics"].values()]
    return {
        "body_count": len(index),
        "triangles": sum(b["triangles"] for b in index.values()),
        "texture_assignments": len(maps["surfaces"]),
        "clearcoats": len(maps["coats"]),
        "optical_bodies": len(optics),
        "transparent_shadow_requests": sum(p.get("shadow_transmission") is True for p in optics),
        "area_lights": len(area),
        "point_lights": sum(p.get("cone") is None for p in punctual),
        "spot_lights": sum(p.get("cone") is not None for p in punctual),
        "aging_layers": sum(o.get("enabled", True) is True for o in options["aging"]),
    }


def configured(index, setup):
    return {role: bindings(setup, role, index) for role in ("surfaces", "coats", "optics")}


def compare(base_inventory, base_response, trial_inventory, trial_response, kind):
    """Compare native render.scene + render.settings.get captures, without rendering."""
    old, new = scene_index(base_inventory), scene_index(trial_inventory)
    source, trial = base_response["setup"], trial_response["setup"]
    a, b = configured(old, source), configured(new, trial)
    counts = signature(old, source, a)
    need(counts == BASE, "source is not the complete authored Opus IV contract")
    need(all(x["optics"]["boundary"] == "closed_mesh" for x in a["optics"].values()),
         "source optics differ from authored closed meshes")
    opt = source["job"]["options"]
    output = {"width": source["width"], "height": source["height"], "samples": opt["samples"],
              "depth": opt["max_depth"], "tone_map": opt["tone_map"]}
    need(output == OUTPUT, "source output recipe differs from authored Opus IV")
    need(all(key in new and pin(row) == pin(new[key]) for key, row in old.items()),
         "original occurrence missing or changed")
    if kind == "iv":
        need(len(old) == len(new) and pin(source) == pin(trial), "not the untouched Opus IV setup")
    else:
        need(kind == "v", "unknown archive variant")
        need(len(new) > len(old), "Opus V adds no occurrences")
        for role in a:
            need(all(k in b[role] and pin(row) == pin(b[role][k]) for k, row in a[role].items()),
                 f"original {role} binding changed")
            need(not (set(b[role]) - set(a[role])) & set(old), f"new {role} overrides original body")
        for k in ("lighting", "aging"):
            need(pin(opt[k]) == pin(trial["job"]["options"][k]), f"original {k} intent changed")
    return {"scope": "native_inventory_and_saved_intent_only", "archive": kind,
            "original_occurrences_preserved": len(old), "total_occurrences": len(new),
            "candidate_signature": signature(new, trial, b), "render_qualified": False}


def evidence(directory):
    """Run against the existing public sanitized receipts, never private CAD."""
    original = read(directory / "opus-full-original-audit.json")
    refused = read(directory / "opus-saved-current-native-preflight.json")
    perimeter = read(directory / "opus-v-perimeter-circuit.json")
    need(all(original.get(k) == v for k, v in BASE.items()) and original.get("saved_output") == OUTPUT,
         "published Opus IV contract changed")
    need(refused.get("whole_original_rendered") is False and refused.get("design_unchanged") is True,
         "refresh the Opus IV status; the archived refusal receipt changed")
    need(set(refused["backends"]) == {"radeon", "software"}, "missing Opus IV backend receipts")
    source_gate = {}
    for backend, report in refused["backends"].items():
        gate = report["Master"]["tiled_after_profile_fix"]
        need(gate["admitted"] is False and gate["render_launched"] is False and
             gate["untouched_input"] is True and gate["authored_scene_bodies"] == BASE["body_count"]
             and gate["authored_scene_triangles"] == BASE["triangles"], "invalid archived preflight evidence")
        source_gate[backend] = gate["actual_first_refusal"]
    c, h, v = (perimeter[k] for k in ("composition", "ground_perimeter_hd", "validation"))
    need(c["base_bodies"] == BASE["body_count"] and c["base_triangles"] == BASE["triangles"]
         and c["original_unchanged"] is True and c["original_saved_setup_unchanged"] is True,
         "perimeter receipt does not preserve the original")
    need(set(c["groups"]) == GROUPS and c["added_bodies"] > 0 and
         h["body_count"] == c["base_bodies"] + c["added_bodies"], "incomplete Opus V composition")
    need(h["authored_lights"] == 11 and h["dimensions"] == [1280,720] and h["samples"] == 16
         and all(h[k] is True for k in ("completed", "decoded_png", "finite_linear_exr"))
         and v["private_compatibility_only"] is True, "not the archived HD compatibility receipt")
    return {"original": {"inventory_checked": BASE["body_count"], "render_qualified": False,
                         "archived_first_refusals": source_gate},
            "derivative": {"compatibility_bodies": h["body_count"], "compatibility_dimensions": h["dimensions"],
                           "compatibility_samples": h["samples"], "render_qualified": False}}


def vehicle(directory):
    """Regenerate the public route twice and check it against the published receipt."""
    report = read(directory / "opus-v-perimeter-circuit.json")
    cfg = report["telemetry"]
    road = report["composition"]["road_clearance"]
    a = opus_v_vehicle.build(layout="perimeter")
    b = opus_v_vehicle.build(layout="perimeter")
    opus_v_vehicle.verify(a)
    need(pin(a) == pin(b), "nondeterministic perimeter telemetry")
    need(a["layout"] == road["layout"] == "perimeter" and a["schema"] == cfg["schema"],
         "wrong route/layout version")
    need(a["closed"] is True and len(a["frames"]) == cfg["frames"] and
         len(a["track"]) == cfg["points"], "stale route capture")
    need(road["car_intervals"] == cfg["frames"] and road["source_bodies"] == BASE["body_count"],
         "archived scene bounds and route capture disagree")
    for x, y in zip(a["optic_clearance"], cfg["optic_clearance"], strict=True):
        need(x["kind"] == y["kind"] and all(
            math.isfinite(x[k]) and x[k] > 0 and math.isclose(x[k], y[k], abs_tol=1e-8, rel_tol=0)
            for k in ("car_mm", "road_mm")), "optical clearance regression")
    return {"layout": a["layout"], "track_points": len(a["track"]), "frames": len(a["frames"]),
            "airborne_frames": sum(not f["contact"] for f in a["frames"]),
            "duration_s": a["duration_s"], "route_sha256": hashlib.sha256(pin(a).encode()).hexdigest(),
            "scope": "generator_and_archived_clearance_only", "render_qualified": False}


def _source_pins(evidence, authority_pin):
    if authority_pin is None:
        need(evidence.resolve() == DEFAULT_EVIDENCE, "custom source authority requires a trusted pin")
        authority_pin = SOURCE_AUTHORITY_PIN
    original = read(evidence / SOURCE_AUTHORITY_NAME, authority_pin, limit=AUTHORITY_LIMIT)
    pins = [original[k] for k in ("inventory_sha256", "setup_sha256")]
    need(all(type(p) is str and SHA256.fullmatch(p) for p in pins), "invalid source pin")
    return pins


def read_original_inventory(path, evidence=DEFAULT_EVIDENCE, authority_pin=None):
    """Read an Opus IV inventory using the approved authority and one snapshot."""
    return read(path, _source_pins(evidence, authority_pin)[0])


def compare_captures(source_inventory, source_setup, trial_inventory, trial_setup, kind,
                     evidence=DEFAULT_EVIDENCE, authority_pin=None,
                     trial_inventory_pin=None, trial_setup_pin=None):
    """Authorize source pins independently of a caller-selected evidence directory."""
    source_pins = _source_pins(evidence, authority_pin)
    need((trial_inventory_pin is None) == (trial_setup_pin is None), "candidate pins must be paired")
    result = compare(read(source_inventory, source_pins[0]), read(source_setup, source_pins[1]),
                     read(trial_inventory, trial_inventory_pin), read(trial_setup, trial_setup_pin), kind)
    return result | {"source_capture_pins_verified": True,
                     "candidate_capture_pins_verified": trial_inventory_pin is not None}



def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="op", required=True)
    public = modes.add_parser("public")
    public.add_argument("--evidence", type=Path, default=Path(__file__).with_name("evidence"))
    private = modes.add_parser("compare")
    private.add_argument("kind", choices=("iv","v"))
    for name in ("source_inventory", "source_setup", "trial_inventory", "trial_setup"):
        private.add_argument(name, type=Path)
    private.add_argument("--evidence", type=Path, default=DEFAULT_EVIDENCE,
                         help="directory with the public digest pins for both source captures")
    private.add_argument("--authority-pin", help="trusted SHA-256 required for a custom evidence directory")
    private.add_argument("--trial-inventory-pin", help="optional trusted candidate inventory SHA-256")
    private.add_argument("--trial-setup-pin", help="optional trusted candidate setup SHA-256")
    p = parser.parse_args(argv)
    try:
        if p.op == "public":
            result = evidence(p.evidence) | {"perimeter": vehicle(p.evidence)}
        else:
            result = compare_captures(p.source_inventory, p.source_setup, p.trial_inventory,
                                      p.trial_setup, p.kind, p.evidence, p.authority_pin,
                                      p.trial_inventory_pin, p.trial_setup_pin)
    except (Refused, KeyError, TypeError, ValueError, AssertionError, OSError, RecursionError):
        # Private paths, raw identities, IDs and coordinates are not a summary.
        parser.exit(2, "Opus evidence refused; check the input contract and capture provenance.\n")
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
