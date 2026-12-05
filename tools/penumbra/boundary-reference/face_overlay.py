"""Exact common planar footprint reference; never weld by distance.

Input coordinates are retained binary64 values or exact rational fixture
coordinates. Real CAD equivalence and face provenance belong upstream.
"""
from dataclasses import dataclass
from fractions import Fraction as Q
from itertools import combinations

from boundary import Unresolved


def sub(a, b):
    return tuple(x-y for x, y in zip(a,b))


def cross3(a, b):
    return (a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0])


def dot(a,b):
    return sum(x*y for x,y in zip(a,b))


def side(a,b,p):
    x,y=sub(b,a)
    u,v=sub(p,a)
    return x*v-y*u


def edges(p):
    return zip(p,p[1:]+p[:1])


def area2(p):
    return sum(a[0]*b[1]-a[1]*b[0] for a,b in edges(p))


def dedup(poly):
    ans=[]
    for p in poly:
        if not ans or p!=ans[-1]:
            ans.append(p)
    if len(ans)>1 and ans[0]==ans[-1]:
        ans.pop()
    return tuple(ans)


def clip(a,b):
    """Convex CCW polygon intersection. Degenerate remnants have zero area."""
    for p,q in edges(b):
        a=half(a,p,q)
    return a


def half(poly,p,q):
    out=[]
    for u,v in edges(poly):
        du,dv=side(p,q,u),side(p,q,v)
        if (du<0)!=(dv<0):
            t=du/(du-dv)
            out.append(tuple(x+t*(y-x) for x,y in zip(u,v)))
        if dv>=0:
            out.append(v)
    return dedup(out)


def difference(poly, cutter):
    """Emit disjoint convex cells of a convex polygon outside a triangle."""
    for a,b in edges(cutter):
        rejected=half(poly,b,a)
        if area2(rejected)>0:
            yield rejected
        poly=half(poly,a,b)
        if area2(poly)<=0:
            return


def exact_vec(v):
    if len(v)!=3:
        raise Unresolved('expected three-dimensional vertices')
    try:
        return tuple(Q(x) for x in v)
    except (ValueError,TypeError,OverflowError,ZeroDivisionError) as e:
        raise Unresolved('invalid exact contact coordinate') from e


def chart(triangle):
    if len(triangle)!=3:
        raise Unresolved('expected a support triangle')
    a,b,c=map(exact_vec,triangle)
    n=cross3(sub(b,a),sub(c,a))
    k=max(range(3),key=lambda j: abs(n[j]))
    if not n[k]:
        raise Unresolved('degenerate support triangle')
    i,j=(k+1)%3,(k+2)%3
    return (a,n,k,i,j)


def project(chart_data, triangles, sign, *, require_plane=True):
    a,n,k,i,j=chart_data
    polys=[]
    for tri in triangles:
        if len(tri)!=3:
            raise Unresolved('expected triangle')
        points=tuple(map(exact_vec,tri))
        if require_plane and any(dot(n,sub(p,a)) for p in points):
            raise Unresolved('no exact common support plane')
        p=tuple((v[i],v[j]) for v in points)
        if sign*n[k]*area2(p)<=0:
            raise Unresolved('degenerate or inconsistently oriented contact')
        polys.append(p if area2(p)>0 else p[::-1])
    return tuple(polys)


def normalized(tri):
    i=min(range(3),key=tri.__getitem__)
    return tri[i:]+tri[:i]


def split_cells(cells, vertices=None):
    """Split all common edges consistently, then fan from interior centroids."""
    if vertices is None:
        vertices=sorted({v for p in cells for v in p})
    ans=[]
    for p in cells:
        ctr=tuple(sum(v[i] for v in p)/len(p) for i in range(2))
        for a,b in edges(p):
            k=0 if a[0]!=b[0] else 1
            near,far=sorted((a[k],b[k]))
            cuts=sorted((v for v in vertices if near<=v[k]<=far and not side(a,b,v)),
                        key=lambda v:v[k],reverse=a[k]>b[k])
            if not cuts or cuts[0]!=a or cuts[-1]!=b:
                raise Unresolved('invalid overlay edge split')
            ans.extend(normalized((ctr,u,v)) for u,v in zip(cuts,cuts[1:]))
    if any(area2(t)<=0 for t in ans) or len(set(ans))!=len(ans):
        raise Unresolved('invalid overlay facets')
    return tuple(sorted(ans))


@dataclass(frozen=True)
class Overlay:
    area2: Q
    facets: tuple  # Canonical shared coordinates; reverse winding on second side.


@dataclass(frozen=True)
class Partition:
    common: Overlay
    left_only: tuple
    right_only: tuple


def certify(left, right, budget=64):
    result=partition(left,right,budget=budget,require_identical=True)
    return result.common


def partition(left,right,*,budget=64,cell_budget=4096,require_identical=False):
    left,right=tuple(left),tuple(right)
    if not 0<len(left)<=budget or not 0<len(right)<=budget:
        raise Unresolved('face overlay budget or empty contact')
    c=chart(left[0])
    l,r=project(c,left,1),project(c,right,-1)
    for polys in (l,r):
        if any(area2(clip(a,b))>0 for a,b in combinations(polys,2)):
            raise Unresolved('positive-area self-overlap on a contact side')
    cover_l=[Q(0)]*len(l)
    cover_r=[Q(0)]*len(r)
    cells=[]
    for i,a in enumerate(l):
        for j,b in enumerate(r):
            p=clip(a,b)
            ar=area2(p)
            if ar>0:
                cover_l[i]+=ar
                cover_r[j]+=ar
                cells.append(p)
    if not cells:
        raise Unresolved('no positive-area common contact')
    if len(cells)>cell_budget:
        raise Unresolved('face overlay cell budget')
    equal=cover_l==list(map(area2,l)) and cover_r==list(map(area2,r))
    if require_identical and not equal:
        raise Unresolved('different material contact footprints')
    def remainder(polys, cutters):
        # Canonical cutter order makes the remainder deterministic across
        # input permutations, including internal cuts outside the overlap.
        behind=[]
        for poly in polys:
            rem=[poly]
            for cut in sorted(map(normalized,cutters)):
                refined=[]
                for p in rem:
                    if area2(clip(p,cut))>0:
                        refined.extend(difference(p,cut))
                    else:
                        refined.append(p)
                    if len(refined)+len(behind)>cell_budget:
                        raise Unresolved('face overlay cell budget')
                rem=refined
            behind.extend(rem)
        return behind
    l_rem,r_rem=([],[]) if equal else (remainder(l,r),remainder(r,l))
    if len(cells)+len(l_rem)+len(r_rem)>cell_budget:
        raise Unresolved('face overlay cell budget')
    a,n,k,i,j=c
    def lift(v):
        u,w=v
        p=list(a)
        p[i]=u;p[j]=w
        p[k]=a[k]-(n[i]*(u-a[i])+n[j]*(w-a[j]))/n[k]
        return tuple(p)
    vertices=sorted({v for p in cells+l_rem+r_rem for v in p})
    faces,ls,rs=(split_cells(polys,vertices) for polys in (cells,l_rem,r_rem))
    measured=sum(map(area2,faces))
    if measured!=sum(cover_l) or measured+sum(map(area2,ls))!=sum(map(area2,l)) or (
        measured+sum(map(area2,rs))!=sum(map(area2,r))
    ):
        raise Unresolved('contact triangulation changed area')
    def lift_faces(data, sign):
        return tuple(tuple(map(lift,t if sign*n[k]>0 else t[::-1])) for t in data)
    return Partition(Overlay(measured,lift_faces(faces,1)),lift_faces(ls,1),lift_faces(rs,-1))
