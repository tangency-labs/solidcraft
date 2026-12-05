"""Independent, smooth-interface reference for a semi-infinite conductor.

The input is absolute complex refractive index n+i*k, not RGB F0. All
values are evaluated independently per wavelength. This reference neither
identifies an unknown alloy nor qualifies a rough BSDF, thin coating or
a participating metal. The transmitted field deposits heat in the metal;
it is not a continuing ray or a glass-to-air transition.
"""
from cmath import sqrt as complex_sqrt
from dataclasses import dataclass
from math import exp, expm1, isfinite


@dataclass(frozen=True)
class PolarizedPower:
    reflected: float
    absorbed_in_metal: float


@dataclass(frozen=True)
class InterfacePower:
    s: PolarizedPower
    p: PolarizedPower

    @property
    def reflected(self):
        return 0.5 * (self.s.reflected + self.p.reflected)

    @property
    def absorbed_in_metal(self):
        return 0.5 * (self.s.absorbed_in_metal + self.p.absorbed_in_metal)


def _power(incident: float, transmitted: complex) -> PolarizedPower:
    # Tangential field admittances, normalized to vacuum. Computing heat
    # directly from real admittance avoids cancellation near grazing.
    difference = incident - transmitted
    total = incident + transmitted
    reflected = abs(difference / total) ** 2
    into_metal = 4 * incident * transmitted.real / abs(total) ** 2
    if not (0 <= reflected <= 1 + 8e-15 and 0 <= into_metal <= 1 + 8e-15):
        raise ArithmeticError("non-passive interface power")
    return PolarizedPower(reflected, into_metal)


def interface(n_incident: float, n: float, k: float, cosine: float) -> InterfacePower:
    """Return specular power and absorbed power for both polarizations.

    A certified event supplies the incident medium and a cosine in [0,1]
    measured against the incident-facing geometric normal. Backwards
    rays, invalid values and absent optical constants fail closed. The
    bounded index range is a numerical guard, not a catalog policy.
    """
    if not (isfinite(n_incident) and 1 <= n_incident <= 10):
        raise ValueError("incident dielectric index must be finite and in [1,10]")
    if not (isfinite(n) and isfinite(k) and 1e-8 <= n <= 1e3 and 1e-8 <= k <= 1e3):
        raise ValueError("finite passive conductor constants n and k are required")
    if not (isfinite(cosine) and 0 <= cosine <= 1):
        raise ValueError("invalid or backwards incidence")
    if cosine == 0:
        grazing = PolarizedPower(1.0, 0.0)
        return InterfacePower(grazing, grazing)

    m = complex(n, k) / n_incident
    sine2 = (1 - cosine) * (1 + cosine)
    q = complex_sqrt(m * m - sine2)
    if not (q.real > 0 and q.imag > 0):
        raise ArithmeticError("not a forward decaying conductor field")
    # For p polarization multiply both admittances by cos(theta_i)
    # so the grazing limit stays conditioned.
    return InterfacePower(_power(cosine, q), _power(1.0, cosine * m * m / q))


@dataclass(frozen=True)
class SegmentPower:
    reflected_in_same_medium: float
    absorbed_in_metal: float
    absorbed_in_dielectric: float


def segment(power: InterfacePower, sigma_per_mm: float, length_mm: float) -> SegmentPower:
    """Account for the *incoming* dielectric chord exactly once, in mm."""
    if not (isfinite(sigma_per_mm) and sigma_per_mm >= 0 and
            isfinite(length_mm) and length_mm >= 0):
        raise ValueError("invalid Beer attenuation or distance")
    remains = exp(-sigma_per_mm * length_mm)
    # expm1 keeps a short, weakly absorbing segment from rounding to zero.
    return SegmentPower(remains * power.reflected, remains * power.absorbed_in_metal,
                        -expm1(-sigma_per_mm * length_mm))
