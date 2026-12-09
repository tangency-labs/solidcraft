"""A box from formulas, with hooks to swap one face's surface or one edge's curve."""
from stepbuild import Step

# Corner index = x + 2y + 4z. Each face's corners run counter-clockwise about its outward normal.
FACES = {
    "bottom": ((0, 2, 3, 1), (0, 0, -1), (1, 0, 0)),
    "top":    ((4, 5, 7, 6), (0, 0, 1), (1, 0, 0)),
    "front":  ((0, 1, 5, 4), (0, -1, 0), (1, 0, 0)),
    "back":   ((2, 6, 7, 3), (0, 1, 0), (-1, 0, 0)),
    "left":   ((0, 4, 6, 2), (-1, 0, 0), (0, -1, 0)),
    "right":  ((1, 3, 7, 5), (1, 0, 0), (0, 1, 0)),
}


def box(s: Step, L, W, H, surface_for=None, curve_for=None, inner_for=None, at=(0, 0, 0)):
    """Faces of an L x W x H box at the origin. surface_for(name, corners) may return a surface
    id for a face; curve_for(a, b, pa, pb) may return a curve id, None for `$`, or ... (default line);
    inner_for(name) may return inner bounds [(loop, orientation)] for a face."""
    pts = [(at[0] + x * L, at[1] + y * W, at[2] + z * H) for z in (0, 1) for y in (0, 1) for x in (0, 1)]
    vs = [s.vertex(p) for p in pts]
    edges = {}

    def edge(a, b):
        k = (min(a, b), max(a, b))
        if k not in edges:
            c = curve_for(k[0], k[1], pts[k[0]], pts[k[1]]) if curve_for else ...
            if c is ...:
                c = s.line(pts[k[0]], pts[k[1]])
            edges[k] = s.edge(vs[k[0]], vs[k[1]], c)
        return edges[k], a < b

    faces = []
    for name, (cs, n, x) in FACES.items():
        loop = s.loop([edge(cs[i], cs[(i + 1) % 4]) for i in range(4)])
        surf = surface_for(name, [pts[c] for c in cs]) if surface_for else None
        if surf is None:
            surf = s.plane(pts[cs[0]], n, x)
        inner = inner_for(name) if inner_for else []
        faces.append(s.face([(loop, True)] + inner, surf))
    return faces
