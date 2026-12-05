"""Analytic ball lens + categorical C/d/F rays for QC, not an RGB spectrum.

The immutable path band owns both the color channel and IOR of both Snell
events. The detector accumulates independent finite aperture power and
positions. No generated image or production dispersion parity is implied.
"""
from dataclasses import dataclass
from math import isfinite

from optical_band_ownership import C_D_F_NM,latch_path
from optical_finite_curved import through


def cauchy_table(nd,abbe):
    """Synthetic 2-term Cauchy interpolation anchored to n_d and V_d."""
    if not (isfinite(nd) and 1<nd<=1.9 and isfinite(abbe) and 10<=abbe<=100):
        raise ValueError("unqualified synthetic dispersion controls")
    c,d,f=C_D_F_NM
    inv=lambda x:1/(x*x)
    b=(nd-1)/(abbe*(inv(f)-inv(c)))
    return tuple(nd+b*(inv(w)-inv(d)) for w in (c,d,f))


@dataclass(frozen=True)
class Detector:
    received:tuple[float,float,float]
    rejected:tuple[float,float,float]
    beam_rms:tuple[float,float,float]
    focus_measured:tuple[float,float,float]


def render(window,seed,indices,*,radius=1.,height=.035,plane_z=1.5,aperture_radius=.02,
           diagnostic_swap=False):
    if not (isfinite(radius) and radius>0 and isfinite(height) and 0<height<=.05*radius and
            isfinite(plane_z) and plane_z>radius and isfinite(aperture_radius) and aperture_radius>=0):
        raise ValueError("invalid paraxial controls")
    powers=[0.]*3
    rejects=[0.]*3
    squares=[0.]*3
    crossing=[0.]*3
    counts=[0]*3
    for px in range(window.tile_width*window.tile_height):
        full=window.global_index(px)
        for ordinal in range(3):
            path=latch_path(window,px,seed,ordinal)
            original=path.index
            # Deliberately wrong only for the negative control. Production
            # oracles use the latched band's index at every interface.
            permuted=indices[::-1] if diagnostic_swap else indices
            ior=path.incident_or_transmitted_ior(permuted)
            ray_offset=height*(0.1+.9*((full % 19)+.5)/19)
            power,p=through((ray_offset,0,-4*radius),(0,0,1),(0,0,0),
                            radius,ior,0.,plane_z)
            _,q=through((ray_offset,0,-4*radius),(0,0,1),(0,0,0),
                        radius,ior,0.,plane_z+radius)
            slope=(q[0]-p[0])/radius
            crossing[original]+=plane_z-p[0]/slope
            amount=power[-1]
            if abs(p[0])<aperture_radius:
                powers[original]+=amount
            else:
                rejects[original]+=amount
            squares[original]+=p[0]**2
            counts[original]+=1
    n=tuple(counts)
    return Detector(tuple(x/k for x,k in zip(powers,n)),tuple(x/k for x,k in zip(rejects,n)),
                    tuple((x/k)**.5 for x,k in zip(squares,n)),tuple(x/k for x,k in zip(crossing,n)))
