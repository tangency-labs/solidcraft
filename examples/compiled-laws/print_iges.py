"""Independent print comparison for the compact IGES fixtures, in millimetres."""
import argparse
import json
import math
from pathlib import Path
import struct
from xml.etree import ElementTree as ET
import zipfile

from check_iges import audit, basis, cross, require
from check_stl import check, check_records

CORE = "http://schemas.microsoft.com/3dmanufacturing/core/2015/02"
MODEL = "3D/3dmodel.model"
XYZ = struct.Struct("<3f")
TRI = struct.Struct("<12fH")


def derivative_bound(p):
    """Second differences give derivative hulls on a unit Bezier span."""
    def diff(a, b, c, d):
        return math.hypot(*(x-y-z+w for x, y, z, w in zip(p[a], p[b], p[c], p[d])))
    uu = max(diff(i, i+1, i+1, i+2) for i in range(16) if i % 4 < 2)
    vv = max(diff(i, i+4, i+4, i+8) for i in range(8))
    uv = max(diff(i, i+1, i+4, i+5) for i in range(12) if i % 4 < 3)
    # Bilinear interpolation costs (|Puu|+|Pvv|)h²/8. Replacing the
    # bilinear by either triangle costs at most |Puv|h²/4, by integrating
    # the mixed derivative over the square. Matching parameters works
    # both ways. These are numerical estimates without interval rounding.
    return 6*(uu+vv)/8 + 9*uv/4


def normal(a, b, c):
    n = cross(tuple(x-y for x, y in zip(b, a)), tuple(x-y for x, y in zip(c, a)))
    length = math.hypot(*n)
    require(length > 0 and math.isfinite(length), "degenerate triangle")
    return tuple(x/length for x in n)


def tessellate(cells, steps):
    weights = [basis(i/steps)[0] for i in range(steps+1)]
    ids, triangles = {}, []
    rounding = 0.
    for p, sense in cells:
        grid = []
        axes = list(zip(*p))
        for v in weights:
            row = []
            for u in weights:
                w = [x*y for y in v for x in u]
                q = tuple(math.fsum(a*b for a, b in zip(w, axis)) for axis in axes)
                # Canonicalize roundoff at coordinate zero before binary32
                # conversion. No welding is performed when checking the files.
                point = XYZ.unpack(XYZ.pack(*(0. if abs(x) < 1e-12 else x for x in q)))
                rounding = max(rounding, math.dist(point, q))
                row.append(ids.setdefault(point, len(ids)))
            grid.append(row)
        for lo, hi in zip(grid, grid[1:]):
            for a, b, c, d in zip(lo, lo[1:], hi[1:], hi):
                triangles.extend(((a,b,c), (a,c,d)) if sense else ((a,c,b), (a,d,c)))
    return list(ids), triangles, rounding


def write(stem, vertices, triangles):
    with stem.with_suffix(".stl").open("xb") as out:
        out.write(struct.pack("<80sI", b"SolidCraft IGES comparison in mm", len(triangles)))
        for i, j, k in triangles:
            a, b, c = vertices[i], vertices[j], vertices[k]
            out.write(TRI.pack(*normal(a, b, c), *a, *b, *c, 0))
    with zipfile.ZipFile(stem.with_suffix(".3mf"), "x", zipfile.ZIP_DEFLATED) as out:
        out.writestr("[Content_Types].xml",
            '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>')
        out.writestr("_rels/.rels",
            '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            '<Relationship Target="/3D/3dmodel.model" Id="model" '
            'Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>')
        with out.open(MODEL, "w") as stream:
            stream.write((f'<model unit="millimeter" xml:lang="en-US" xmlns="{CORE}">'
                          '<resources><object id="1" type="model"><mesh><vertices>').encode())
            for x, y, z in vertices:
                stream.write(f'<vertex x="{x}" y="{y}" z="{z}"/>'.encode())
            stream.write(b'</vertices><triangles>')
            for a, b, c in triangles:
                stream.write(f'<triangle v1="{a}" v2="{b}" v3="{c}"/>'.encode())
            stream.write(b'</triangles></mesh></object></resources><build><item objectid="1"/></build></model>')


def indexed_mesh(path, number=float):
    """Strict single-object, identity placement subset used by this comparison."""
    with zipfile.ZipFile(path) as package:
        relationships = ET.fromstring(package.read("_rels/.rels"))
        rel, = (r for r in relationships if r.get("Type", "").endswith("/3dmodel"))
        require(rel.get("Target") == "/"+MODEL and rel.get("TargetMode", "Internal") == "Internal", "model part")
        root = ET.fromstring(package.read(MODEL))
    ns = {"": CORE}
    require(root.tag == "{"+CORE+"}model" and root.get("unit") == "millimeter", "unit")
    obj, = root.findall("resources/object", ns)
    item, = root.findall("build/item", ns)
    require(obj.get("type") == "model" and obj.get("id") == item.get("objectid"), "build item")
    require("transform" not in item.attrib, "expected identity placement")
    mesh, = obj.findall("mesh", ns)
    points = [tuple(number(p.attrib[k]) for k in "xyz") for p in mesh.findall("vertices/vertex", ns)]
    require(len(set(points)) == len(points), "duplicate 3MF vertices")
    triangles = []
    for t in mesh.findall("triangles/triangle", ns):
        indices = [int(t.attrib[k]) for k in ("v1", "v2", "v3")]
        require(all(0 <= i < len(points) for i in indices), "bad index")
        triangles.append(indices)
    require(set(range(len(points))) == {i for row in triangles for i in row}, "unused vertices")
    return points, triangles


def read_print(path):
    points, triangles = indexed_mesh(path)
    for indices in triangles:
        a, b, c = (points[i] for i in indices)
        yield (*normal(a, b, c), *a, *b, *c)


def run(folder, case, out):
    cells = []
    chi = 0 if case.startswith("T") else 2
    report = audit(folder / "model.igs", chi, lambda p, s: cells.append((p,s)))
    curvature = max(derivative_bound(p) for p, _ in cells)
    steps = max(1, math.ceil(math.sqrt(curvature / 0.043)))
    require(steps <= 12, ("grid exceeds budget", steps))
    pts, triangles, quant = tessellate(cells, steps)
    estimate = curvature / steps**2 + quant
    require(estimate < 0.045, estimate)
    out.mkdir()
    stem = out / case
    write(stem, pts, triangles)
    del pts, triangles
    expected = report["reference_mm3"]
    stl = check(stem.with_suffix(".stl"), expected, chi)
    model = stem.with_suffix(".3mf")
    threemf = check_records(model, read_print(model), expected, chi)
    require(stl["volume_mm3"] == threemf["volume_mm3"], "print volume mismatch")
    result = dict(iges=report, divisions_per_span=steps, coordinate_rounding_mm=quant,
                  mesh_to_fit_estimate_mm=estimate, stl=stl, threemf=threemf)
    (out / "print.json").write_text(json.dumps(result, indent=2)+"\n", encoding="utf-8")
    print(case, steps, estimate, stl["triangles"], flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("cases", nargs="*", choices=list(json.loads(Path(__file__).with_name("cases.json").read_text())))
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    for name in args.cases or json.loads(Path(__file__).with_name("cases.json").read_text()):
        run(args.input / name, name, args.output / name)
