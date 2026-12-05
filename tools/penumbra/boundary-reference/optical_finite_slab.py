"""Single-through-path radiometric reference, rectangular light and glass slab.

Emitter and receiver are parallel, both in air. The receiver is a point.
No direct air path, internal reflections, occluders, or curved focusing are
included: this checks finite refracted connections, not general caustics.
"""
from math import atan, cos, exp, hypot, isfinite, pi, sin, sqrt


def _validate(air, thickness, ior, sigma):
    if not (all(map(isfinite, (air, thickness, ior, sigma))) and
            0 < air <= 1e6 and 0 <= thickness <= 1e6 and 1 <= ior <= 5 and 0 <= sigma <= 1e6):
        raise ValueError("invalid slab geometry or material")


def _angles(s, ior):
    return sqrt((1-s)*(1+s)), sqrt((1-s/ior)*(1+s/ior))


def _rho_derivative(s, air, thickness, ior):
    # Derivative of lateral travel with respect to the air angle in radians.
    c, cg = _angles(s, ior)
    return air/(c*c) + thickness*c/(ior*cg**3)


def _radius(s, air, thickness, ior):
    c, cg = _angles(s, ior)
    return s*(air/c + thickness/(ior*cg))


def _power(s, c, cg, ior, thickness, sigma):
    # Two independent polarization channels traverse the same slab.
    # Average the square of transmission, not the square of its average.
    ts = 4*ior*c*cg/(c + ior*cg)**2
    tp = 4*ior*c*cg/(ior*c + cg)**2
    return (ts*ts+tp*tp)*0.5*exp(-sigma*thickness/cg) if thickness else 1.0


def solve_sine(rho, air, thickness, ior):
    """Bracket monotone Snell translation, avoiding grazing singularity."""
    if not (isfinite(rho) and 0 <= rho <= 1e6):
        raise ValueError("invalid emitter distance")
    _validate(air, thickness, ior, 0)
    if not rho:
        return 0.0
    hi = rho/hypot(air,rho)
    if hi >= 1:
        raise ValueError("grazing endpoint outside numerical domain")
    lo = 0.0
    for _ in range(56):
        m = (lo+hi)*0.5
        if _radius(m, air, thickness, ior) < rho:
            lo=m
        else:
            hi=m
    return (lo+hi)*0.5


def irradiance_density(rho, air, thickness, ior, sigma):
    """Irradiance per emitting area and emitted radiance (mm units)."""
    _validate(air, thickness, ior, sigma)
    s=solve_sine(rho, air, thickness, ior)
    c,cg=_angles(s,ior)
    jacobian=(s/rho)/_rho_derivative(s,air,thickness,ior) if rho else 1/(air+thickness/ior)**2
    return c*jacobian*_power(s,c,cg,ior,thickness,sigma)


def rect(width, height, air, thickness, ior, sigma, steps=48):
    if not (0 < width <= 1e6 and 0 < height <= 1e6 and type(steps) is int and 1 <= steps <= 1024):
        raise ValueError("invalid rectangle or integration budget")
    dx,dy=width/(2*steps),height/(2*steps)
    return 4*dx*dy*sum(irradiance_density(hypot((i+.5)*dx,(j+.5)*dy),air,thickness,ior,sigma)
                       for i in range(steps) for j in range(steps))


def rect_via_directions(width, height, air, thickness, ior, sigma, steps=128):
    """Independent projected solid-angle integral over receiver directions."""
    if not (0 < width <= 1e6 and 0 < height <= 1e6 and type(steps) is int and 1 <= steps <= 1024):
        raise ValueError("invalid rectangle or integration budget")
    _validate(air, thickness, ior, sigma)
    # Split the octant on the corner ray; each interval has one smooth
    # limiting edge. Parameterize inner integral as d(sin(theta)^2)/2.
    split=atan(height/width)
    total=0.0
    for low,high,bound in ((0,split,lambda phi:width/(2*cos(phi))),
                           (split,pi/2,lambda phi:height/(2*sin(phi)))):
        delta=(high-low)/steps
        for i in range(steps):
            sine=solve_sine(bound(low+(i+.5)*delta),air,thickness,ior)
            ds2=sine*sine/steps
            for j in range(steps):
                s=sqrt((j+.5)*ds2)
                c,cg=_angles(s,ior)
                total+=2*delta*ds2*_power(s,c,cg,ior,thickness,sigma)
    return total
