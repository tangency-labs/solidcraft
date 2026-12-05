"""Isotropic GGX single-scatter conductor reference (no multiple scattering).

The NDF sampler emits null events below the horizon. Do not retry until
above the surface or clamp individual weights: either changes expectation.
Coordinates use a geometric normal along +Z and both directions face out.
"""
from math import cos, isfinite, pi, sin, sqrt

from conductor_in_glass import interface


def dot(a,b):
    return sum(x*y for x,y in zip(a,b,strict=True))


def _validate(v, alpha):
    if not (0 < alpha <= 1 and len(v)==3 and all(map(isfinite,v)) and
            v[2]>0 and abs(dot(v,v)-1)<1e-10):
        raise ValueError("expected unit upper-hemisphere direction and alpha in (0,1]")


def _terms(v,l,alpha):
    s=[x+y for x,y in zip(v,l,strict=True)]
    scale=sqrt(dot(s,s))
    h=tuple(x/scale for x in s)
    vh=dot(v,h)
    a2=alpha*alpha
    # sin²+h.z²*alpha² avoids cancellation at small alpha.
    denom=h[0]*h[0]+h[1]*h[1]+h[2]*h[2]*a2
    d=a2/(pi*denom**2)
    def g1(mu):
        return 2*mu/(mu+sqrt(mu*mu+a2*(1-mu*mu)))
    return h[2],vh,d,g1(v[2])*g1(l[2])


def evaluate(v,l,alpha,n_incident,n,k):
    _validate(v,alpha)
    _validate(l,alpha)
    hz,vh,d,g=_terms(v,l,alpha)
    f=interface(n_incident,n,k, min(1.0,vh)).reflected
    return d*g*f/(4*v[2]*l[2]),d*hz/(4*vh)


def sample(v,alpha,n_incident,n,k,u,w):
    _validate(v,alpha)
    # Reject invalid optical data even if the rough sample is a null event.
    interface(n_incident,n,k,1)
    if not (0 <= u < 1 and 0 <= w < 1):
        raise ValueError("invalid sample coordinate")
    a=alpha*sqrt(u)
    b=sqrt(1-u)
    norm=sqrt(a*a+b*b)
    h=(a*cos(2*pi*w)/norm,a*sin(2*pi*w)/norm,b/norm)
    vh=dot(v,h)
    if vh <= 0:
        return None
    l=tuple(2*vh*x-y for x,y in zip(h,v,strict=True))
    if l[2] <= 0:
        return None
    bsdf,pdf=evaluate(v,l,alpha,n_incident,n,k)
    return l,pdf,bsdf*l[2]/pdf
