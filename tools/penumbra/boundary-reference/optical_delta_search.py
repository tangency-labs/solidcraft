"""Bounded candidate discovery and complete three-leg visibility checks.

This diagnostic can certify individual solutions but deliberately cannot
assert that it enumerated *all* valid paths through a curved piece. Receiver
and source are exterior free points. A production surface receiver would
supply an independently owned previous hit instead of guessing its origin.
"""
from collections import OrderedDict,defaultdict,deque
from dataclasses import dataclass
from fractions import Fraction as Q
from itertools import islice
import numpy as np

from boundary import Ray,Triangle,Unresolved,cross,dot,qvec,sub
from continuation import Continuation
from optical_delta_connection import CandidateFacetMiss,Connection,UnresolvedConnection,connect
from optical_finite_curved import snell

@dataclass(frozen=True)
class VerifiedConnection:
    revision:str
    entry:Triangle
    exit:Triangle
    optics:Connection
    exact_entry:tuple
    exact_exit:tuple

@dataclass(frozen=True)
class SearchResult:
    connections:tuple
    attempts:int
    seeds:int
    budget_exhausted:bool


def _key(t):
    # Canonical cyclic orientation: stable under BVH permutation but does
    # not let reversed normals alias the authored orientation.
    v=t.vertices
    return min(v,v[1:]+v[:1],v[2:]+v[:2])


def _project(point,facet):
    a,b,c=facet.vertices
    n=cross(sub(b,a),sub(c,a))
    pivot=max(range(3),key=lambda i:abs(n[i]))
    q=list(qvec(point))
    q[pivot]=a[pivot]
    q[pivot]-=dot(sub(q,a),n)/n[pivot]
    return tuple(q)


def _endpoint(layout,ray,facet,kind,continuation=None):
    e=layout.first_event(ray,end=Q(1048577,1048576),continuation=continuation).event
    if (e is None or e.kind!=kind or len(e.hits)!=1 or
            e.hits[0].triangle!=facet or e.hits[0].t!=1 or min(e.hits[0].barycentric)<=0):
        raise Unresolved("the nominated facet is not the unique endpoint")
    return e


def verify_visibility(layout,receiver,source,entry,exit,optics):
    """Project onto exact supporting planes, then check full-BVH visibility.

    Fraction projection does not find the optical solution (that remains
    the independent converged reference). It disambiguates the endpoint
    ownership of its represented three optical segments without an epsilon
    ray offset or continuation inferred from an arbitrary GPU face hint.
    """
    if (entry.owner!=exit.owner or entry.primitive==exit.primitive or
            entry.material!="dielectric" or exit.material!="dielectric"):
        raise Unresolved("a two-interface path must occupy one closed dielectric")
    x,y=_project(optics.entry,entry),_project(optics.exit,exit)
    a,b=qvec(receiver),qvec(source)
    shifts=[abs(float(p)-v) for exact,approx in ((x,optics.entry),(y,optics.exit))
            for p,v in zip(exact,approx,strict=True)]
    if max(shifts)>1e-8:
        raise Unresolved("the fitted optical endpoints left their supporting planes")
    ray=Ray(a,sub(x,a))
    first=_endpoint(layout,ray,entry,"glass-entry")
    interior=Continuation.from_hit(ray,first,sub(y,x),"transmit",layout.revision)
    second=_endpoint(layout,interior.ray,exit,"glass-exit",interior)
    onward=Continuation.from_hit(interior.ray,second,sub(b,y),"transmit",layout.revision)
    if layout.finite_visibility(onward.ray,end=1,continuation=onward).state!="clear":
        raise Unresolved("an intervening surface hides the finite source")
    return VerifiedConnection(layout.revision,entry,exit,optics,x,y)


class OpticalFacetIndex:
    def __init__(self,layout,owner):
        self.revision=layout.revision
        self.owner=owner
        self.faces=tuple(sorted(layout.owned_triangles(owner),key=_key))
        if not self.faces or any(t.material!="dielectric" for t in self.faces):
            raise Unresolved("candidate occurrence is not one glass shell")
        self._light_scouts=OrderedDict()
        edge_map=defaultdict(list)
        for t in self.faces:
            for local in range(3):
                x,y=t.vertices[(local+1)%3],t.vertices[(local+2)%3]
                edge_map[tuple(sorted((x,y)))].append((t,local,x,y))
        adj={}
        for pair in edge_map.values():
            if len(pair)!=2:
                raise Unresolved("candidate shell does not have paired facet edges")
            (a,i,x,y),(b,j,u,v)=pair
            if (x,y)!=(v,u):
                raise Unresolved("two adjacent candidate faces disagree on winding")
            adj[a.primitive,i]=b
            adj[b.primitive,j]=a
        self.neighbor=adj

    def _facet_targets(self,directions):
        indices=np.linspace(0,len(self.faces)-1,num=min(len(self.faces),directions),dtype=int)
        return tuple(tuple(sum(row)/3 for row in zip(*self.faces[i].vertices,strict=True))
                     for i in indices)

    def _targets(self,opposite,directions):
        return (opposite,*self._facet_targets(directions))

    def seeds(self,layout,origin,opposite,directions):
        # Direct ray first; fallback aims at a bounded stable sampling of
        # real facet centroids. These rays nominate faces only: no direct
        # segment approximation or attenuation enters the accepted result.
        visible={}
        for target in self._targets(opposite,directions):
            if tuple(origin)==tuple(target):
                continue
            try:
                hit=layout.first_event(Ray(origin,sub(target,origin))).event
            except Unresolved:
                continue
            if (hit is not None and hit.kind=="glass-entry" and hit.medium_if_transmitted==self.owner
                    and len(hit.hits)==1):
                t=hit.hits[0].triangle
                visible.setdefault(t.primitive,t)
        return tuple(visible.values())

    def _batched_legs(self,origin,ior,targets):
        # A cheap non-authoritative proposal from one owner's facets. The
        # exact full-BVH verifier below still rejects blockers, wrong turns,
        # missing ownership and ties. No float tolerance here admits a path.
        faces=np.asarray([t.vertices for t in self.faces],dtype=float)
        start=faces[:,0,:]
        e1,e2=faces[:,1,:]-start,faces[:,2,:]-start
        normals=np.cross(e1,e2)
        normals/=np.linalg.norm(normals,axis=1)[:,None]

        def nearest(origins,rays,excluded=None):
            p=np.cross(rays[:,None,:],e2[None,:,:])
            det=np.einsum("mni,ni->mn",p,e1)
            valid=np.abs(det)>1e-13
            inverse=np.divide(1.,det,out=np.zeros_like(det),where=valid)
            rel=origins[:,None,:]-start[None,:,:]
            u=np.einsum("mni,mni->mn",rel,p)*inverse
            q=np.cross(rel,e1[None,:,:])
            v=np.einsum("mi,mni->mn",rays,q)*inverse
            t=np.einsum("ni,mni->mn",e2,q)*inverse
            valid&=(u>=0.)&(v>=0.)&(u+v<=1.)&(t>1e-8)
            if excluded is not None:
                valid[np.arange(len(rays)),excluded]=False
            distance=np.where(valid,t,np.inf)
            slot=np.argmin(distance,axis=1)
            travel=distance[np.arange(len(rays)),slot]
            return slot,travel,np.isfinite(travel)

        def refract(ray,normal,eta):
            incidence=-np.einsum("mi,mi->m",ray,normal)
            discriminant=1.-eta**2*(1.-incidence**2)
            inside=eta*ray+(eta*incidence-np.sqrt(np.maximum(0.,discriminant)))[:,None]*normal
            return inside,(incidence>0.)&(discriminant>0.)

        target=np.asarray(targets,dtype=float)
        origin=np.asarray(origin,dtype=float)
        for i in range(0,len(target),64):
            d=target[i:i+64]-origin
            lengths=np.linalg.norm(d,axis=1)
            d=np.divide(d,lengths[:,None],out=np.zeros_like(d),where=lengths[:,None]>0.)
            o=np.broadcast_to(origin,d.shape)
            first,t,live=nearest(o,d)
            first,t,d=first[live],t[live],d[live]
            if not len(first):
                continue
            x=origin+t[:,None]*d
            bent,live=refract(d,normals[first],1./ior)
            first,x,bent=first[live],x[live],bent[live]
            if not len(first):
                continue
            second,t,live=nearest(x,bent,first)
            first,second,x,bent,t=first[live],second[live],x[live],bent[live],t[live]
            if not len(first):
                continue
            y=x+t[:,None]*bent
            outward,live=refract(bent,-normals[second],ior)
            yield first[live],second[live],y[live],outward[live]

    def _batched_scouts(self,origin,opposite,ior,directions,*,reuse_light=False):
        if not 1<=directions<=8192:
            raise ValueError("invalid optical scout budget")
        endpoint=np.asarray(opposite,dtype=float)
        if reuse_light:
            # One request-specific straight ray plus reusable geometric
            # scouts. Never cache miss scores or an accepted connection:
            # both depend on the exact receiver and its visibility.
            key=qvec(origin),float(ior),directions
            if key not in self._light_scouts:
                self._light_scouts[key]=tuple(self._batched_legs(origin,ior,self._facet_targets(directions)))
                if len(self._light_scouts)>8:
                    self._light_scouts.popitem(last=False)
            self._light_scouts.move_to_end(key)
            batches=(*self._batched_legs(origin,ior,(opposite,)),*self._light_scouts[key])
        else:
            batches=self._batched_legs(origin,ior,self._targets(opposite,directions))
        scored={}
        for first,second,exits,outward in batches:
            delta=endpoint-exits
            depth=np.einsum("mi,mi->m",delta,outward)
            dist=np.linalg.norm(delta-depth[:,None]*outward,axis=1)
            live=depth>0.
            for a,b,miss in zip(first[live],second[live],dist[live],strict=True):
                key=int(a),int(b)
                if key not in scored or miss<scored[key][0]:
                    scored[key]=(float(miss),self.faces[a],self.faces[b])
        return tuple(sorted(scored.values(),key=lambda row:(row[0],_key(row[1]),_key(row[2]))))

    def transported_seeds(self,layout,origin,opposite,ior,directions,*,reuse_light=False):
        """Shoot refracted scout rays and rank the facet pairs by miss
        distance to the true opposite endpoint. These are only seeds."""
        if len(self.faces)>256:
            return self._batched_scouts(origin,opposite,ior,directions,reuse_light=reuse_light)
        scored={}
        endpoint=np.asarray(opposite,dtype=float)
        for target in self._targets(opposite,directions):
            if tuple(origin)==tuple(target):
                continue
            ray=Ray(origin,sub(target,origin))
            try:
                first=layout.first_event(ray).event
                if (first is None or first.kind!="glass-entry" or len(first.hits)!=1
                        or first.medium_if_transmitted!=self.owner):
                    continue
                into=np.asarray(ray.direction,dtype=float)
                into/=np.linalg.norm(into)
                n=np.asarray(first.hits[0].normal,dtype=float)
                entered,*_=snell(into,n/np.linalg.norm(n),1./ior)
                inside=Continuation.from_hit(ray,first,entered,"transmit",layout.revision)
                second=layout.first_event(inside.ray,continuation=inside).event
                if (second is None or second.kind!="glass-exit" or len(second.hits)!=1
                        or second.medium_before!=self.owner):
                    continue
                n=np.asarray(second.hits[0].normal,dtype=float)
                outward,*_=snell(entered,-n/np.linalg.norm(n),ior)
                outward=np.asarray(outward,dtype=float)
                delta=endpoint-np.asarray(second.point,dtype=float)
                t=float(delta@outward)
                if t<=0.:
                    continue
                miss=float(np.linalg.norm(delta-t*outward))
                x,y=first.hits[0].triangle,second.hits[0].triangle
                key=x.primitive,y.primitive
                if key not in scored or miss<scored[key][0]:
                    scored[key]=(miss,x,y)
            except ValueError:
                continue
        return tuple(sorted(scored.values(),key=lambda row:(row[0],_key(row[1]),_key(row[2]))))


def discover(layout,index,receiver,source,ior,*,max_pairs=220,directions=32,maximum=1,scouts=None):
    if index.revision!=layout.revision:
        raise Unresolved("stale facet adjacency")
    if scouts is None:
        scouts=directions
    if not 1<=max_pairs<=4096 or not 1<=directions<=256 or not 1<=maximum<=8 or not 1<=scouts<=8192:
        raise ValueError("invalid optical search budget")
    a,b=qvec(receiver),qvec(source)
    entries=index.seeds(layout,a,b,directions)
    exits=index.seeds(layout,b,a,directions)
    # Interleave the two independent seed rankings. Only actual geometry
    # moves between attempts, nothing falls back to guessed visibility.
    def ordered_pairs():
        for d in range(len(entries)+len(exits)-1):
            pairs=((i,d-i) for i in range(max(0,d-len(exits)+1),min(d+1,len(entries))))
            yield from sorted(pairs,key=lambda ij:(max(ij),ij))
    straight=[(entries[x],exits[y]) for x,y in islice(ordered_pairs(),max_pairs)]
    forward=index.transported_seeds(layout,a,b,ior,directions)
    # For offline qualification callers may explicitly enlarge the light
    # scouts independently of the direct-ray pair budget.
    reverse=index.transported_seeds(layout,b,a,ior,scouts,reuse_light=True)
    both=(*forward,*((miss,y,x) for miss,x,y in reverse))
    ranked=sorted(both,key=lambda row:(row[0],_key(row[1]),_key(row[2])))
    roots=deque([*((x,y) for _,x,y in ranked),*straight])
    seed_count=len(roots)
    queue=deque()
    seen=set()
    found=[]
    attempts=0
    while attempts<max_pairs and (queue or roots):
        if not queue or attempts%4==0 and roots:
            queue.appendleft(roots.popleft())
        x,y=queue.popleft()
        key=x.primitive,y.primitive
        if key in seen or x==y:
            continue
        seen.add(key)
        attempts+=1
        try:
            path=connect(a,b,x.vertices,y.vertices,ior)
            found.append(verify_visibility(layout,a,b,x,y,path))
            if len(found)==maximum:
                break
        except CandidateFacetMiss as refit:
            for k,face in enumerate((x,y)):
                for j,weight in sorted(enumerate(refit.barycentric[k]),key=lambda row:row[1]):
                    if weight>2e-8:
                        break
                    next=index.neighbor[face.primitive,j]
                    queue.appendleft((next,y) if k==0 else (x,next))
        except (Unresolved,UnresolvedConnection):
            continue
    return SearchResult(tuple(found),attempts,seed_count,attempts==max_pairs and bool(queue or roots))
