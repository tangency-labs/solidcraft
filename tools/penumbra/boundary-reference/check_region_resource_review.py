"""Private capacity projection and region recheck, never render qualification.

Use `python check_region_resource_review.py REPO INVENTORY SHA256` for the
4K/8K ladder. SHA256 must be authorized independently of INVENTORY. JSON schema:
penumbra-capacity-inventory-v1; scope: synthetic, authored_opus, or authored_cad; SHA-256
build_sha256 and scene_sha256; integer bodies, triangles, vertices, faces,
binding_bytes (negotiated device minimum), preparation_extra_bytes (texture,
HDRI and other known charges); and boolean glass. Missing inputs are not
silently treated as zero. A fitting estimate alone grants no execution.
"""
from dataclasses import dataclass
import argparse
import json
from math import isqrt
import re
from pathlib import Path

import qualify_opus_regions as gate

MIB = 1 << 20
OUTPUT_SIDE_LIMIT = 8192
OUTPUT_PIXEL_LIMIT = 33_554_432
TILE_SIDE_LIMIT = 1024
TILE_PIXEL_LIMIT = 131_072
TRIANGLE_LIMIT = 1_250_000
TILED_HOST_LIMIT = 2048 * MIB
LADDER = ((3840, 2160, 1), (7680, 4320, 1), (7680, 4320, 2))


def pinned_json(path, trusted_pin, label):
    if type(trusted_pin) is not str or not re.fullmatch(r"[a-f0-9]{64}", trusted_pin):
        raise gate.Refused(f"no externally trusted {label} pin")
    if path.is_symlink() or not path.is_file():
        raise gate.Refused(f"{label} must be a regular file")
    data, pin = gate.read_json(path)  # reads at most 1 MiB plus one byte
    if pin != trusted_pin:
        raise gate.Refused(f"{label} manifest disagrees with trusted pin")
    return data


def qualified_preflight(manifest, regions, trusted_manifest_sha256, master=None):
    """The trusted pin must come from the operator, outside the receipt tree."""
    pinned_json(manifest, trusted_manifest_sha256, "qualification")
    pin, _, _ = gate.tiles(manifest, regions)
    if pin != trusted_manifest_sha256:
        raise gate.Refused("authoritative qualification manifest was replaced")
    # This check intentionally accepts regions only. Publication and processing
    # a master require separate native evidence and stream provenance.
    if master is not None:
        raise gate.Refused("this region preflight cannot admit a master or export")
    return {"regions_rechecked":len(regions), "export_permitted":False,
            "denoise_permitted":False, "native_execution_authorized":False}


@dataclass(frozen=True)
class FilmEnvelope:
    width: int
    height: int
    scale: int
    triangles: int
    vertices: int
    faces: int
    glass: bool = True
    tile_width: int = 256
    tile_height: int = 128

    def bytes(self, path_extra, cpu_retained_extra, encode_extra):
        values = (self.width, self.height, self.scale, self.triangles, self.vertices,
                  self.faces, self.tile_width, self.tile_height, path_extra,
                  cpu_retained_extra, encode_extra)
        if any(type(n) is not int or not 0 <= n < 2**64 for n in values) or type(self.glass) is not bool:
            raise ValueError("resource inputs require unsigned integer counts and a boolean glass flag")
        w,h,s,t = self.width,self.height,self.scale,self.triangles
        if not (0<w<=OUTPUT_SIDE_LIMIT and 0<h<=OUTPUT_SIDE_LIMIT and w*h<=OUTPUT_PIXEL_LIMIT and s in (1,2)):
            raise ValueError("outside supported output envelope")
        if self.tile_width<1 or self.tile_height<1:
            raise ValueError("invalid tile")
        pixels=w*h
        tw,th=min(w,self.tile_width),min(h,self.tile_height)
        band=w*th*16
        tile=tw*th*s*s
        if tw*s > TILE_SIDE_LIMIT or th*s > TILE_SIDE_LIMIT or tile > TILE_PIXEL_LIMIT:
            raise ValueError("sampled tile exceeds its native scratch envelope")
        geometry=t*164+self.vertices*48+self.faces*256
        prepare=t*488+MIB+cpu_retained_extra
        if self.glass: prepare+=144*MIB+t*144
        tile_scratch=tile*(240+path_extra)+tile*8+65536
        base_tiles_exr=tile*16+th*s*16+4096
        film_exr=pixels*16+h*16+4096
        png=pixels*8+65536
        film=4*pixels+band+film_exr
        admission=(geometry+prepare+tile_scratch+film+png+w*16+4096+encode_extra)
        return {"traced_pixels":pixels*s*s, "tile_pixels":tile, "tiles":((w+tw-1)//tw)*((h+th-1)//th),
                "band":band, "raw_exr":film_exr, "rgba":pixels*4, "png":png,
                "projected_host_admission":admission, "required_base_admission":geometry+prepare+tile_scratch+base_tiles_exr,
                "retained_memory_floor_of_seal_plus_decode":film_exr+pixels*16,
                "triangle_binding_upper":t*144, "node_binding_upper":t*2*32}


def project_output_ladder(repo, inventory, trusted_pin, *, geometry_policy="fixed"):
    """Project independent 4K and 8K gates for one explicit host policy."""
    if geometry_policy not in ("fixed", "device"):
        raise gate.Refused("unknown geometry policy")
    case = pinned_json(inventory, trusted_pin, "capacity inventory")
    fields = {"schema", "scope", "build_sha256", "scene_sha256", "bodies",
              "triangles", "vertices", "faces", "glass", "binding_bytes",
              "preparation_extra_bytes"}
    if (set(case) != fields or case["schema"] != "penumbra-capacity-inventory-v1"
            or case["scope"] not in ("synthetic", "authored_opus", "authored_cad")):
        raise gate.Refused("unknown or incomplete capacity inventory")
    for key in ("build_sha256", "scene_sha256"):
        gate.digest(case[key])
    for key in ("bodies", "triangles", "vertices", "faces", "binding_bytes",
                "preparation_extra_bytes"):
        if type(case[key]) is not int or not 0 <= case[key] < 2**64:
            raise gate.Refused("capacity inventory requires unsigned integer counts")
    binding = case["binding_bytes"]
    if not 0 < binding <= 256 * MIB:
        raise gate.Refused("invalid negotiated Tiled Final binding size")
    stride = verify_current_source(repo)
    if geometry_policy == "device":
        # Mirror the opt-in host's independent conservative upper bounds.
        # The full feature/film byte estimator below still applies.
        ceilings = dict(triangles=min(binding // 144, binding // 64, TILED_HOST_LIMIT // (164 + 488)),
                        vertices=TILED_HOST_LIMIT // 48, faces=TILED_HOST_LIMIT // 256)
    else:
        ceilings = dict(triangles=TRIANGLE_LIMIT, vertices=3 * TRIANGLE_LIMIT, faces=TRIANGLE_LIMIT)

    def project(w,h,s):
        envelope = FilmEnvelope(w,h,s,case["triangles"],case["vertices"],case["faces"],case["glass"])
        b = envelope.bytes(stride,case["preparation_extra_bytes"],0)
        reasons = []
        if not (0 < case["bodies"] <= 4096 and 0 < case["triangles"]
                and all(case[k] <= ceiling for k, ceiling in ceilings.items())):
            reasons.append("geometry_count")
        if b["triangle_binding_upper"] > binding:
            reasons.append("triangle_binding")
        if b["node_binding_upper"] > binding:
            reasons.append("node_binding")
        if b["required_base_admission"] > TILED_HOST_LIMIT:
            reasons.append("base_tile_host_ledger")
        if b["projected_host_admission"] > TILED_HOST_LIMIT:
            reasons.append("whole_still_host_ledger")
        return {"output": [w,h], "scale": s, "sampled_output": [w*s,h*s],
                "resource_bytes": b, "projected_refusal_reasons": reasons,
                "modeled_additional_host_bytes": max(0, b["required_base_admission"] - TILED_HOST_LIMIT,
                                                      b["projected_host_admission"] - TILED_HOST_LIMIT),
                "modeled_additional_binding_bytes": max(0, b["triangle_binding_upper"] - binding,
                                                         b["node_binding_upper"] - binding)}

    def find_headroom(scale):
        # Restrict to exact 16:9 integer rasters. All modeled charges are
        # nondecreasing along this lattice, including clamping tile extents.
        # Zero is a sentinel; it is not submitted to the film estimator.
        hi = min(OUTPUT_SIDE_LIMIT // 16, OUTPUT_SIDE_LIMIT // 9,
                 isqrt(OUTPUT_PIXEL_LIMIT // (16 * 9)))
        lo = 0
        while lo < hi:
            mid = (lo + hi + 1) // 2
            if project(16*mid,9*mid,scale)["projected_refusal_reasons"]:
                hi = mid - 1
            else:
                lo = mid
        return {"scale": scale,
                "largest_16_9_output_within_projection": [16*lo,9*lo] if lo else None}

    return {"scope": case["scope"], "kind": "capacity_projection_with_raw_exr",
            "geometry_policy": geometry_policy,
            "limits": {"host_bytes": TILED_HOST_LIMIT, "binding_bytes": binding,
                       "geometry_ceilings": ceilings},
            "rows": [project(*args) for args in LADDER],
            "projection_headroom": [find_headroom(scale) for scale in (1,2)],
            "native_execution_authorized": False, "render_qualified": False,
            "export_permitted": False, "denoise_permitted": False}


def verify_current_source(repo:Path):
    """Refuse if this independent projection no longer maps to the source."""
    def pin(file,*landmarks):
        txt=(repo/file).read_text()
        if any(txt.count(fragment)!=1 for fragment in landmarks):
            raise ValueError("source changed; re-audit the allocation lifetimes")
        return txt
    film=pin("crates/gpu/src/wavefront/film.rs",
             "const DEFAULT_TILE: [u32; 2] = [256, 128];",
             "const TILED_WORK_LIMIT: u64 = 2048 << 20;",
             "const TILED_GEOMETRY_TRIANGLES: u64 = 1_250_000;",
             "a.pixel_scratch_bytes += pixels * 4 + plan.scanline_band_bytes();",
             "a.preparation_bytes += u64::from(request.width) * 16 + 4096;",
             "a.encoded_limit = pixels * 8 + 65536;",
             "drop(scene);","self.run.take();","self.display.encode_at(","reserve(&mut band, (plan.output[0] * plan.tile[1]) as usize)?;")
    if not film.index("drop(scene);") < film.index("let display = Presentation",film.index("drop(scene);")):
        raise ValueError("source changed; full film could overlap owned scene")
    if not film.index("self.run.take();") < film.index("self.display.encode_at("):
        raise ValueError("source changed; PNG encoding could overlap native Run")
    pin("crates/gpu/src/wavefront/mod.rs",
        "const BENCHMARK_MAX_PIXELS: u64 = 131_072;",
        "max_dimension: 1024, max_pixels: 524_288",
        "if scene.meshes.len() > 4096 || (!self.supports_glass_models()",
        "triangles * core::TRIANGLE_BYTES > binding_limit || 2 * triangles * core::NODE_BYTES > binding_limit",
        "const GEOMETRY_TRIANGLE_BYTES: u64 = 164;",
        "const GEOMETRY_VERTEX_BYTES: u64 = 48;",
        "const GEOMETRY_FACE_BYTES: u64 = 256;",
        "const GEOMETRY_PREP_TRIANGLE_BYTES: u64 = 488;",
        "binding / core::TRIANGLE_BYTES)",
        ".min(binding / (2 * core::NODE_BYTES))",
        ".min(memory / (GEOMETRY_TRIANGLE_BYTES + GEOMETRY_PREP_TRIANGLE_BYTES));",
        "[triangles, memory / GEOMETRY_FACE_BYTES, memory / GEOMETRY_VERTEX_BYTES]",
        "triangles * GEOMETRY_TRIANGLE_BYTES + vertices * GEOMETRY_VERTEX_BYTES + faces * GEOMETRY_FACE_BYTES",
        "pixels * (240 + core::PATH_EXTRA_BYTES)",
        "(128 << 20) + triangles * 144 + (16 << 20)",
        "triangles * GEOMETRY_PREP_TRIANGLE_BYTES + (1 << 20) + optical_bytes + adaptive_bytes + texture_bytes + hdr_bytes")
    pin("crates/render/src/job/linear_exr.rs","Ok(w * h * 16 + h * 16 + 4096)",
        "w > 8192 || h > 8192 || w * h > super::MAX_OUTPUT_PIXELS")
    pin("crates/render/src/job/quality.rs","MAX_OUTPUT_PIXELS: u64 = 33_554_432;")
    core=pin("crates/gpu/src/wavefront/core.rs","PATH_BYTES - 144",
             "TRIANGLE_BYTES: u64 = 144;","NODE_BYTES: u64 = 32;", ".min(256 << 20);")
    if core.count("PATH_BYTES: u64 = 11 * 16;")!=1:
        raise ValueError("path stride changed")
    return 11*16-144

def main(argv=None):
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("repo", type=Path)
    cli.add_argument("private_inventory", type=Path)
    cli.add_argument("trusted_sha256")
    cli.add_argument("--geometry-policy", choices=["fixed", "device"], default="fixed")
    args = cli.parse_args(argv)
    try:
        result = project_output_ladder(args.repo, args.private_inventory, args.trusted_sha256,
                                       geometry_policy=args.geometry_policy)
    except (OSError, ValueError, TypeError):
        cli.exit(2, "Capacity projection refused; check input provenance, type and source limits.\n")
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
