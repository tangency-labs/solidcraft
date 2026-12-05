"""Independent first-through sphere ledger with geometric blocker positions.

Only hard opaque boxes and positive-length box interior intersections enter
this synthetic reference. Check all three *refracted* segments in order instead
of testing a straight source/receiver chord. Reflections outside the sampled
connection and first internal reflections remain separate unresolved
transport branches. No native renderer or actual rotor data is assumed.
"""
from dataclasses import dataclass
from math import exp, expm1, isfinite, sqrt

from optical_finite_curved import add,dot,length,scale,snell,sub,through,unit


@dataclass(frozen=True)
class Box:
    lo:tuple[float,float,float]
    hi:tuple[float,float,float]

    def __post_init__(self):
        if (len(self.lo)!=3 or len(self.hi)!=3 or
            not all(isfinite(a) and isfinite(b) and a<b for a,b in zip(self.lo,self.hi))):
            raise ValueError("invalid bounded opaque box")


@dataclass(frozen=True)
class Path:
    source:tuple[float,float,float]
    enter:tuple[float,float,float]
    exit:tuple[float,float,float]
    receiver:tuple[float,float,float]
    absorption_per_mm:float
    reflect:float
    heat:float
    internal:float
    transmitted:float


@dataclass(frozen=True)
class Result:
    reflection:float
    glass_heat:float
    internal:float
    blocker:float
    detector:float
    stop_stage:int|None

    @property
    def accounted(self):
        return self.reflection+self.glass_heat+self.internal+self.blocker+self.detector


def construct(source,direction,center,radius,ior,absorption,receiver_z):
    # Solve the world-independent quadratic on the retained local line,
    # then compare both refracted crossings and receiver with the older
    # closest-approach algorithm for the independent unmasked power oracle.
    if not (radius>0 and ior>=1 and absorption>=0 and all(map(isfinite,(
        *source,*direction,*center,radius,ior,absorption,receiver_z))) and
        abs(dot(direction,direction)-1)<1e-12):
        raise ValueError("invalid curved-path fixture")
    p=sub(source,center)
    b=dot(p,direction)
    c=dot(p,p)-radius**2
    delta=b*b-c
    if c<=0 or b>=0 or delta<=0:
        raise ValueError("source/path does not strictly enter")
    t=c/(-b+sqrt(delta))
    entered=add(source,scale(direction,t))
    d_in,_,_=snell(direction,unit(sub(entered,center)),1/ior)
    t_inside=-2*dot(d_in,sub(entered,center))
    exited=add(entered,scale(d_in,t_inside))
    d_out,_,_=snell(d_in,scale(unit(sub(exited,center)),-1),ior)
    if d_out[2]<=0:
        raise ValueError("no finite forward detector")
    t_out=(receiver_z-exited[2])/d_out[2]
    if t_out<=0 or t_inside<=0:
        raise ValueError("no positive curved path")
    detected=add(exited,scale(d_out,t_out))
    energy,oracle=through(source,direction,center,radius,ior,absorption,receiver_z)
    if oracle is None or length(sub(detected,oracle))>5e-10*max(1.,radius):
        raise ArithmeticError("independent sphere paths disagree")
    return Path(source,entered,exited,detected,absorption,*energy)


def intersection_distance(start,end,box):
    """First distance to a strictly positive length interior intersection."""
    direction=sub(end,start)
    near,far=0.,1.
    for o,d,a,b in zip(start,direction,box.lo,box.hi,strict=True):
        if d==0.:
            if not a<o<b:
                return None
            continue
        t0,t1=(a-o)/d,(b-o)/d
        near=max(near,min(t0,t1))
        far=min(far,max(t0,t1))
        if far<=near:
            return None
    return near*length(direction)


def visible(path,boxes):
    absorption=path.absorption_per_mm
    if not (isfinite(absorption) and absorption>=0):
        raise ValueError("invalid finite-path absorption")
    boxes=tuple(boxes)
    segments=((path.source,path.enter),(path.enter,path.exit),(path.exit,path.receiver))
    for stage,(start,end) in enumerate(segments):
        hits=(intersection_distance(start,end,b) for b in boxes)
        distances=[x for x in hits if x is not None]
        if not distances:
            continue
        distance=min(distances)
        if stage==0:
            return Result(0.,0.,0.,1.,0.,0)
        if stage==1:
            passed=1-path.reflect
            tau=absorption*distance
            return Result(path.reflect,passed*-expm1(-tau),0.,passed*exp(-tau),0.,1)
        return Result(path.reflect,path.heat,path.internal,path.transmitted,0.,2)
    return Result(path.reflect,path.heat,path.internal,0.,path.transmitted,None)
