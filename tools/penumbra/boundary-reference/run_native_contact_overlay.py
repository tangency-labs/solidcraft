"""Shared mesh proof on a native SolidCraft synthetic Boolean cut.

Run box_partition_engine --mesh into a JSON file and pass it here. Exact
analytic fixture supports, not nearest-face matching, authorize contacts.
"""
from collections import Counter, defaultdict
from fractions import Fraction as Q
import json
import sys

from boundary import Ray, Triangle, Unresolved, classify, f32, intersection
from face_overlay import chart, cross3, dot, edges, partition, sub

# Known plane and expected common area for this authored fixture (mm, mm²).
SUPPORTS={(0,Q(1)):1,(1,Q(1,2)):1,(1,Q(3,2)):1,(2,Q(1,2)):1,(2,Q(3,2)):1}


def groups(mesh):
    out=defaultdict(list)
    pts=[tuple(map(Q,p)) for p in mesh['xyz']]
    for ids,f in zip(mesh['triangles'],mesh['triangle_faces'],strict=True):
        out[f].append(tuple(pts[i] for i in ids))
    return out


def on_support(ts,key):
    k,h=key
    return all(v[k]==h for t in ts for v in t)


def stitch(ts, vertices):
    """Split every shell edge at shared exact boundary breakpoints."""
    for t,bond in ts:
        ctr=tuple(sum(v[i] for v in t)/3 for i in range(3))
        for a,b in edges(t):
            d=sub(b,a)
            k=max(range(3),key=lambda j:abs(d[j]))
            lo,hi=sorted((a[k],b[k]))
            cuts=sorted((p for p in vertices if lo<=p[k]<=hi and not any(cross3(sub(p,a),d))),
                        key=lambda p:p[k],reverse=a[k]>b[k])
            assert cuts[0]==a and cuts[-1]==b
            for u,v in zip(cuts,cuts[1:]):
                yield (ctr,u,v),bond


def closed_and_volume(mesh):
    edge=Counter(e for t,_ in mesh for e in edges(t))
    assert all(n==1 and edge[b,a]==1 for (a,b),n in edge.items())
    assert all(any(cross3(sub(b,a),sub(c,a))) for (a,b,c),_ in mesh)
    return sum(dot(a,cross3(b,c)) for (a,b,c),_ in mesh)/6


def verify(data):
    l,r=groups(data['glass']),groups(data['opaque'])
    assert data['trim_rim_edges']==4
    gl,me=[],[]
    lineage={tuple(row) for row in data['carrier_derived_faces']}
    assert len(lineage)==len(data['carrier_derived_faces'])==len(SUPPORTS)
    for bond,(key,area) in enumerate(SUPPORTS.items(),1):
        ids=[[id for id,ts in g.items() if on_support(ts,key)] for g in (l,r)]
        assert all(len(q)==1 for q in ids)
        (a,), (b,) = ids
        assert (a,b) in lineage
        lf,rf=l.pop(a),r.pop(b)
        s=partition(lf,rf)
        _,_,axis,_,_=chart(lf[0])
        assert axis==key[0] and s.common.area2==2*area
        assert not s.left_only and bool(s.right_only)==(axis!=0)
        gl.extend((t,bond) for t in s.common.facets)
        me.extend((t[::-1],bond) for t in s.common.facets)
        gl.extend((t,None) for t in s.left_only)
        me.extend((t,None) for t in s.right_only)
    for target,g in ((gl,l),(me,r)):
        target.extend((t,None) for ts in g.values() for t in ts)
    vertices={p for t,_ in gl+me for p in t}
    gl=tuple(stitch(gl,vertices))
    me=tuple(stitch(me,vertices))
    assert [closed_and_volume(m) for m in (gl,me)]==[7,2]
    packed=lambda mesh:tuple((tuple(tuple(Q(f32(float(v))) for v in p) for p in t),b)
                              for t,b in mesh)
    gl,me=packed(gl),packed(me)
    vols=[closed_and_volume(m) for m in (gl,me)]
    assert max(abs(x-y) for x,y in zip(vols,(7,2)))<Q(1,10**6)
    maps=[{(b,tuple(sorted(t))) for t,b in m if b is not None} for m in (gl,me)]
    assert maps[0]==maps[1] and len(maps[0])>5
    triangle_set=tuple(Triangle(i,owner,kind,t,b) for i,(owner,kind,t,b) in enumerate(
        (owner,kind,t,b) for owner,kind,m in ((1,'dielectric',gl),(2,'opaque',me)) for t,b in m))
    owner_pair=frozenset({(1,'dielectric'),(2,'opaque')})
    certificates=frozenset((i,owner_pair) for i in range(1,len(SUPPORTS)+1))
    # Test previous-bounce ownership by shooting short normal rays from
    # inside glass toward interior points of every common packed facet.
    gb=[t for t in triangle_set if t.owner==1 and t.bonded_support]
    for g in gb:
        a,b,c=g.vertices
        n=cross3(sub(b,a),sub(c,a))
        k=max(range(3),key=lambda j:abs(n[j]))
        d=tuple(Q(1 if n[k]>0 else -1) if i==k else Q(0) for i in range(3))
        aim=tuple(sum(v[i] for v in g.vertices)/3 for i in range(3))
        ray=Ray(tuple(p-v/16 for p,v in zip(aim,d)),d)
        hits=[intersection(ray,t) for t in triangle_set]
        for order in (hits,hits[::-1]):
            ev=classify(ray,order,occupied=1,certified_bonds=certificates)
            assert ev.kind=='bonded-reflection' and ev.point==aim
        try:
            classify(ray,hits,occupied=1)
        except Unresolved:
            pass
        else:
            raise AssertionError('missing authority must not resolve coincident materials')
    exposed = []
    for axis in (1,2):
        for sign in (-1,1):
            o=[Q(11,4),Q(7,8),Q(9,8)]
            o[axis]=Q(1)+sign
            d=[Q(0)]*3
            d[axis]=Q(-sign)
            exposed.append((Ray(tuple(o),tuple(d)),0,'opaque-reflection'))
    exposed.append((Ray((Q(1,8),Q(1,3),Q(1,7)),(Q(-1),Q(0),Q(0))),1,'glass-exit'))
    for ray,inside,expected in exposed:
        ev=classify(ray,[intersection(ray,t) for t in triangle_set],occupied=inside,
                    certified_bonds=certificates)
        assert ev.kind==expected and all(h.triangle.bonded_support is None for h in ev.hits)
    return dict(authoritative_supports=len(SUPPORTS),glass_triangles=len(gl),opaque_triangles=len(me),
                paired_f32_facets=len(maps[0]),closed_shells=2,volumes_mm3=list(map(float,vols)),
                verified_boundary_replays=2*len(gb),refused_without_certificate=len(gb),exposed_controls=len(exposed))


if __name__=='__main__':
    with open(sys.argv[1]) as f:
        print(json.dumps(verify(json.load(f)),indent=2))
