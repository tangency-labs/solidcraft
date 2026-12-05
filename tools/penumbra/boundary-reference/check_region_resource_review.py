"""Private QC projection, not a render admission decision or receipt producer."""
from dataclasses import dataclass
import re
from pathlib import Path

import qualify_opus_regions as gate

MIB = 1 << 20


def qualified_preflight(manifest, regions, trusted_manifest_sha256, master=None):
    """The trusted pin must come from the operator, outside the receipt tree."""
    if not re.fullmatch(r"[a-f0-9]{64}", trusted_manifest_sha256):
        raise gate.Refused("no externally trusted qualification pin")
    if manifest.is_symlink() or gate.hash_file(manifest) != trusted_manifest_sha256:
        raise gate.Refused("qualification manifest disagrees with trusted pin")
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
        w,h,s,t = self.width,self.height,self.scale,self.triangles
        if not (0<w<=8192 and 0<h<=8192 and w*h<=33554432 and s in (1,2)):
            raise ValueError("outside supported output envelope")
        if min(t,self.vertices,self.faces,path_extra,cpu_retained_extra,encode_extra)<0:
            raise ValueError("negative resource bound")
        if self.tile_width<1 or self.tile_height<1:
            raise ValueError("invalid tile")
        pixels=w*h
        tw,th=min(w,self.tile_width),min(h,self.tile_height)
        band=w*th*16
        tile=tw*th*s*s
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
             "a.pixel_scratch_bytes += pixels * 4 + plan.scanline_band_bytes();",
             "a.preparation_bytes += u64::from(request.width) * 16 + 4096;",
             "a.encoded_limit = pixels * 8 + 65536;",
             "drop(scene);","self.run.take();","self.display.encode_at(","reserve(&mut band, (plan.output[0] * plan.tile[1]) as usize)?;")
    if not film.index("drop(scene);") < film.index("let display = Presentation",film.index("drop(scene);")):
        raise ValueError("source changed; full film could overlap owned scene")
    if not film.index("self.run.take();") < film.index("self.display.encode_at("):
        raise ValueError("source changed; PNG encoding could overlap native Run")
    pin("crates/gpu/src/wavefront/mod.rs",
        "triangles * 164 + vertices * 48 + faces * 256",
        "pixels * (240 + core::PATH_EXTRA_BYTES)",
        "(128 << 20) + triangles * 144 + (16 << 20)",
        "triangles * 488 + (1 << 20) + optical_bytes + adaptive_bytes + texture_bytes + hdr_bytes")
    pin("crates/render/src/job/linear_exr.rs","Ok(w * h * 16 + h * 16 + 4096)")
    core=pin("crates/gpu/src/wavefront/core.rs","PATH_BYTES - 144",
             "TRIANGLE_BYTES: u64 = 144;","NODE_BYTES: u64 = 32;")
    if core.count("PATH_BYTES: u64 = 11 * 16;")!=1:
        raise ValueError("path stride changed")
    return 11*16-144
