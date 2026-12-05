"""Golden transport for a homogeneous glass cell with two bonded conductors.

This is not a scene geometry oracle. A producer supplies an exact face event
and bonded pairs in one immutable capture. The fixture checks per-interface
closure lookup, same-medium return, and independent incident segment lengths.
A common plane of incidence is a fixture premise (parallel walls), so s and
p powers propagate separately. General orientation changes need polarization
basis transport. No roughness, measured material, or app integration is implied.
"""
from dataclasses import dataclass
from math import exp, expm1, isfinite

from conductor_in_glass import interface


@dataclass(frozen=True)
class Metal:
    n: float
    k: float


@dataclass(frozen=True)
class Bond:
    interface: int
    glass: int
    carrier: int
    glass_face: int
    carrier_face: int
    bands: tuple[tuple[int, Metal], ...]


@dataclass(frozen=True)
class Glass:
    occurrence: int
    bands: tuple[tuple[int, float, float], ...]  # wavelength nm, n, absorption/mm


@dataclass(frozen=True)
class Event:
    revision: int
    interface: int
    glass_face: int
    carrier_face: int
    entering_carrier: bool
    leaving_glass: bool
    cosine: float
    chord_mm: float


@dataclass(frozen=True)
class Step:
    interface: int
    medium: int
    reflected: float
    absorbed_glass: float
    absorbed_metal: float
    reflected_s: float
    reflected_p: float


def _unique(items):
    items=tuple(items)
    d=dict(items)
    if len(d)!=len(items):
        raise ValueError("ambiguous table key")
    return d


def trace(revision, glass, bands_nm, bonds, events):
    if type(revision) is not int or revision<=0 or type(glass.occurrence) is not int or glass.occurrence<=0:
        raise ValueError("missing capture or medium")
    if type(bands_nm) is not int or not 360<=bands_nm<=830:
        raise ValueError("invalid active wavelength band")
    medium=_unique((band,(ni,sigma)) for band,ni,sigma in glass.bands)
    if bands_nm not in medium:
        raise ValueError("no glass band")
    ni,sigma=medium[bands_nm]
    if not (isfinite(sigma) and sigma>=0):
        raise ValueError("invalid dielectric absorption")
    table=_unique((b.interface,b) for b in bonds)
    owners=set()
    for b in table.values():
        facets=(b.glass_face,b.carrier_face)
        if b.interface<=0 or b.glass!=glass.occurrence or b.carrier in (0,b.glass) or (
            min(facets)<=0 or facets[0]==facets[1] or any(f in owners for f in facets)
        ):
            raise ValueError("invalid or reused bond ownership")
        owners.update(facets)
    out=[]
    s_power=p_power=0.5
    previous=None
    for e in events:
        if e.revision!=revision or e.interface not in table:
            raise ValueError("stale capture or missing bonded interface")
        b=table[e.interface]
        if (e.glass_face,e.carrier_face)!=(b.glass_face,b.carrier_face) or (
            not e.entering_carrier or not e.leaving_glass
        ):
            raise ValueError("not a reciprocal incident contact")
        if not (isfinite(e.cosine) and 0<e.cosine<=1 and isfinite(e.chord_mm) and e.chord_mm>0):
            raise ValueError("invalid or repeated zero-length segment")
        if previous is not None and (previous.interface==e.interface or previous.cosine!=e.cosine):
            raise ValueError("not a parallel-wall specular continuation")
        previous=e
        optical=_unique(b.bands)
        if bands_nm not in optical:
            raise ValueError("no conductor band")
        n,k=optical[bands_nm].n,optical[bands_nm].k
        polar=interface(ni,n,k,e.cosine)
        tau=sigma*e.chord_mm
        absorbed_glass=(s_power+p_power)*-expm1(-tau)
        attenuation=exp(-tau)
        s_at,p_at=s_power*attenuation,p_power*attenuation
        absorbed_metal=s_at*polar.s.absorbed_in_metal+p_at*polar.p.absorbed_in_metal
        s_power,p_power=s_at*polar.s.reflected,p_at*polar.p.reflected
        out.append(Step(b.interface,b.glass,s_power+p_power,absorbed_glass,absorbed_metal,s_power,p_power))
    return tuple(out)
