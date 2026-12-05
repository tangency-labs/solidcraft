"""Match sampled trim rims by cyclic source ancestry, never by distance.

The caller supplies stable face lineage from the same authorized Boolean
revision. Coordinate proximity only rejects otherwise authorized changes.
The patch may have multiple faces, but this reference admits one simple
rim cycle per side and no ambiguous rotation.
"""
from fractions import Fraction as Q

from boundary import Unresolved
from face_overlay import edges, exact_vec


def cycle(facets, reverse=False, *, budget=256):
    """Facets are (triangle, originating carrier face ID) pairs."""
    incidence={}
    for i,(t,source) in enumerate(facets):
        if i>=budget:
            raise Unresolved('trim facet budget exceeded')
        if type(source) is not int or source<0 or len(t)!=3:
            raise Unresolved('missing sample face authority')
        p=tuple(map(exact_vec,t))
        if len(set(p))!=3:
            raise Unresolved('collapsed trim facet')
        for a,b in edges(p[::-1] if reverse else p):
            if (a,b) in incidence:
                raise Unresolved('duplicate oriented trim edge')
            incidence[a,b]=source
    boundary=[(a,b,f) for (a,b),f in incidence.items() if (b,a) not in incidence]
    if len(boundary)<3:
        raise Unresolved('missing trim rim')
    path={a:(b,f) for a,b,f in boundary}
    if len(path)!=len(boundary) or set(path)!={b for a,b,_ in boundary}:
        raise Unresolved('branch in trim rim')
    out=[]
    root=min(path); p=root
    for _ in range(len(path)):
        if out and p==root:
            raise Unresolved('multiple trim rim cycles')
        k,f=path[p]
        out.append((p,k,f))
        p=k
    if p!=root:
        raise Unresolved('open trim rim')
    return tuple(out)


def align(reference, mate, max_displacement, *, budget=256):
    """Return exact points to substitute in the mate, or refuse.

    The mate's contact triangles are replaced by the reference triangles
    with opposite winding. This mapping alone does not validate shell
    incidence, trim area, or the absence of crossings after substitution.
    """
    try:
        cap=Q(max_displacement)
    except (ValueError,TypeError,OverflowError,ZeroDivisionError) as e:
        raise Unresolved('invalid trim motion bound') from e
    if cap<0 or type(budget) is not int or not 1<=budget<=4096:
        raise Unresolved('invalid trim motion bound')
    p,q=cycle(reference,budget=budget),cycle(mate,reverse=True,budget=budget)
    if len(p)!=len(q):
        raise Unresolved('different sample counts on authorized rims')
    labels=tuple(row[2] for row in p)
    fits=[]
    for i in range(len(q)):
        shifted=q[i:]+q[:i]
        if all(a==edge[2] for a,edge in zip(labels,shifted,strict=True)):
            fits.append(shifted)
            if len(fits)>1:
                raise Unresolved('ambiguous cyclic source authority')
    if not fits:
        raise Unresolved('different cyclic source authority')
    moves={u[0]:v[0] for u,v in zip(fits[0],p,strict=True)}
    if any(sum((x-y)**2 for x,y in zip(a,b))>cap**2 for a,b in moves.items()):
        raise Unresolved('authorized trim motion exceeds bound')
    return moves


def exact_rim_identity(reference, mate, *, budget=256):
    """Certify already-identical oriented trim edges without moving anything.

    This also covers a rim with one repeated CAD face label, where an
    approximate cyclic rotation has no unique authority. The caller must
    still authorize and validate the underlying face pair.
    """
    if type(budget) is not int or not 1<=budget<=4096:
        raise Unresolved('invalid trim facet budget')
    p,q=cycle(reference,budget=budget),cycle(mate,reverse=True,budget=budget)
    if p!=q:
        raise Unresolved('trim edges or ancestry are not exactly identical')
    return {entry[0]:entry[0] for entry in p}
