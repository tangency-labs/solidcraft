"""Finite spherical dielectric: emitter-direction MIS + receiver visibility.

Two densities share the same source-area measure: cosine hemisphere and
the analytic solid-angle cone to the sphere. The fit is only the first
through-path. An opaque screen masks the receiver footprint; it does not
rewrite the probability or energy of earlier optical branches.
"""
from dataclasses import dataclass
from math import cos, isfinite, pi, sin, sqrt
from random import Random

from optical_finite_curved import add,cross,dot,length,scale,sub,through,unit


@dataclass(frozen=True)
class Fixture:
    width:float
    height:float
    z_source:float
    center:tuple[float,float,float]
    radius:float
    ior:float
    absorption:float
    z_receiver:float
    aperture_xy:tuple[float,float]
    aperture_radius:float

    def __post_init__(self):
        if not (len(self.center)==3 and len(self.aperture_xy)==2 and all(map(isfinite,(
            *self.center,*self.aperture_xy,self.width,self.height,self.z_source,
            self.radius,self.ior,self.absorption,self.z_receiver,self.aperture_radius))) and
            min(self.width,self.height,self.radius)>0 and 1<=self.ior<=2 and self.absorption>=0 and
            self.aperture_radius>=0 and self.z_source<self.center[2]-self.radius
            and self.z_receiver>self.center[2]+self.radius
        ):
            raise ValueError("invalid bounded finite receiver fixture")

    def source(self,u,v):
        return self.width*(u-.5),self.height*(v-.5),self.z_source

    def received(self,p):
        if p is None or self.aperture_radius<=0:
            return False
        return sum((p[i]-self.aperture_xy[i])**2 for i in range(2))<self.aperture_radius**2


def _cone(f,source):
    delta=sub(f.center,source)
    ax=unit(delta)
    sf=(f.radius/length(delta))**2
    span=sf/(1+sqrt(1-sf))
    tangent=unit(cross(ax,(1,0,0)))
    return ax,span,tangent,cross(ax,tangent)


def _cone_direction(cone,u,v):
    a,span,t,b=cone
    c=1-u*span
    s=sqrt((1-c)*(1+c))
    phi=2*pi*v
    return unit(add(scale(a,c),add(scale(t,s*cos(phi)),scale(b,s*sin(phi)))))


def _cone_pdf(cone,d):
    a,span,*_=cone
    # 1-dot(a,d) in direction space loses significance at small angles.
    # For unit directions this exact equivalent uses their component delta.
    gap=.5*dot(sub(a,d),sub(a,d))
    return 1/(2*pi*span) if gap<span else 0.


def _cosine_direction(u,v):
    s=sqrt(u)
    phi=2*pi*v
    return s*cos(phi),s*sin(phi),sqrt(1-u)


@dataclass
class ReceiverPower:
    intercepted:float=0.
    reflected:float=0.
    absorbed:float=0.
    internal:float=0.
    blocked:float=0.
    received:float=0.
    escaped:float=0.

    def accumulate(self,f,origin,d,weight):
        values,p=through(origin,d,f.center,f.radius,f.ior,f.absorption,f.z_receiver)
        refl,heat,internal,sent=(weight*x for x in values)
        self.intercepted+=weight
        self.reflected+=refl
        self.absorbed+=heat
        self.internal+=internal
        if p is None:
            self.escaped+=sent
        elif f.received(p):
            self.received+=sent
        else:
            self.blocked+=sent


def one_sample_mis(f,count,seed,cone_probability):
    if type(count) is not int or count<=0 or not 0<=cone_probability<=1:
        raise ValueError("invalid sampling configuration")
    random=Random(seed)
    out=ReceiverPower()
    for _ in range(count):
        source=f.source(random.random(),random.random())
        cone=_cone(f,source)
        uv=random.random(),random.random()
        targeted=random.random()<cone_probability
        d=_cone_direction(cone,*uv) if targeted else _cosine_direction(*uv)
        qc=_cone_pdf(cone,d)
        if qc<=0:
            if targeted:
                raise ArithmeticError("targeted sample lost its own support")
            continue
        qh=d[2]/pi
        q=cone_probability*qc+(1-cone_probability)*qh
        if not (qh>0 and q>0):
            raise ArithmeticError("invalid common directional support")
        out.accumulate(f,source,d,qh/(q*count))
    return out


def cone_grid(f,source_steps,angle_steps):
    """Deterministic independent normalization with no mixture proposal."""
    if min(source_steps,angle_steps)<1:
        raise ValueError("invalid reference budget")
    count=source_steps**2*angle_steps**2
    out=ReceiverPower()
    for i in range(source_steps):
        for j in range(source_steps):
            source=f.source((i+.5)/source_steps,(j+.5)/source_steps)
            cone=_cone(f,source)
            for u in range(angle_steps):
                for v in range(angle_steps):
                    d=_cone_direction(cone,(u+.5)/angle_steps,(v+.5)/angle_steps)
                    out.accumulate(f,source,d,2*cone[1]*d[2]/count)
    return out
