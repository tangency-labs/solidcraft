"""Independent reference for a supplied pair of retained planar glass facets.

Minimize the optical length through the two planes, then certify the
stationary points are inside those triangles. The derivative gives the local
conversion from source area perpendicular to the last leg to solid angle at
the receiver. This is not a facet-pair search or an occlusion certificate.
"""
from dataclasses import dataclass
import math
import numpy as np


class UnresolvedConnection(ValueError):
    """No unique qualified interior solution for these two facets."""


class CandidateFacetMiss(UnresolvedConnection):
    """The stationary plane path exists but reaches another facet."""
    def __init__(self, coordinates):
        self.barycentric=coordinates
        super().__init__("stationary point is on or outside a candidate triangle")


@dataclass(frozen=True)
class Connection:
    entry: tuple
    exit: tuple
    to_entry: tuple
    in_glass: tuple
    to_source: tuple
    chord_mm: float
    solid_angle_per_mm2: float
    transmission: float


def _vec(x):
    v=np.asarray(x,dtype=float)
    if v.shape!=(3,) or not np.isfinite(v).all():
        raise UnresolvedConnection("invalid 3D vector")
    return v


def _unit(a):
    dist=np.linalg.norm(a)
    if not 1e-8 < dist < 1e7:
        raise UnresolvedConnection("degenerate or out-of-domain leg")
    return a/dist,dist


def _frame(raw):
    a,b,c=map(_vec,raw)
    u,_=_unit(b-a)
    n,_=_unit(np.cross(b-a,c-a))
    v=np.cross(n,u)
    axes=np.stack((u,v),axis=1)
    return a,axes,n,np.stack((axes.T@(b-a),axes.T@(c-a)),axis=1)


def _direction_basis(unit):
    axis=np.zeros(3)
    axis[int(np.argmin(np.abs(unit)))]=1.
    t,_=_unit(np.cross(unit,axis))
    return np.stack((t,np.cross(unit,t)),axis=1)


def _transmission(ci,ct,n_in,n_out):
    rs=(n_in*ci-n_out*ct)/(n_in*ci+n_out*ct)
    rp=(n_out*ci-n_in*ct)/(n_out*ci+n_in*ct)
    return (1.-rs*rs,1.-rp*rp)


def connect(receiver,source,entry_triangle,exit_triangle,ior):
    """A two-interface stationary path for this candidate only.

    The caller still owes complete path visibility, candidate enumeration,
    sampling weights if several solutions exist, and a policy for exact edges.
    """
    if not isinstance(ior,(float,int)) or not 1. <= ior <= 3.:
        raise UnresolvedConnection("invalid glass index")
    a,b=map(_vec,(receiver,source))
    origin,t1,n1,bary1=_frame(entry_triangle)
    other,t2,n2,bary2=_frame(exit_triangle)
    # Work in receiver-local coordinates, never differentiate large world positions.
    origin,other,b=origin-a,other-a,b-a
    if np.dot(-origin,n1)<=1e-8 or np.dot(b-other,n2)<=1e-8:
        raise UnresolvedConnection("endpoints are not outside the ordered interfaces")

    candidates=(origin,t1,n1,other,t2,n2)
    def state(z):
        x=origin+t1@z[:2]
        y=other+t2@z[2:]
        (u,l0),(v,l1),(w,l2)=map(_unit,(x,y-x,b-y))
        k0,k1,k2=((np.eye(3)-np.outer(d,d))/l for d,l in ((u,l0),(v,l1),(w,l2)))
        q=t1.T@(-ior*k1)@t2
        jac=np.block([[t1.T@(k0+ior*k1)@t1,q],
                      [q.T,t2.T@(ior*k1+k2)@t2]])
        gradient=np.concatenate((t1.T@(u-ior*v),t2.T@(ior*v-w)))
        return l0+ior*l1+l2,gradient,jac,(x,y,u,v,w,l1,k0,k2)
    def initial(p,t,n,f):
        den=float(b@n)
        guess=float(p@n)/den if abs(den)>1e-12 else f
        return t.T@(b*float(np.clip(guess,0.,1.))-p)

    z=np.concatenate((initial(*candidates[:3],0.33),initial(*candidates[3:],0.67)))
    for _ in range(32):
        length,grad,jac,data=state(z)
        if np.max(np.abs(grad))<2e-11:
            break
        if not math.isfinite(float(np.linalg.cond(jac))) or np.linalg.cond(jac)>1e9:
            raise UnresolvedConnection("ill-conditioned optical Hessian")
        step=np.linalg.solve(jac,grad)
        # Keep a convex optical-length line search away from zero-length legs.
        for j in range(16):
            proposal=z-step/(2**j)
            try:
                trial,trial_grad,*_=state(proposal)
            except UnresolvedConnection:
                continue
            if (trial <= length-1e-4/2**j*np.dot(grad,step) or
                    (trial <= length+5e-14*length and np.linalg.norm(trial_grad)<0.25*np.linalg.norm(grad))):
                z=proposal
                break
        else:
            raise UnresolvedConnection("unresolved stationary path")
    else:
        raise UnresolvedConnection("optical iteration budget exhausted")
    x,y,u,v,w,chord,k0,k2=data
    coordinates=[]
    for local,matrix in ((z[:2],bary1),(z[2:],bary2)):
        uv=np.linalg.solve(matrix,local)
        coordinates.append((1.-sum(uv),*uv))
    if any(min(row)<=2e-8 for row in coordinates):
        raise CandidateFacetMiss(tuple(coordinates))
    ci,cg,eg,eo=(-u@n1,-v@n1,v@n2,w@n2)
    if min(ci,cg,eg,eo)<=1e-8:
        raise UnresolvedConnection("tangent or reversed transmission")
    # The source area plane is normal to the final leg. Differentiate the
    # stationarity conditions; the derivative of incoming direction at the
    # receiver is then projected onto the local unit sphere.
    rhs=np.vstack((np.zeros((2,2)),t2.T@k2@_direction_basis(w)))
    if np.linalg.cond(jac)>1e9:
        raise UnresolvedConnection("singular optical area conversion")
    deriv=np.linalg.solve(jac,rhs)
    measure=abs(float(np.linalg.det(_direction_basis(u).T@k0@t1@deriv[:2,:])))
    if not 1e-14<measure<1e6:
        raise UnresolvedConnection("unresolved or singular source measure")
    ts,tp=_transmission(ci,cg,1.,ior)
    es,ep=_transmission(eg,eo,ior,1.)
    # Rotate the s/p basis between the planes. At normal incidence the two
    # power coefficients are identical, so an arbitrary shared basis is safe.
    s1=np.cross(v,n1)
    s2=np.cross(v,n2)
    denom=np.linalg.norm(s1)*np.linalg.norm(s2)
    keep=float(np.clip((s1@s2/denom)**2,0.,1.)) if denom>1e-16 else 1.
    power=0.5*(es*(keep*ts+(1.-keep)*tp)+ep*(keep*tp+(1.-keep)*ts))
    return Connection(tuple(x+a),tuple(y+a),tuple(u),tuple(v),tuple(w),chord,measure,power)


def incident_point_weight(connection,normal,sigma,*,reference_mm=1.,spot_axis=None,inner_cos=None,outer_cos=None):
    """Weight per unit source RGB, with Beer and the authored source cone."""
    normal,_=_unit(_vec(normal))
    absorption=_vec(sigma)
    if min(absorption)<0. or not math.isfinite(reference_mm) or reference_mm<=0.:
        raise UnresolvedConnection("invalid extinction or source reference distance")
    spot=1.
    if spot_axis is not None:
        axis,_=_unit(_vec(spot_axis))
        if not (-1. <= outer_cos < inner_cos <= 1.):
            raise UnresolvedConnection("invalid spot cone")
        z=float(np.clip((-np.asarray(connection.to_source)@axis-outer_cos)/(inner_cos-outer_cos),0.,1.))
        spot=z*z*(3.-2.*z)
    cos_i=max(0.,float(normal@connection.to_entry))
    common=cos_i*connection.solid_angle_per_mm2*reference_mm**2*connection.transmission*spot
    return tuple(common*np.exp(-absorption*connection.chord_mm))
