"""Prepare hash-pinned side-grain and end-grain maps for a SolidCraft wood study."""
from __future__ import annotations

import argparse
import errno
import hashlib
import io
import json
import math
import os
from pathlib import Path
import re
import shutil
import stat
from urllib.parse import urlsplit

from PIL import Image, ImageStat

ROLES = ("base_color_srgb", "normal_opengl", "roughness_linear")
CUTS = ("side", "end")
CC0 = "CC0-1.0"
MAX_MAP_BYTES = 16 * 1024 * 1024
MAX_MANIFEST_BYTES = 64 * 1024
TANGENT_LIMIT = 1e-5


def fields(obj, required, optional=()):
    if not isinstance(obj, dict) or set(required) - obj.keys() or obj.keys() - set(required) - set(optional):
        raise ValueError(f"expected {', '.join(required)} (optional: {', '.join(optional)})")
    return obj


def number(value, lower, upper):
    if type(value) not in (int, float) or not math.isfinite(value) or not lower <= value <= upper:
        raise ValueError(f"expected finite number in {lower}..{upper}")
    return float(value)


def text(value, limit=200):
    if not isinstance(value, str) or not value.strip() or len(value) > limit or any(ord(c) < 32 or ord(c) == 127 for c in value):
        raise ValueError("invalid bounded label")
    return value


def vector(value, bound=1e8):
    if not isinstance(value, list) or len(value) != 3:
        raise ValueError("expected three-vector")
    return tuple(number(x, -bound, bound) for x in value)


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def mul(a, b):
    return tuple(a * x for x in b)


def unit(x):
    length = math.hypot(*x)
    if length <= 1e-10:
        raise ValueError("degenerate frame axis")
    return mul(1 / length, x)


def frame(cut, repeat, grain, origin, normal, axis, map_grain):
    g = unit(vector(grain))
    n = unit(vector(normal))
    o = vector(origin)
    if cut == "side":
        if map_grain not in ("u", "v") or abs(dot(n, g)) > TANGENT_LIMIT or axis is not None:
            raise ValueError("side grain must lie in the board plane and specify source U or V")
        u = unit(tuple(a - dot(g, n) * b for a, b in zip(g, n))) if map_grain == "u" else unit(cross(g, n))
    elif cut == "end":
        if map_grain is not None or abs(dot(n, g)) < 1 - TANGENT_LIMIT:
            raise ValueError("end grain needs its own scan and a normal parallel to the fibers")
        u = unit(vector(axis))
        if abs(dot(u, n)) > TANGENT_LIMIT:
            raise ValueError("end-grain U reference must lie in its face")
        u = unit(tuple(a - dot(u, n) * b for a, b in zip(u, n)))
    else:
        raise ValueError("unknown wood cut")
    return dict(origin=list(o), u=list(mul(repeat[0], u)), v=list(mul(repeat[1], cross(n, u))))


def digest(data):
    return hashlib.sha256(data).hexdigest()


def read_bounded(p, limit):
    # Open a basename once and validate the opened descriptor. An earlier
    # pathname stat cannot protect a later open from replacement or a FIFO.
    try:
        fd = os.open(p, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    except OSError as exc:
        if exc.errno == errno.ELOOP:
            raise ValueError(f"{p.name}: expected a bounded regular file") from exc
        raise
    with os.fdopen(fd, "rb") as stream:
        before = os.fstat(stream.fileno())
        if not stat.S_ISREG(before.st_mode) or before.st_size > limit:
            raise ValueError(f"{p.name}: expected a bounded regular file")
        data = stream.read(before.st_size + 1)
        after = os.fstat(stream.fileno())
        if (len(data), after.st_size, after.st_mtime_ns, after.st_ctime_ns) != (
                before.st_size, before.st_size, before.st_mtime_ns, before.st_ctime_ns):
            raise ValueError(f"{p.name}: file changed while preparing")
    return data


def local_file(root, value):
    name = text(value, 120)
    if Path(name).name != name or "\\" in name or name in (".", ".."):
        raise ValueError("map path must be a basename in the source directory")
    return root / name


def project_map(raw, role, crop=None, strip_srgb_tag=False):
    with Image.open(io.BytesIO(raw)) as im:
        if im.format not in ("JPEG", "PNG") or getattr(im, "n_frames", 1) != 1:
            raise ValueError(f"{role}: expected a single JPEG or PNG")
        w, h = im.size
        if not (16 <= w <= 1024 and 16 <= h <= 1024):
            raise ValueError(f"{role}: select matching 16..1024 pixel maps; no implicit resizing")
        profile = im.info.get("icc_profile")
        if im.getexif().get(274, 1) != 1:
            raise ValueError(f"{role}: normalize the source orientation explicitly")
        if profile:
            from PIL import ImageCms
            label = ImageCms.getProfileDescription(ImageCms.ImageCmsProfile(io.BytesIO(profile))).strip()
            if "srgb" not in label.lower() or (role != "base_color_srgb" and not strip_srgb_tag):
                raise ValueError(f"{role}: normalize the source color profile explicitly")
        if role != "base_color_srgb":
            gamma = im.info.get("gamma")
            if not strip_srgb_tag and ("srgb" in im.info or (gamma is not None and abs(gamma - 1) > 0.001)):
                raise ValueError(f"{role}: data maps must not declare nonlinear color transfer")
        elif im.info.get("gamma") is not None and abs(im.info["gamma"] - 0.45455) > 0.001 and "srgb" not in im.info:
            raise ValueError("base color must use sRGB transfer")
        if role == "roughness_linear":
            if im.mode not in ("L", "RGB"):
                raise ValueError("roughness must be 8-bit grayscale; export a normalized scalar map")
            if im.mode == "RGB":
                from PIL import ImageChops
                r, g, b = im.split()
                if ImageChops.difference(r, g).getbbox() or ImageChops.difference(r, b).getbbox():
                    raise ValueError("roughness contains colored channels; unpack only the roughness channel")
            clean = im.convert("L")
        else:
            if im.mode != "RGB":
                raise ValueError(f"{role}: expected an 8-bit RGB image")
            clean = im.copy()
        if crop is not None:
            if crop[2] > w or crop[3] > h:
                raise ValueError(f"{role}: opaque crop outside source extent")
            clean = clean.crop(crop)
        # Sanity-check the texels actually exported. A large unused border
        # can otherwise hide invalid orientations in the opacity-proven crop.
        # The statistic cannot infer the OpenGL/DirectX Y convention.
        if role == "normal_opengl" and ImageStat.Stat(clean).median[2] < 128:
            raise ValueError("prepared normal map has no predominantly positive tangent-space Z")
        clean.info.clear()
        out = io.BytesIO()
        clean.save(out, format="PNG", optimize=False)
        return (w, h), clean.size, out.getvalue()


def crop_boundary(root, value):
    if value is None:
        return None, None
    d = fields(value, ("box_px", "opacity_file", "opacity_sha256"))
    rect = d["box_px"]
    if not isinstance(rect, list) or len(rect) != 4 or any(type(x) is not int or x < 0 or x > 1024 for x in rect):
        raise ValueError("invalid bounded opaque crop")
    if min(rect[2] - rect[0], rect[3] - rect[1]) < 16:
        raise ValueError("crop cannot produce less than 16 pixels per axis")
    raw = read_bounded(local_file(root, d["opacity_file"]), MAX_MAP_BYTES)
    if digest(raw) != d["opacity_sha256"]:
        raise ValueError("opacity SHA-256 mismatch")
    with Image.open(io.BytesIO(raw)) as im:
        if im.mode != "L" or im.format not in ("PNG", "JPEG") or getattr(im, "n_frames", 1) != 1:
            raise ValueError("crop opacity proof must be a static 8-bit grayscale image")
        if rect[2] > im.width or rect[3] > im.height or im.crop(rect).getextrema()[0] != 255:
            raise ValueError("crop contains partly transparent pixels or lies outside the opacity proof")
        return tuple(rect), im.size


def provenance(value):
    src = fields(value, ("author", "source", "license"))
    url = urlsplit(text(src["source"], 300))
    if url.scheme != "https" or not url.hostname or url.username or url.password or url.fragment:
        raise ValueError("provenance requires an HTTPS source page")
    if src["license"] != CC0:
        raise ValueError("currently this redistribution-safe fixture accepts only expressly declared CC0-1.0")
    return {"author": text(src["author"]), "source": src["source"], "license": CC0}


def index_target(body_index, body_name, expected_target, inventory):
    if type(body_index) is not int or not 0 <= body_index < 4096:
        raise ValueError("invalid body ordinal")
    name = text(body_name, 256)
    if not isinstance(expected_target, dict) or not expected_target:
        raise ValueError("a non-empty stable_target is required")
    rows = [r for r in inventory if r.get("name") == name]
    if len(rows) != 1 or rows[0].get("ordinal") != body_index or rows[0].get("stable_target") != expected_target:
        raise ValueError("stale or ambiguous CAD body target")
    if rows[0].get("opacity") != 1 or rows[0].get("face_appearances") != 0:
        raise ValueError("requires an opaque body without per-face overrides")


def prepare(src_root, manifest_path, inventory_path, out):
    src_root = src_root.resolve(strict=True)
    spec = fields(json.loads(read_bounded(manifest_path, MAX_MANIFEST_BYTES)), ("version", "setup", "fiber_axis", "cuts"))
    if type(spec["version"]) is not int or spec["version"] != 1:
        raise ValueError("unsupported manifest version")
    setup = text(spec["setup"], 128)
    cuts = fields(spec["cuts"], CUTS)
    inv = json.loads(read_bounded(inventory_path, MAX_MANIFEST_BYTES))
    inventory = inv.get("bodies") if isinstance(inv, dict) else None
    if not isinstance(inventory, list) or any(not isinstance(row, dict) for row in inventory):
        raise ValueError("expected render.scene inventory")
    prepared, receipts, ordinals = {}, {}, set()
    for cut in CUTS:
        item = fields(cuts[cut], ("repeat_mm", "map_grain", "world_origin", "world_normal", "world_u",
                                  "body_index", "body_name", "stable_target", "source", "maps", "normal_strength"), ("opaque_crop",))
        index_target(item["body_index"], item["body_name"], item["stable_target"], inventory)
        if item["body_index"] in ordinals:
            raise ValueError("side and end must be different CAD bodies in this planar prototype")
        ordinals.add(item["body_index"])
        repeat = item["repeat_mm"]
        if not isinstance(repeat, list) or len(repeat) != 2:
            raise ValueError("provide the known physical U and V repeat, not a guessed image size")
        repeat = tuple(number(x, 0.01, 100000) for x in repeat)
        mapping = frame(cut, repeat, spec["fiber_axis"], item["world_origin"], item["world_normal"],
                        item["world_u"], item["map_grain"])
        p = provenance(item["source"])
        maps = fields(item["maps"], ROLES)
        crop, opacity_extent = crop_boundary(src_root, item.get("opaque_crop"))
        payload, encoded, dimensions, original_extent = {}, {}, None, None
        for role in ROLES:
            meta = fields(maps[role], ("file", "sha256", "encoding"), ("strip_srgb_tag",))
            strip = meta.get("strip_srgb_tag", False)
            if type(strip) is not bool or (strip and role != "roughness_linear"):
                raise ValueError("explicit sRGB metadata stripping is allowed only on roughness")
            if meta["encoding"] != role:
                raise ValueError(f"{cut}/{role}: explicit encoding must match the renderer role")
            raw = read_bounded(local_file(src_root, meta["file"]), MAX_MAP_BYTES)
            if not isinstance(meta["sha256"], str) or not re.fullmatch(r"[a-f0-9]{64}", meta["sha256"]) or digest(raw) != meta["sha256"]:
                raise ValueError(f"{cut}/{role}: source SHA-256 mismatch")
            source_extent, extent, normalized = project_map(raw, role, crop, strip)
            if (original_extent is not None and original_extent != source_extent) or (opacity_extent is not None and opacity_extent != source_extent):
                raise ValueError(f"{cut}: maps must share dimensions")
            dimensions, original_extent = extent, source_extent
            name = f"{cut}-{role}.png"
            encoded[name] = normalized
            payload[role] = dict(path=str(out.resolve() / name), expected_sha256=digest(normalized))
        prepared[cut] = dict(name=setup, set=dict(width=512, height=512, job=dict(method="gpu_path", options={})),
                             body_index=item["body_index"], body_name=item["body_name"], frame=mapping,
                             maps=payload, provenance=p, normal_strength=number(item["normal_strength"], 0, 1))
        receipts[cut] = dict(target=item["stable_target"], repeat_mm=list(repeat), dimensions=list(dimensions),
                             source=p, original_dimensions=list(original_extent),
                             opaque_crop=dict(box_px=list(crop), opacity_sha256=item["opaque_crop"]["opacity_sha256"]) if crop else None,
                             explicitly_stripped_tags=[k for k in ROLES if maps[k].get("strip_srgb_tag", False)],
                             original_sha256={k: maps[k]["sha256"] for k in ROLES},
                             prepared_sha256={k: payload[k]["expected_sha256"] for k in ROLES})
        receipts[cut]["encoded"] = encoded

    for role in ROLES:
        if receipts["side"]["original_sha256"][role] == receipts["end"]["original_sha256"][role] or \
           receipts["side"]["prepared_sha256"][role] == receipts["end"]["prepared_sha256"][role]:
            raise ValueError(f"{role}: cannot pass the same map off as both cuts")
    # Build all bytes and validate before creating any output. Never overwrite.
    out.mkdir()
    try:
        for cut in CUTS:
            for name, data in receipts[cut].pop("encoded").items():
                (out / name).write_bytes(data)
            (out / f"{cut}-import.json").write_text(json.dumps(prepared[cut], indent=2) + "\n")
        receipt = dict(version=1, setup=setup, action="render.surface.import", cuts=receipts,
                       limitation="Distinct planar bodies only; no per-face material routing or displacement.")
        (out / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    except Exception:
        shutil.rmtree(out)
        raise
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source_directory", type=Path)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("render_scene_inventory", type=Path)
    parser.add_argument("new_output", type=Path)
    a = parser.parse_args()
    print(json.dumps(prepare(a.source_directory, a.manifest, a.render_scene_inventory, a.new_output), indent=2))


if __name__ == "__main__":
    main()
