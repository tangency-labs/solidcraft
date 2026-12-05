"""Exact CPU proof of positive-area contact between two named source facets.

This is not a closed-volume/bond certificate: it does not prove that other
facets or bodies do not cross the patch, or authorize native transport.
"""
from boundary import Unresolved, cross, dot, sub
from optical_facet_provenance import verify_facets


def _side(a, b, p):
    return (b[0]-a[0])*(p[1]-a[1]) - (b[1]-a[1])*(p[0]-a[0])


def _signed_double_area(poly):
    return sum(a[0]*b[1] - a[1]*b[0] for a, b in zip(poly, poly[1:] + poly[:1]))


def _clip(poly, a, b):
    out = []
    for p, q in zip(poly, poly[1:] + poly[:1]):
        sp, sq = _side(a, b, p), _side(a, b, q)
        if sp >= 0:
            out.append(p)
        if (sp < 0 < sq) or (sq < 0 < sp):
            t = sp / (sp - sq)
            out.append(tuple(x + t*(y-x) for x, y in zip(p, q)))
    return out


def prove_authored_patch(source, retained, dielectric_key, opaque_key):
    """Return exact positive doubled area in the dominant 2D projection.

    Caller provides immutable stable keys and independently captured records.
    Exact vertex coincidence across optical/opaque bodies is allowed; merely
    quantized coincidence or one-dimensional edge alignment is not evidence.
    """
    source = tuple(source)
    unchanged = verify_facets(source, retained)
    if dielectric_key not in unchanged or opaque_key not in unchanged:
        raise Unresolved("named authored facet is missing or moved in packing")
    facets = {(t.owner, t.primitive): t for t in source}
    glass, opaque = facets[dielectric_key], facets[opaque_key]
    if glass.owner == opaque.owner or (glass.material, opaque.material) != ("dielectric", "opaque"):
        raise Unresolved("expected distinct dielectric and opaque owners")
    g, m = glass.vertices, opaque.vertices
    gn = cross(sub(g[1], g[0]), sub(g[2], g[0]))
    mn = cross(sub(m[1], m[0]), sub(m[2], m[0]))
    if any(dot(gn, sub(p, g[0])) != 0 for p in m) or dot(gn, mn) >= 0:
        raise Unresolved("facets do not have one exact plane and opposite facing")
    drop = max(range(3), key=lambda k: abs(gn[k]))
    project = lambda vertices: [tuple(p[i] for i in range(3) if i != drop) for p in vertices]
    subject, clip = project(g), project(m)
    if _signed_double_area(clip) < 0:
        clip.reverse()
    for a, b in zip(clip, clip[1:] + clip[:1]):
        subject = _clip(subject, a, b)
    area = abs(_signed_double_area(subject))
    if area == 0:
        raise Unresolved("no positive-area authored contact")
    return area
