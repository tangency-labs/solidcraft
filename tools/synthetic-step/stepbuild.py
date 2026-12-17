"""A small STEP AP214 writer for synthetic test geometry: every number comes from the caller's
formulas, nothing is read from any other file. One ADVANCED_BREP_SHAPE_REPRESENTATION, millimetres,
a stated uncertainty. The header and every name are fixed or generated (`HEADER` below and the
caller's case name), so two runs write the same bytes.
"""
from __future__ import annotations

import math


# Fixed header values: no user, organisation, machine, path or clock reaches a file.
HEADER = {
    "description": "synthetic test geometry generated from formulas",
    "timestamp": "2000-01-01T00:00:00",
    "author": "synthetic",
    "organization": "SolidCraft test corpus",
    "preprocessor": "synthetic-step generator",
    "originating_system": "synthetic-step generator",
}


def f(x: float) -> str:
    """A number as a STEP REAL, the shortest text that reads back to the same double."""
    x = float(x)
    if x == 0:
        return "0."
    r = repr(x)
    if "e" in r:
        m, e = r.split("e")
        if "." not in m:
            m += "."
        return f"{m}E{int(e)}"
    return r if "." in r else r + "."


class Step:
    def __init__(self):
        self.recs: list[tuple[int, str]] = []
        self.n = 0

    def add(self, body: str) -> int:
        self.n += 1
        self.recs.append((self.n, body))
        return self.n

    # geometry
    def point(self, p):
        return self.add(f"CARTESIAN_POINT('',({','.join(f(c) for c in p)}))")

    def direction(self, d):
        n = math.sqrt(sum(c * c for c in d))
        return self.add(f"DIRECTION('',({','.join(f(c / n) for c in d)}))")

    def axis(self, origin, z, x=None):
        return self.add(f"AXIS2_PLACEMENT_3D('',#{self.point(origin)},#{self.direction(z)},{('#' + str(self.direction(x))) if x else '$'})")

    def line(self, a, b):
        d = [b[i] - a[i] for i in range(3)]
        L = math.sqrt(sum(c * c for c in d))
        v = self.add(f"VECTOR('',#{self.direction(d)},{f(L)})")
        return self.add(f"LINE('',#{self.point(a)},#{v})")

    def circle(self, origin, z, x, r):
        return self.add(f"CIRCLE('',#{self.axis(origin, z, x)},{f(r)})")

    def bspline_curve(self, degree, poles, mults, knots, weights=None):
        ps = ",".join(f"#{self.point(p)}" for p in poles)
        m = ",".join(str(k) for k in mults)
        k = ",".join(f(x) for x in knots)
        if weights is None:
            return self.add(f"B_SPLINE_CURVE_WITH_KNOTS('',{degree},({ps}),.UNSPECIFIED.,.F.,.F.,({m}),({k}),.UNSPECIFIED.)")
        w = ",".join(f(x) for x in weights)
        return self.add(f"(BOUNDED_CURVE()B_SPLINE_CURVE({degree},({ps}),.UNSPECIFIED.,.F.,.F.)"
                        f"B_SPLINE_CURVE_WITH_KNOTS(({m}),({k}),.UNSPECIFIED.)CURVE()GEOMETRIC_REPRESENTATION_ITEM()"
                        f"RATIONAL_B_SPLINE_CURVE(({w}))REPRESENTATION_ITEM(''))")

    def torus(self, origin, z, x, major, minor):
        return self.add(f"TOROIDAL_SURFACE('',#{self.axis(origin, z, x)},{f(major)},{f(minor)})")

    def rational_circle(self, centre, r):
        """A full circle about z as a closed rational quadratic B-spline of 9 control points."""
        cx, cy, cz = centre
        w = math.sqrt(0.5)
        corners = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1), (1, 0)]
        poles = [(cx + r * a, cy + r * b, cz) for a, b in corners]
        weights = [1, w, 1, w, 1, w, 1, w, 1]
        return self.bspline_curve(2, poles, (3, 2, 2, 2, 3), (0.0, 0.25, 0.5, 0.75, 1.0), weights)

    def sphere(self, origin, z, x, r):
        return self.add(f"SPHERICAL_SURFACE('',#{self.axis(origin, z, x)},{f(r)})")

    def plane(self, origin, z, x):
        return self.add(f"PLANE('',#{self.axis(origin, z, x)})")

    def cylinder(self, origin, z, x, r):
        return self.add(f"CYLINDRICAL_SURFACE('',#{self.axis(origin, z, x)},{f(r)})")

    def cone(self, origin, z, x, r, semi_angle):
        return self.add(f"CONICAL_SURFACE('',#{self.axis(origin, z, x)},{f(r)},{f(semi_angle)})")

    def bspline_surface(self, du, dv, grid, umults, vmults, uknots, vknots):
        rows = ",".join("(" + ",".join(f"#{self.point(p)}" for p in row) + ")" for row in grid)
        um, vm = ",".join(map(str, umults)), ",".join(map(str, vmults))
        uk, vk = ",".join(f(x) for x in uknots), ",".join(f(x) for x in vknots)
        return self.add(f"B_SPLINE_SURFACE_WITH_KNOTS('',{du},{dv},({rows}),.UNSPECIFIED.,.F.,.F.,.F.,({um}),({vm}),({uk}),({vk}),.UNSPECIFIED.)")

    # topology
    def vertex(self, p):
        return self.add(f"VERTEX_POINT('',#{self.point(p)})")

    def edge(self, v1, v2, curve, same=True):
        c = "$" if curve is None else f"#{curve}"
        return self.add(f"EDGE_CURVE('',#{v1},#{v2},{c},{'.T.' if same else '.F.'})")

    def loop(self, uses):
        """uses: [(edge, forward)]"""
        oes = [self.add(f"ORIENTED_EDGE('',*,*,#{e},{'.T.' if fw else '.F.'})") for e, fw in uses]
        return self.add(f"EDGE_LOOP('',({','.join('#' + str(o) for o in oes)}))")

    def face(self, loops, surface, same=True, outer_first=True):
        """loops: [(loop, orientation)]; the first is the outer bound unless outer_first is False."""
        bs = []
        for i, (l, ori) in enumerate(loops):
            kind = "FACE_OUTER_BOUND" if (i == 0 and outer_first) else "FACE_BOUND"
            bs.append(self.add(f"{kind}('',#{l},{'.T.' if ori else '.F.'})"))
        return self.add(f"ADVANCED_FACE('',({','.join('#' + str(b) for b in bs)}),#{surface},{'.T.' if same else '.F.'})")

    def finish(self, faces, uncertainty=1e-6, name="", solids=None, body_names=None) -> str:
        """faces: one solid's faces; or solids=[...] for several bodies in one file, each a list of
        faces, or {"faces": [...], "voids": [[...], ...]} (BREP_WITH_VOIDS), or {"open": [...]}
        (a SHELL_BASED_SURFACE_MODEL of one OPEN_SHELL, written in its own surface representation).
        name: the file's generated name (FILE_NAME and the shape representations); body_names: one
        generated name per body (default `<name>_bNN`)."""
        ids, surf_ids = [], []
        bodies = solids if solids is not None else [faces]
        names = body_names or [f"{name}_b{i + 1:02d}" if name else "" for i in range(len(bodies))]
        for body, bname in zip(bodies, names):
            if isinstance(body, dict) and "open" in body:
                sh = self.add(f"OPEN_SHELL('',({','.join('#' + str(x) for x in body['open'])}))")
                surf_ids.append(self.add(f"SHELL_BASED_SURFACE_MODEL('{bname}',(#{sh}))"))
                continue
            fs = body["faces"] if isinstance(body, dict) else body
            shell = self.add(f"CLOSED_SHELL('',({','.join('#' + str(x) for x in fs)}))")
            if isinstance(body, dict) and body.get("voids"):
                vs = []
                for v in body["voids"]:
                    vsh = self.add(f"CLOSED_SHELL('',({','.join('#' + str(x) for x in v)}))")
                    vs.append(self.add(f"ORIENTED_CLOSED_SHELL('',*,#{vsh},.F.)"))
                ids.append(self.add(f"BREP_WITH_VOIDS('{bname}',#{shell},({','.join('#' + str(x) for x in vs)}))"))
            else:
                ids.append(self.add(f"MANIFOLD_SOLID_BREP('{bname}',#{shell})"))
        lu = self.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))")
        au = self.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))")
        um = self.add(f"UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({f(uncertainty)}),#{lu},'','')")
        ctx = self.add(f"(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{um}))"
                       f"GLOBAL_UNIT_ASSIGNED_CONTEXT((#{lu},#{au}))REPRESENTATION_CONTEXT('',''))")
        if ids:
            self.add(f"ADVANCED_BREP_SHAPE_REPRESENTATION('{name}',({','.join('#' + str(i) for i in ids)}),#{ctx})")
        if surf_ids:
            self.add(f"MANIFOLD_SURFACE_SHAPE_REPRESENTATION('{name}',({','.join('#' + str(i) for i in surf_ids)}),#{ctx})")
        h = HEADER
        file_name = f"{name}.step" if name else ""
        out = ["ISO-10303-21;", "HEADER;", f"FILE_DESCRIPTION(('{h['description']}'),'2;1');",
               f"FILE_NAME('{file_name}','{h['timestamp']}',('{h['author']}'),('{h['organization']}'),"
               f"'{h['preprocessor']}','{h['originating_system']}','');",
               "FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));", "ENDSEC;", "DATA;"]
        out += [f"#{i}={b};" for i, b in self.recs]
        out += ["ENDSEC;", "END-ISO-10303-21;", ""]
        return "\n".join(out)


def box_corners(lx, ly, lz):
    return [(x, y, z) for z in (0, lz) for y in (0, ly) for x in (0, lx)]
