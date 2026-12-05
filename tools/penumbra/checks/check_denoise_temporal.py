#!/usr/bin/env python3
"""Read-only stability gate for short raw/denoised/reference linear EXR sequences.

This complements, never substitutes for, the per-frame denoise gate. It checks
screen-space changes against the reference, so real light/object/camera motion
is not itself counted as flicker. It does not measure optical-flow accuracy.
"""
import argparse
import hashlib
import json
import os
import re
import stat
from pathlib import Path

import numpy as np

from check_denoise_quality import compare_metadata, digest, read

ROLES = ("raw", "derivative", "reference")
MAX_FRAMES = 240
MAX_MANIFEST_BYTES = 1 << 20
MAX_FRAME_BYTES = 512 << 20
SHA256 = re.compile(r"[0-9a-f]{64}\Z")


def unique_fields(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate manifest field")
        result[key] = value
    return result


def read_manifest(path, expected_sha256=None):
    if not path.is_file():
        raise ValueError("expected a regular sequence manifest")
    with path.open("rb") as f:
        data = f.read(MAX_MANIFEST_BYTES + 1)
    if len(data) > MAX_MANIFEST_BYTES:
        raise ValueError("sequence manifest exceeds metadata bound")
    if expected_sha256 is not None and (
        not isinstance(expected_sha256, str) or not SHA256.fullmatch(expected_sha256) or
        hashlib.sha256(data).hexdigest() != expected_sha256
    ):
        raise ValueError("manifest does not match trusted provenance SHA-256")
    value = json.loads(data, object_pairs_hook=unique_fields)
    if type(value) is not dict:
        raise ValueError("sequence manifest must be an object")
    return value


def frame_source(base, value):
    if (type(value) is not dict or set(value) != {"path", "sha256"} or
            type(value["path"]) is not str or not value["path"] or
            type(value["sha256"]) is not str or not SHA256.fullmatch(value["sha256"])):
        raise ValueError("malformed frame source")
    return (base / value["path"]).resolve(), value["sha256"]


def coverage_alignment(raw, reference):
    # Normalize by visible coverage, not canvas area. An aligned empty
    # background neither hides a missing object nor adds false disagreement.
    union = np.sum(np.maximum(raw, reference), dtype=np.float64)
    if union == 0:
        return None
    mismatch = np.sum(np.abs(raw - reference), dtype=np.float64)
    return float(mismatch / union)


def transition(previous, current, static_floor, motion_floor, skip=128):
    # For motion use the RGB projection along the reference change; a frozen
    # or lagged output cannot get a good score merely for being temporally flat.
    # Restrict to full coverage in both reference/raw frames; report this
    # explicitly rather than treating silhouettes as tested.
    sums = [0.0, 0.0]
    static_n = subtle_n = edge_n = reference_edge_n = color_outlier_n = 0
    edge_sums = [0.0, 0.0]
    faint_edge_n = reference_faint_edge_n = 0
    faint_edge_sums = [0.0, 0.0]
    fractional_motion_n = reference_fractional_motion_n = 0
    fractional_motion_sums = [0.0, 0.0]
    motion_sums = [0.0, 0.0]
    subtle_sums = [0.0, 0.0]
    motion = []
    for y in range(0, len(current[0][0]), skip):
        sl = slice(y, y + skip)
        delta = [c[0][sl].astype(np.float64) - p[0][sl]
                 for p, c in zip(previous, current)]
        dr = delta[2]
        norm2 = np.einsum("...i,...i->...", dr, dr)
        covered = np.logical_and.reduce([f[j][1][sl] == 1 for f in (previous, current)
                                         for j in (0, 2)])
        still = covered & (norm2 <= static_floor**2)
        active = covered & (norm2 >= motion_floor**2)
        # A soft reflection or dark texture can move without reaching the
        # contrast needed for reliable signed-projection percentiles.
        subtle = covered & ~(still | active)
        subtle_n += int(subtle.sum())
        # Score exposure/disocclusion at coverage-changing silhouettes.
        # A reference whose coverage is incompatible with the raw capture
        # cannot certify the derivative at that pixel.
        a, b = previous[2][1][sl], current[2][1][sl]
        alpha_step = np.abs(a - b)
        reference_edge = alpha_step >= .25
        reference_faint_edge = (alpha_step >= .05) & ~reference_edge
        reference_edge_n += int(reference_edge.sum())
        reference_faint_edge_n += int(reference_faint_edge.sum())
        previous_alpha_error = np.abs(previous[0][1][sl] - a)
        current_alpha_error = np.abs(current[0][1][sl] - b)
        changing_edge = reference_edge & (
            previous_alpha_error <= .125
        ) & (current_alpha_error <= .125)
        # Fractional disocclusion has no fully opaque pair and may never
        # enter the strong-edge band. Match each endpoint to within half
        # its local reference step to avoid scoring unrelated pixels.
        changing_faint_edge = reference_faint_edge & (
            previous_alpha_error + current_alpha_error <= alpha_step * .5
        )
        faint_edge_n += int(changing_faint_edge.sum())
        # Specular highlights can move along a subpixel surface without
        # changing its alpha. Test premultiplied RGB deltas on that surface.
        reference_fractional_motion = (
            (a > 0) & (b > 0) & ((a < 1) | (b < 1)) &
            (alpha_step < .05) & (norm2 >= motion_floor**2)
        )
        fractional_motion = reference_fractional_motion & (
            previous_alpha_error + current_alpha_error <= .025
        )
        reference_fractional_motion_n += int(reference_fractional_motion.sum())
        fractional_motion_n += int(fractional_motion.sum())
        static_n += int(still.sum())
        edge_n += int(changing_edge.sum())
        for i in range(2):
            diff = delta[i] - dr
            static_error, edge_error = diff[still], diff[changing_edge]
            motion_error, subtle_error = diff[active], diff[subtle]
            faint_error, fractional_error = diff[changing_faint_edge], diff[fractional_motion]
            sums[i] += float(np.sum(static_error * static_error))
            edge_sums[i] += float(np.sum(edge_error * edge_error))
            motion_sums[i] += float(np.sum(motion_error * motion_error))
            subtle_sums[i] += float(np.sum(subtle_error * subtle_error))
            faint_edge_sums[i] += float(np.sum(faint_error * faint_error))
            fractional_motion_sums[i] += float(np.sum(fractional_error * fractional_error))
        d = delta[1][active]
        ref_change, strength2 = dr[active], norm2[active]
        projection = np.einsum("...i,...i->...", d, ref_change) / strength2
        motion.append(projection)
        # A perpendicular RGB flash can preserve signed motion perfectly.
        residual = d - projection[:, None] * ref_change
        color_outlier_n += int(np.count_nonzero(
            np.einsum("...i,...i->...", residual, residual) > .35**2 * strength2
        ))
    values = np.concatenate(motion)
    return {
        "static_pixels": static_n,
        "moving_pixels": len(values),
        "subtle_motion_pixels": subtle_n,
        "raw_subtle_motion_rmse": (subtle_sums[0] / (3 * subtle_n))**.5 if subtle_n else None,
        "candidate_subtle_motion_rmse": (subtle_sums[1] / (3 * subtle_n))**.5 if subtle_n else None,
        "raw_motion_rmse": (motion_sums[0] / (3 * len(values)))**.5 if len(values) else None,
        "candidate_motion_rmse": (motion_sums[1] / (3 * len(values)))**.5 if len(values) else None,
        "coverage_edge_pixels": edge_n,
        "fractional_motion_pixels": fractional_motion_n,
        "reference_fractional_motion_pixels": reference_fractional_motion_n,
        "raw_fractional_motion_rmse": (fractional_motion_sums[0] / (3 * fractional_motion_n))**.5
        if fractional_motion_n else None,
        "candidate_fractional_motion_rmse": (fractional_motion_sums[1] / (3 * fractional_motion_n))**.5
        if fractional_motion_n else None,
        "faint_coverage_edge_pixels": faint_edge_n,
        "reference_faint_coverage_edge_pixels": reference_faint_edge_n,
        "raw_faint_coverage_edge_rmse": (faint_edge_sums[0] / (3 * faint_edge_n))**.5 if faint_edge_n else None,
        "candidate_faint_coverage_edge_rmse": (faint_edge_sums[1] / (3 * faint_edge_n))**.5 if faint_edge_n else None,
        "reference_coverage_edge_pixels": reference_edge_n,
        "orthogonal_motion_outlier_pixels": color_outlier_n,
        "raw_coverage_edge_rmse": (edge_sums[0] / (3 * edge_n))**.5 if edge_n else None,
        "candidate_coverage_edge_rmse": (edge_sums[1] / (3 * edge_n))**.5 if edge_n else None,
        "raw_flicker_rmse": (sums[0] / (3 * static_n))**.5 if static_n else None,
        "candidate_flicker_rmse": (sums[1] / (3 * static_n))**.5 if static_n else None,
        "motion_retention_p05": float(np.percentile(values, 5)) if len(values) else None,
        "motion_retention_p95": float(np.percentile(values, 95)) if len(values) else None,
    }


def camera_cuts(value, frame_count):
    # A true shot boundary is not a continuous-motion sample. Requiring at
    # least two transitions per shot prevents exempting all difficult pairs.
    if type(value) is not list or any(type(i) is not int for i in value):
        raise ValueError("camera cuts must be an ordered list of frame indices")
    boundaries = [0, *value, frame_count]
    if any(b - a < 3 for a, b in zip(boundaries, boundaries[1:])):
        raise ValueError("camera cuts must leave at least three frames in each shot")
    return set(value)


def clip_sources(base, frames):
    # Check every receipt before decoding any EXR. In particular a candidate
    # or raw from another frame is not an independent reference, even if it is
    # copied under another path. Repeated static content within a role is OK.
    path_roles, hash_roles = {}, {}
    sources = []
    for i, frame in enumerate(frames):
        if type(frame) is not dict or type(frame.get("index")) is not int or frame["index"] != i:
            raise ValueError("frame indices must be consecutive from zero")
        paths, hashes = zip(*(frame_source(base, frame.get(k)) for k in ROLES))
        for role, path, sha256 in zip(ROLES, paths, hashes):
            if (path_roles.setdefault(path, role) != role or
                    hash_roles.setdefault(sha256, role) != role):
                raise ValueError("capture reused across clip roles; expected independent reference")
        sources.append((paths, hashes))
    return sources


def capture_provenance(frames, sources, required):
    # A trusted producer must hash the evaluated frame state and settings
    # (excluding seed and SPP), and record the actual effective RNG seed.
    # This gate cross-checks those declarations; EXR pixels do not prove them.
    if not any("capture" in f for f in frames):
        if required:
            raise ValueError("capture provenance required for every frame")
        return False

    seeds = {"raw": set(), "reference": set()}
    claims_by_sha256 = {}
    for frame, (_, hashes) in zip(frames, sources):
        capture = frame.get("capture")
        if type(capture) is not dict or set(capture) != {"raw", "reference", "derivative_raw_sha256"}:
            raise ValueError("capture provenance required for every frame")
        if capture["derivative_raw_sha256"] != hashes[0]:
            raise ValueError("derivative source does not match its frame raw SHA-256")
        states = []
        for role, sha256 in (("raw", hashes[0]), ("reference", hashes[2])):
            claim = capture[role]
            if type(claim) is not dict or set(claim) != {"state_sha256", "rng_seed", "spp"}:
                raise ValueError(f"malformed {role} capture provenance")
            state, seed, spp = claim["state_sha256"], claim["rng_seed"], claim["spp"]
            if (not isinstance(state, str) or not SHA256.fullmatch(state) or
                    type(seed) is not int or not 0 <= seed < 2**64 or
                    type(spp) is not int or not 1 <= spp < 2**32):
                raise ValueError(f"malformed {role} capture provenance")
            if claims_by_sha256.setdefault(sha256, claim) != claim:
                raise ValueError("same capture SHA-256 has conflicting provenance")
            states.append(state)
            seeds[role].add(seed)
        if states[0] != states[1]:
            raise ValueError("raw/reference evaluated frame state does not match")
        if capture["reference"]["spp"] <= capture["raw"]["spp"]:
            raise ValueError("reference must declare more samples than raw")
    if seeds["raw"] & seeds["reference"]:
        raise ValueError("raw and reference RNG seeds overlap across the clip")
    return True


def read_pinned_frame(path, sha256):
    # Verify exactly the immutable snapshot that both EXR decoders see.
    # Limit compressed input separately from the decoded pixel bound.
    if not path.is_file():
        raise ValueError(f"{path.name}: expected a regular frame file")
    with path.open("rb") as file:
        info = os.fstat(file.fileno())
        if not stat.S_ISREG(info.st_mode):
            raise ValueError(f"{path.name}: expected a regular frame file")
        if info.st_size > MAX_FRAME_BYTES:
            raise ValueError(f"{path.name}: compressed frame exceeds byte bound")
        data = file.read(info.st_size + 1)
    if len(data) != info.st_size:
        raise ValueError(f"{path.name}: frame size changed during capture")
    if hashlib.sha256(data).hexdigest() != sha256:
        raise ValueError(f"{path.name}: frame does not match trusted capture")
    return read(path, verified_exr=data)


def gate(manifest, static_floor=.005, motion_floor=.06, minimum=16, *, provenance_sha256=None):
    if not (0 <= static_floor < motion_floor < 1 and type(minimum) is int and minimum > 0):
        raise ValueError("invalid temporal thresholds")
    base = manifest.parent
    manifest_data = read_manifest(manifest, provenance_sha256)
    frames = manifest_data.get("frames")
    if not (isinstance(frames, list) and 3 <= len(frames) <= MAX_FRAMES):
        raise ValueError("expected 3 to 240 ordered frames")
    cuts = camera_cuts(manifest_data.get("camera_cuts", []), len(frames))
    sources = clip_sources(base, frames)
    provenance = capture_provenance(frames, sources, required=provenance_sha256 is not None)
    history = []
    coverage_history = []
    previous = None
    witnessed_motion = False
    for i, (paths, hashes) in enumerate(sources):
        current = [read_pinned_frame(p, h) for p, h in zip(paths, hashes)]
        if any(digest(p) != h for p, h in zip(paths, hashes)):
            raise ValueError("frame changed during inspection")
        for f in current + (previous or []):
            if f[2:4] != current[0][2:4]:
                raise ValueError("frame windows differ")
            compare_metadata(current[0][4], f[4])
            if np.any((f[1] == 0) & np.any(f[0] != 0, axis=-1)):
                raise ValueError("RGB leaks into zero coverage")
        if not np.array_equal(current[0][1], current[1][1]):
            raise ValueError("candidate altered alpha")
        coverage_error = coverage_alignment(current[0][1], current[2][1])
        coverage_history.append({
            "frame": i,
            "visible_coverage_disagreement": coverage_error,
            "coverage_pass": coverage_error is not None and coverage_error <= .02,
        })
        if previous is not None and i not in cuts:
            m = transition(previous, current, static_floor, motion_floor)
            m["frame"] = i
            m["static_pass"] = m["static_pixels"] >= minimum and (
                m["candidate_flicker_rmse"] <= .001 + .8 * m["raw_flicker_rmse"]
            )
            p05, p95 = m["motion_retention_p05"], m["motion_retention_p95"]
            # Signed and orthogonal shape gates alone let a derivative
            # degrade an already precise raw motion signal. Compare both
            # transitions to the same reference on the same active pixels.
            m["motion_no_regression"] = (
                m["candidate_motion_rmse"] <= .002 + m["raw_motion_rmse"]
                if m["moving_pixels"] else None
            )
            m["motion_pass"] = (m["moving_pixels"] >= minimum and p05 >= .80 and p95 <= 1.20
                                and m["motion_no_regression"]
                                and m["orthogonal_motion_outlier_pixels"] * 20 <= m["moving_pixels"]
                                if m["moving_pixels"] else None)
            m["subtle_motion_pass"] = (
                m["candidate_subtle_motion_rmse"] <= .002 + m["raw_subtle_motion_rmse"]
                if m["subtle_motion_pixels"] >= minimum else None
            )
            m["coverage_edge_pass"] = (
                m["coverage_edge_pixels"] >= minimum and
                m["coverage_edge_pixels"] * 20 >= 19 * m["reference_coverage_edge_pixels"] and
                m["candidate_coverage_edge_rmse"] <= .002 + m["raw_coverage_edge_rmse"]
                if m["reference_coverage_edge_pixels"] else None
            )
            m["faint_coverage_edge_pass"] = (
                m["faint_coverage_edge_pixels"] >= minimum and
                m["faint_coverage_edge_pixels"] * 20 >= 19 * m["reference_faint_coverage_edge_pixels"] and
                m["candidate_faint_coverage_edge_rmse"] <= .002 + m["raw_faint_coverage_edge_rmse"]
                if m["reference_faint_coverage_edge_pixels"] >= minimum else None
            )
            m["fractional_motion_pass"] = (
                m["fractional_motion_pixels"] >= minimum and
                m["fractional_motion_pixels"] * 20 >= 19 * m["reference_fractional_motion_pixels"] and
                m["candidate_fractional_motion_rmse"] <= .002 + m["raw_fractional_motion_rmse"]
                if m["reference_fractional_motion_pixels"] >= minimum else None
            )
            witnessed_motion |= m["motion_pass"] is True
            history.append(m)
        previous = current
    return {"accepted": witnessed_motion and all(f["coverage_pass"] for f in coverage_history)
            and all(m["static_pass"] and
                m["motion_pass"] is not False and m["subtle_motion_pass"] is not False and
                m["coverage_edge_pass"] is not False and m["faint_coverage_edge_pass"] is not False
                and m["fractional_motion_pass"] is not False for m in history),
            "motion_observed": witnessed_motion, "declared_camera_cuts": sorted(cuts),
            "capture_provenance": (
                "pinned_producer_declarations" if provenance_sha256 is not None else
                "unpinned_producer_declarations" if provenance else "absent"
            ),
            "per_frame_coverage": coverage_history,
            "max_visible_coverage_disagreement": .02,
            "transitions": history}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("manifest", type=Path)
    p.add_argument("--provenance-sha256",
                   help="SHA-256 of trusted producer manifest; requires capture declarations")
    args = p.parse_args()
    try:
        result = gate(args.manifest, provenance_sha256=args.provenance_sha256)
    except (ValueError, KeyError, TypeError, OSError, RuntimeError, RecursionError) as e:
        print(json.dumps({"input_error": str(e), "accepted": False}))
        return 2
    print(json.dumps(result, indent=2, allow_nan=False))
    return 0 if result["accepted"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
