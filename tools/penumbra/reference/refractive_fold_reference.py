"""Finite line-source, first-through refractive cylinder; not the authored toroid.

Inverse solver uses analytic angular geometry and partitions the source on
folds, pixel boundaries and a planar opaque stop. The forward solver uses
Cartesian intersection/Snell and bins by destination; it never solves roots.
"""
from dataclasses import dataclass
from math import asin, cos, exp, fsum, hypot, sin, sqrt

NGLASS = 1.52
ABSORB = 0.20
APERTURE = 0.95
Y_SCREEN = -1.55
Y_STOP = -1.22
STOP = (0.18, 0.24)
FOV = 0.85


def dot(a, b):
    return a[0]*b[0] + a[1]*b[1]


def rotate(v, angle):
    c, s = cos(angle), sin(angle)
    return (c*v[0]-s*v[1], s*v[0]+c*v[1])


def source(s):
    radius = hypot(s, 3.0)
    return (-s/radius, -3.0/radius), radius


def angular(b, s, y):
    """Analytic exit point and angle, plus derivative of the detector map."""
    d, radius = source(s)
    t, i, r = asin(b/radius), asin(b), asin(b/NGLASS)
    p = rotate(d, t-i+2*r)
    v = rotate(d, t-2*i+2*r)
    dt, di, dr = (1/sqrt(radius*radius-b*b), 1/sqrt(1-b*b),
                  1/sqrt(NGLASS*NGLASS-b*b))
    dp, dv = dt-di+2*dr, dt-2*di+2*dr
    q = v[0]/v[1]
    return (p[0] + (y-p[1])*q,
            dp*(-p[1]-p[0]*q)-(y-p[1])*dv/(v[1]*v[1]))


def analytic_weight(b):
    # Both interfaces see reciprocal incident cosines. Unpolarized first
    # throughput uses the two separate polarization products, not their product
    # after averaging. Fresnel's power transmission is 1-R in each basis.
    ci = sqrt(1-b*b)
    ct = sqrt(1-(b/NGLASS)**2)
    rs = ((ci-NGLASS*ct)/(ci+NGLASS*ct))**2
    rp = ((NGLASS*ci-ct)/(NGLASS*ci+ct))**2
    interfaces = ((1-rs)**2 + (1-rp)**2) / 2
    return interfaces * exp(-ABSORB*2*ct)


def forward(b, s, y=Y_SCREEN):
    """Independent ray equation, two Snell refractions and Beer chord."""
    center, radius = source(s)
    # Construct unit direction without angles, then intersect from emitter.
    v = (sqrt(1-(b/radius)**2)*center[0] - b/radius*center[1],
         sqrt(1-(b/radius)**2)*center[1] + b/radius*center[0])
    o = (s, 3.0)
    k = dot(o, v)
    t = -k-sqrt(k*k-(dot(o, o)-1))
    first = tuple(a+t*d for a,d in zip(o,v))

    def snell(d, n, ni, nt):
        c = -dot(d,n)
        ratio = ni/nt
        k = sqrt(max(0.0,1-ratio*ratio*(1-c*c)))
        new = tuple(ratio*a + (ratio*c-k)*g for a,g in zip(d,n))
        # Independent transmission amplitudes converted to normal energy
        # flux using the n*cos projection on each side.
        ts = 2*ni*c/(ni*c+nt*k)
        tp = 2*ni*c/(nt*c+ni*k)
        scale = (nt*k)/(ni*c)
        return new, ts*ts*scale, tp*tp*scale

    inner, fs1, fp1 = snell(v, first, 1.0, NGLASS)
    chord = -2*dot(first,inner)
    last = tuple(a+chord*d for a,d in zip(first,inner))
    out, fs2, fp2 = snell(inner, tuple(-x for x in last), NGLASS, 1.0)
    where = lambda h: last[0]+(h-last[1])*out[0]/out[1]
    return where(y), where(Y_STOP), (fs1*fs2+fp1*fp2)/2*exp(-ABSORB*chord)


def bisect(func, a, b):
    la, lb = func(a), func(b)
    if la == 0:
        return a
    if lb == 0:
        return b
    if (la > 0) == (lb > 0):
        raise ValueError("unbracketed root")
    for _ in range(46):
        m = (a+b)/2
        fm = func(m)
        if fm == 0:
            return m
        if (fm > 0) == (la > 0):
            a = m
        else:
            b = m
    return (a+b)/2


def branches(s, y, steps):
    grid = [-APERTURE+2*APERTURE*i/steps for i in range(steps+1)]
    derivative = lambda b: angular(b,s,y)[1]
    values = [derivative(b) for b in grid]
    fold_roots = [a if fa == 0 else bisect(derivative,a,b)
                  for a,b,fa,fb in zip(grid,grid[1:],values,values[1:])
                  if fa == 0 or fa*fb < 0]
    return [-APERTURE,*fold_roots,APERTURE]


def crossings(s, y, targets, parts):
    for a,b in zip(parts,parts[1:]):
        p,q = angular(a,s,y)[0],angular(b,s,y)[0]
        for x in targets:
            if min(p,q) < x < max(p,q):
                yield bisect(lambda u: angular(u,s,y)[0]-x,a,b)


def integrate(a,b):
    # Four-point Gaussian quadrature, with interval length and uniform
    # projected aperture density retained instead of evaluating 1/x' at folds.
    q = (a+b)/2
    w = (b-a)/2
    return w * fsum(c*analytic_weight(q+w*v) for v,c in [
        (-0.8611363115940526,0.34785484513745385),
        (-0.3399810435848563,0.6521451548625461),
        (0.3399810435848563,0.6521451548625461),
        (0.8611363115940526,0.34785484513745385)])/(2*APERTURE)


@dataclass
class Receipt:
    bins: list
    blocked: float = 0.0
    non_family: float = 0.0
    outside: float = 0.0

    def put(self, x, stop_x, gas, weight, occult):
        deposited = gas*weight
        self.non_family += (1-gas)*weight
        if occult and STOP[0] <= stop_x <= STOP[1]:
            self.blocked += deposited
        elif -FOV <= x < FOV:
            self.bins[int((x+FOV)/(2*FOV)*len(self.bins))] += deposited
        else:
            self.outside += deposited


def sources(n):
    if not 1 <= n <= 256:
        raise ValueError("invalid number of emitter strata")
    return [-0.16+0.32*(j+0.5)/n for j in range(n)]


def inverse(bins, n, steps=192, occult=True, branch=None):
    if not 1 <= bins <= 1024 or not 16 <= steps <= 4096:
        raise ValueError("invalid integration bounds")
    if branch not in (None, 0, 1, 2):
        raise ValueError("invalid branch")
    receipt = Receipt([0.0]*bins)
    edges = [-FOV+2*FOV*i/bins for i in range(bins+1)]
    for s in sources(n):
        plane = branches(s,Y_SCREEN,steps)
        if len(plane) != 4:
            raise ValueError("fixture expected two separated detector folds")
        blade = branches(s,Y_STOP,steps)
        cuts = sorted({*plane, *blade, *crossings(s,Y_SCREEN,edges,plane),
                       *(crossings(s,Y_STOP,STOP,blade) if occult else [])})
        for a,b in zip(cuts,cuts[1:]):
            middle = (a+b)/2
            if branch is not None and not plane[branch] <= middle <= plane[branch+1]:
                continue
            w = (b-a)/(2*APERTURE*n)
            gas = integrate(a,b)/n/w
            receipt.put(angular(middle,s,Y_SCREEN)[0],
                        angular(middle,s,Y_STOP)[0], gas, w, occult)
    return receipt


def trace(bins, n, rays, occult=True):
    if not 1 <= bins <= 1024 or not 1 <= rays <= 131072:
        raise ValueError("invalid ray bounds")
    receipt = Receipt([0.0]*bins)
    for s in sources(n):
        for j in range(rays):
            b = -APERTURE+2*APERTURE*(j+0.5)/rays
            receipt.put(*forward(b,s),1/(n*rays),occult)
    return receipt


if __name__ == "__main__":
    inv = inverse(73,24)
    fwd = trace(73,24,8192)
    one = inverse(73,24,branch=1)
    print(f"received={fsum(inv.bins):.9f} blocked={inv.blocked:.9f} "
          f"outside={inv.outside:.9f} non_family={inv.non_family:.9f}")
    print(f"forward_received={fsum(fwd.bins):.9f} "
          f"max_bin_error={max(abs(a-b) for a,b in zip(inv.bins,fwd.bins)):.9g} "
          f"central_omission={1-fsum(one.bins)/fsum(inv.bins):.6%}")
