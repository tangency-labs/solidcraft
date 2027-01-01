"""A rectangular enclosure with eleven complete circular ripple crests."""
import argparse
import math
import os
from pathlib import Path

from klein_wall import check_body
from runtime_demo import save, solid


K = 23 * math.pi / math.log(5)
A = 0.55
Z = f"6+A*exp(-0.0015*(u*u+v*v))*cos({K}*ln(1+0.01*(u*u+v*v)))"


def reference():
    # Integrate over the rectangular footprint independently of the fit.
    n = 512
    def dz(s):
        return A * math.exp(-0.0015*s) * math.cos(K * math.log1p(0.01*s))
    xs = [(22*(i+0.5)/n)**2 for i in range(n)]
    ys = [(20*(j+0.5)/n)**2 for j in range(n)]
    return 44 * 40 * (6 + math.fsum(dz(x+y) for x in xs for y in ys)/(n*n))


def check_rings(folder):
    """Check alternating complete crests and troughs on the actual STL."""
    from gallery import SIZE, draw
    # Put the two edges at y = ±20 on exact pixel rows for the last trough.
    height = draw(folder / "RippleBox.stl", "RippleBox", "height", height_scale=(SIZE/14, 6, A))
    report = []
    for half in range(1, 24):
        radius = 10 * math.sqrt(math.expm1(half * math.pi / K))
        sign = -1 if half % 2 else 1
        angles = (i * math.tau / 360 for i in range(360))
        margin = min(sign*(height(radius*math.cos(t), radius*math.sin(t))-6) for t in angles)
        if margin < 0.15:
            raise ValueError((radius, margin))
        report.append(dict(crest=sign > 0, radius_mm=radius, minimum_displacement_mm=margin))
    save(folder / "Rings.json", report)


def build(doc, folder):
    doc.cmd.solid.box(corner=[-22,-20,0], length=44, width=40, height=10, body_name="Block")
    tiles, reports = [], []
    for i in range(-2, 2):
        for j in range(-2, 2):
            name = f"Tile{i+2}{j+2}"
            law = dict(version="xyz.v1", coordinates=["u", "v", Z],
                       u=[i*11.25, (i+1)*11.25], v=[j*10.25, (j+1)*10.25],
                       tolerance_mm=0.03, parameters=[dict(name="A", value=A, bounds=[0, 0.65])])
            fit = doc.cmd.surface.law_patch(law=law, name="Make"+name, body_name=name)
            if fit.get("warning") or fit["spans"] != 32 or not 0 <= fit["position_bound_mm"] <= 0.03:
                raise ValueError(fit)
            tiles.append(name)
            reports.append(dict(law=law, bound_mm=fit["position_bound_mm"], spans=fit["spans"]))
            print(name, reports[-1]["bound_mm"], flush=True)
    save(folder / "Tiles.json", reports)
    joined = doc.call("surface.stitch", bodies=tiles, name="RippleRoof")
    print(joined, flush=True)
    roof, = joined["changed_bodies"]
    split = doc.cmd.solid.split_body(body="Block", tool_sheet="body",
                                    tool_body_features=[joined["feature"]], keep_name_at=[0,0,1],
                                    name="CutToRoof", body_name="Offcut")
    print(split, flush=True)
    if split["created_bodies"] != ["Offcut"] or split.get("warning"):
        raise ValueError(split)
    doc.cmd.solid.remove(bodies=[roof, "Offcut"], name="KeepLowerSolid")
    check_body(doc, folder, "RippleBox")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory")
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--audit", action="store_true")
    args = parser.parse_args()
    cli = str(args.cli.resolve(strict=True))
    os.environ.update(SOLIDCRAFT_CLI=cli, SOLIDCRAFT_NO_DOWNLOAD="1")
    import solidcraft as sc

    folder = args.output.resolve()
    folder.mkdir(parents=True)
    opts = dict(cli=cli, allow_paths=[str(folder)])
    expected = reference()
    print("Reference", expected, flush=True)
    with sc.headless(**opts) as doc:
        build(doc, folder)
        solid(sc, opts, folder, doc, "RippleBox", expected, args.audit,
              stl_options=dict(curved_faces="chord", flat_faces="compact"))
    if args.audit:
        check_rings(folder)


if __name__ == "__main__":
    main()
