"""Circular membrane (3,3) as a native, editable law on a cylinder or box.

The angular part is cos(3 theta). The radial part is J3 evaluated up to
its third positive zero. Factor the zeros out before approximating the
remaining smooth multiplier with functions available to Law Patch.
"""
import argparse
import math
import os
from pathlib import Path

from klein_wall import check_body
from runtime_demo import save, solid, verify
from runtime_enclosure import enclose
from runtime_surface import set_coefficient


def j3(x):
    term = (x/2)**3/6
    terms = [term]
    for k in range(1, 50):
        term *= -x*x/(4*k*(k+3))
        terms.append(term)
    return math.fsum(terms)


def zero(a, b):
    if j3(a) * j3(b) >= 0:
        raise ValueError("Expected a bracket around a zero of J3")
    for _ in range(52):
        mid = (a+b)/2
        if j3(mid)*j3(a) > 0:
            a = mid
        else:
            b = mid
    return (a+b)/2


roots = [zero(i, i+1) for i in (6, 9, 13)]
alpha = roots[-1]
ratios = [(alpha/x)**2 for x in roots]


def coefficients():
    # Interpolate log of the smooth remainder at six Chebyshev nodes.
    xs = [0.5*(1-math.cos(math.pi*(2*i+1)/12)) for i in range(6)]
    coeff = [0.]*6
    for x in xs:
        t = alpha*math.sqrt(x)
        y = math.log(j3(t)/((t**3/48)*math.prod(1-r*x for r in ratios)))
        poly = [1.]
        for other in xs:
            if other != x:
                poly = [(b-other*a)/(x-other) for a, b in zip(poly+[0.], [0.]+poly)]
        for i, p in enumerate(poly):
            coeff[i] += p*y
    return coeff


c = coefficients()


def equation():
    # r³ cos(3 theta) = u (u² - 3v²). J3(t) starts with t³/48,
    # with t = alpha*r/10. Absorb the constant term into the scale.
    s = "(0.01*(u*u+v*v))"
    tail = str(c[-1])
    for a in reversed(c[1:-1]):
        tail = f"{a}+{s}*({tail})"
    factors = "".join(f"*(1-{r}*{s})" for r in ratios)
    return f"7+A*{alpha**3*math.exp(c[0])/48000}*u*(u*u-3*v*v){factors}*exp({s}*({tail}))"


def deviation(r):
    s = r*r
    approx = ((alpha*r)**3/48 * math.prod(1-q*s for q in ratios)
              * math.exp(sum(p*s**i for i, p in enumerate(c))))
    return abs(approx-j3(alpha*r))


BOX_SIDE = 22.0
BORDER_HEIGHT = 6.9


def add_square_border(doc):
    """Continue the solid to four flat sides without extrapolating the mode."""
    half = BOX_SIDE/2
    doc.cmd.solid.box(corner=[-half, -half, 0], length=BOX_SIDE, width=BOX_SIDE,
                      height=BORDER_HEIGHT, operation="new", body_name="Frame", name="SquareBlank")
    doc.cmd.solid.cylinder(base=[0, 0, -1], radius=10, height=BORDER_HEIGHT+2,
                           operation="cut", targets=["Frame"], name="MembraneOpening")
    result = doc.call("solid.combine", target="Enclosure", tools=["Frame"], operation="join",
                      keep_tools=False, name="JoinFrame")
    if result.get("warning"):
        raise ValueError(result)


def check_petals(folder, name="Membrane33"):
    """Check the sign and magnitude in all 18 lobes of the exported mesh."""
    from gallery import draw
    framed = name == "Membrane33Box"
    height = draw(folder / (name+".stl"), name, "height", height_scale=(24 if framed else 22, 7, 1.75))
    if framed:
        for x, y in ((10.5, 0), (0, 10.5), (10.5, 10.5), (-10.5, -10.5)):
            if abs(height(x, y) - BORDER_HEIGHT) > 1e-5:
                raise ValueError("Unexpected height on the flat border")
    errors = []
    for r in (0.32, 0.62, 0.87):
        for i in range(6):
            theta = math.pi*i/3
            expected = 4*j3(alpha*r)*math.cos(3*theta)
            actual = height(10*r*math.cos(theta), 10*r*math.sin(theta))-7
            errors.append(abs(actual-expected))
            if actual*expected <= 0 or errors[-1] > 0.05:
                raise ValueError((r, theta, expected, actual))
    save(folder / "Petals.json", dict(samples=len(errors), max_error_mm=max(errors)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory")
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--box", action="store_true", help="add a square border around the original mode")
    parser.add_argument("--audit", action="store_true")
    args = parser.parse_args()
    cli = str(args.cli.resolve(strict=True))
    os.environ.update(SOLIDCRAFT_CLI=cli, SOLIDCRAFT_NO_DOWNLOAD="1")
    import solidcraft as sc

    law = dict(version="xyz.v1", coordinates=["u", "v", equation()],
               u=[-10.1, 10.1], v=[-10.1, 10.1], tolerance_mm=0.05,
               parameters=[dict(name="A", value=4, bounds=[0, 5])])
    err = 4*max(deviation(i/10000) for i in range(10001))
    if err > 0.00011 or max(abs(j3(x)) for x in roots) > 1e-9:
        raise ValueError("Bessel approximation failed")
    folder = args.output.resolve()
    folder.mkdir(parents=True)
    name = "Membrane33Box" if args.box else "Membrane33"
    save(folder / (name+".json"), law)
    save(folder / "Mode.json", dict(order=[3,3], roots=roots, radii_mm=[10*x/alpha for x in roots],
                                   samples=10001, sampled_law_error_mm=err))
    opts = dict(cli=cli, allow_paths=[str(folder)])
    # Opposite angular displacements cancel exactly over the disk.
    volume = 700*math.pi
    if args.box:
        volume += (BOX_SIDE**2 - 100*math.pi)*BORDER_HEIGHT
    with sc.headless(**opts) as doc:
        feature = enclose(doc, "cylinder", law)
        if args.box:
            add_square_border(doc)
        check_body(doc, folder, name)
        solid(sc, opts, folder, doc, name, volume, args.audit,
              stl_options=dict(curved_faces="chord", flat_faces="compact", quality="fine"))
    with sc.headless(design=str(folder / (name+".sc")), **opts) as doc:
        if doc.call("timeline.inspect", feature=feature)["definition"]["law"] != law:
            raise ValueError("Source changed")
        original, = doc.call("inspect.measure")["bodies"]
        set_coefficient(doc, feature, "A", 2)
        changed = verify(doc, volume, folder / "Edited.json", 1e-5)
        if changed["kernel"] != original["kernel"] or changed["area_mm2"] >= original["area_mm2"]:
            raise ValueError("The amplitude edit failed")
        doc.call("edit.undo")
        restored, = doc.call("inspect.measure")["bodies"]
        if abs(original["area_mm2"] - restored["area_mm2"]) > 1e-6:
            raise ValueError("Undo failed")
    if args.audit:
        check_petals(folder, name)


if __name__ == "__main__":
    main()
