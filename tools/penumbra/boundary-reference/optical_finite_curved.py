"""Finite Lambertian rectangle to a curved dielectric sphere and plane.

Single through-path only. Energy at first internal reflection is a recorded
unresolved branch, not added to the receiver, discarded silently, or counted
as the final full caustic. External media are air; the spherical geometry
preserves the incidence plane for its two Fresnel events.
"""
from dataclasses import dataclass
from math import cos, exp, expm1, isfinite, pi, sin, sqrt


def dot(a,b):
    return sum(x*y for x,y in zip(a,b,strict=True))


def add(a,b):
    return tuple(x+y for x,y in zip(a,b,strict=True))


def scale(a,t):
    return tuple(x*t for x in a)


def sub(a,b):
    return add(a,scale(b,-1))


def length(v):
    return sqrt(dot(v,v))


def unit(v):
    return scale(v,1/length(v))


def cross(a,b):
    return a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]


def snell(d,n,eta):
    # n points toward the incident medium.
    c=-dot(d,n)
    rad=1-eta*eta*(1-c*c)
    if c<=0 or rad<=0:
        raise ValueError("unqualified incidence or critical-angle event")
    return unit(add(scale(d,eta),scale(n,eta*c-sqrt(rad)))),c,sqrt(rad)


def through(origin,d,center,radius,ior,absorption,receiver_z):
    # Closest approach solves the line/sphere encounter without subtracting
    # large world-coordinate squares. The certified caller emits inward.
    local=sub(origin,center)
    advance=-dot(local,d)
    closest=add(local,scale(d,advance))
    rad=radius*radius-dot(closest,closest)
    if rad<=0:
        raise ValueError("no strict sphere entry")
    entry_t=advance-sqrt(rad)
    if entry_t<=0:
        raise ValueError("source is not outside the incident boundary")
    entry=add(local,scale(d,entry_t))
    entered,ci,cg=snell(d,unit(entry),1/ior)
    # From a point on a sphere, the other positive root follows from
    # factoring the zero root. No transport offset or guessed chord.
    chord=-2*dot(entry,entered)
    far=add(entry,scale(entered,chord))
    outgoing,gl_cos,air_cos=snell(entered,scale(unit(far),-1),ior)
    if abs(gl_cos-cg)>2e-10 or abs(air_cos-ci)>2e-10:
        raise ArithmeticError("symmetric sphere angle check")
    rs=((ci-ior*cg)/(ci+ior*cg))**2
    rp=((ior*ci-cg)/(ior*ci+cg))**2
    ts,tp=1-rs,1-rp
    beer=exp(-absorption*chord)
    before=(rs+rp)*0.5
    heat=(ts+tp)*0.5*-expm1(-absorption*chord)
    internal=(ts*rs+tp*rp)*0.5*beer
    transmitted=(ts*ts+tp*tp)*0.5*beer
    exit_point=add(far,center)
    if outgoing[2]<=0:
        return (before,heat,internal,transmitted),None
    t=(receiver_z-exit_point[2])/outgoing[2]
    return (before,heat,internal,transmitted),add(exit_point,scale(outgoing,t)) if t>0 else None


@dataclass(frozen=True)
class Ledger:
    incoming:float
    incident_reference:float
    reflected_entry:float
    glass_heat:float
    internal_reflection:float
    receiver:float
    past_receiver_or_escaped:float
    receiver_centroid:tuple[float,float]|None


def finite_rectangle(width,height,z_source,center,radius,ior,absorption,z_receiver,*,source_steps=5,angular_steps=24):
    vals=(width,height,z_source,*center,radius,ior,absorption,z_receiver)
    if len(center)!=3 or not all(isfinite(x) for x in vals) or (
        width<=0 or height<=0 or radius<=0 or not 1<=ior<=2 or absorption<0 or
        z_source>=center[2]-radius or z_receiver<=center[2]+radius or
        type(source_steps) is not int or not 1<=source_steps<=32 or
        type(angular_steps) is not int or not 2<=angular_steps<=128
    ):
        raise ValueError("invalid optical fixture")
    incoming=oracle=reflected=heat=internal=receiver=escaped=moment_x=moment_y=0.0
    angular_count=angular_steps**2
    for i in range(source_steps):
        for j in range(source_steps):
            source=(width*((i+.5)/source_steps-.5),height*((j+.5)/source_steps-.5),z_source)
            delta=sub(center,source)
            distance=length(delta)
            axis=unit(delta)
            side=unit(cross(axis,(1,0,0)))
            up=cross(axis,side)
            s2=(radius/distance)**2
            c_min=sqrt(1-s2)
            # Stable 1-c_min, which determines the cone's solid angle.
            span=s2/(1+c_min)
            oracle+=axis[2]*s2/source_steps**2
            for u in range(angular_steps):
                c=1-(u+.5)/angular_steps*span
                st=sqrt((1-c)*(1+c))
                for v in range(angular_steps):
                    phi=(v+.5)/angular_steps*2*pi
                    d=unit(add(scale(axis,c),add(scale(side,st*cos(phi)),scale(up,st*sin(phi)))))
                    if d[2]<=0:
                        raise ArithmeticError("cone not wholly in the illuminating hemisphere")
                    incoming_power=d[2]*2*span/(source_steps**2*angular_count)
                    power,hit=through(source,d,center,radius,ior,absorption,z_receiver)
                    incoming+=incoming_power
                    a,b,r,out=(x*incoming_power for x in power)
                    reflected+=a
                    heat+=b
                    internal+=r
                    if hit is None:
                        escaped+=out
                    else:
                        receiver+=out
                        moment_x+=out*hit[0]
                        moment_y+=out*hit[1]
    return Ledger(incoming,oracle,reflected,heat,internal,receiver,escaped,
                  (moment_x/receiver,moment_y/receiver) if receiver else None)
