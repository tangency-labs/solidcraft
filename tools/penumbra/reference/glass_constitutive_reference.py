"""Published constitutive laws for a declared, homogeneous optical glass."""
from bisect import bisect_left
from dataclasses import dataclass
from math import exp, fsum, isfinite, log, sqrt


def _dot(left, right):
    return fsum(a*b for a,b in zip(left,right))


def _least_squares(rows, target):
    """Modified Gram-Schmidt QR for a small full-rank calibration problem."""
    if len(rows) < len(rows[0]):
        raise ValueError("insufficient spectral observations")
    q = []
    width = len(rows[0])
    r = [[0.0]*width for _ in range(width)]
    for j,column in enumerate(zip(*rows)):
        v = list(column)
        for i,basis in enumerate(q):
            r[i][j] = _dot(basis,v)
            v = [a-r[i][j]*b for a,b in zip(v,basis)]
        r[j][j] = sqrt(_dot(v,v))
        if r[j][j] < 1e-10:
            raise ValueError("spectral calibration is rank deficient")
        q.append([x/r[j][j] for x in v])
    solution = [0.0]*width
    for i in reversed(range(width)):
        solution[i] = (_dot(q[i],target)-_dot(r[i][i+1:],solution[i+1:]))/r[i][i]
    return tuple(solution)


def _line(wavelength_nm):
    if not isfinite(wavelength_nm) or wavelength_nm <= 0:
        raise ValueError("positive finite vacuum wavelength in nm required")
    return (0.001*wavelength_nm)**2


def sellmeier_basis(wavelength_nm, poles_um2):
    squared = _line(wavelength_nm)
    return tuple(squared/(squared-c) for c in poles_um2)


@dataclass(frozen=True)
class Sellmeier:
    strengths: tuple
    poles_um2: tuple
    domain_nm: tuple

    def __post_init__(self):
        lo,hi = map(_line,self.domain_nm)
        if not (lo < hi and len(self.strengths) == len(self.poles_um2) > 0):
            raise ValueError("invalid calibration interval or parameters")
        if not all(isfinite(b) and b >= 0 for b in self.strengths):
            raise ValueError("negative or nonfinite Sellmeier strength")
        if not all(isfinite(c) and c > 0 and not lo <= c <= hi for c in self.poles_um2):
            raise ValueError("Sellmeier pole in calibration interval")

    def index(self,wavelength_nm):
        _line(wavelength_nm)
        if not self.domain_nm[0] <= wavelength_nm <= self.domain_nm[1]:
            raise ValueError("refusing dispersion extrapolation")
        n2 = 1+_dot(self.strengths,sellmeier_basis(wavelength_nm,self.poles_um2))
        if not isfinite(n2) or n2 <= 0:
            raise ValueError("nonphysical refractive index")
        return sqrt(n2)


def fit_sellmeier_fixed_poles(observations,poles_um2):
    """Fit oscillator strengths only; pole locations must be declared."""
    if len(observations) < len(poles_um2) or not poles_um2:
        raise ValueError("insufficient spectral observations")
    wavelengths, indices = zip(*observations)
    lo, hi = min(wavelengths),max(wavelengths)
    # Validate poles on the complete domain before constructing the design.
    Sellmeier((0.0,)*len(poles_um2),poles_um2,(lo,hi))
    if not all(isfinite(n) and n >= 1 for n in indices):
        raise ValueError("invalid refractive-index observation")
    rows = [sellmeier_basis(w,poles_um2) for w in wavelengths]
    return Sellmeier(_least_squares(rows,[n*n-1 for n in indices]),poles_um2,(lo,hi))


def fit_cauchy(observations, terms):
    """Visible-only empirical comparison; return a bounded evaluator."""
    if terms not in (2,3) or len(observations) < terms:
        raise ValueError("invalid Cauchy fit size")
    wavelengths,indices = zip(*observations)
    lo,hi = min(wavelengths),max(wavelengths)
    if not all(isfinite(n) and n >= 1 for n in indices):
        raise ValueError("invalid refractive-index observation")

    def basis(w):
        x = .55**2/_line(w)
        return tuple(x**j for j in range(terms))

    coefficients = _least_squares([basis(w) for w in wavelengths],indices)

    def evaluate(w):
        if not lo <= w <= hi:
            raise ValueError("refusing Cauchy extrapolation")
        return _dot(coefficients,basis(w))

    return evaluate


@dataclass(frozen=True)
class BeerTable:
    wavelengths_nm: tuple
    attenuation_per_mm: tuple

    def __post_init__(self):
        xs, ys = self.wavelengths_nm, self.attenuation_per_mm
        if not len(xs) == len(ys) >= 2:
            raise ValueError("invalid Beer table shape")
        for w in xs:
            _line(w)
        if any(a >= b for a,b in zip(xs,xs[1:])) or not all(isfinite(x) and x >= 0 for x in ys):
            raise ValueError("invalid Beer table domain or attenuation")

    @classmethod
    def from_internal_transmission(cls, observations, thickness_mm):
        if not isfinite(thickness_mm) or thickness_mm <= 0 or len(observations) < 2:
            raise ValueError("invalid length or sample count")
        last = 0.0
        for w,t in observations:
            _line(w)
            if w <= last or not isfinite(t) or not 0 < t <= 1:
                raise ValueError("unordered or invalid internal transmission")
            last = w
        return cls(tuple(w for w,_ in observations),
                   tuple(-log(t)/thickness_mm for _,t in observations))

    def attenuation(self,w):
        _line(w)
        xs = self.wavelengths_nm
        if not xs[0] <= w <= xs[-1]:
            raise ValueError("refusing Beer-table extrapolation")
        i = bisect_left(xs,w)
        ys = self.attenuation_per_mm
        if xs[i] == w:
            return ys[i]
        t = (w-xs[i-1])/(xs[i]-xs[i-1])
        return (1-t)*ys[i-1]+t*ys[i]

    def internal_transmission(self,w,thickness_mm):
        if not isfinite(thickness_mm) or thickness_mm < 0:
            raise ValueError("invalid optical chord in mm")
        return exp(-thickness_mm*self.attenuation(w))


# Index observations: SCHOTT N-BK7 517642.251 data sheet. Spectral
# line centers: TIE-29 table 1. Validation lines are excluded from fitting.
POLES = (.00600069867,.0200179144,103.560653)
PUBLISHED = Sellmeier((1.03961212,.231792344,1.01046945),POLES,(312.5663,2325.42))
TRAIN_VISIBLE = ((404.6561,1.53024),(435.8343,1.52668),(479.9914,1.52283),(546.074,1.51872),
                 (589.2938,1.51673),(643.8469,1.51472),(706.5188,1.51289))
TRAIN = ((312.5663,1.54862),(365.0146,1.53627),*TRAIN_VISIBLE,
         (1013.98,1.50731),(1529.582,1.50091),(2325.42,1.48921))
HOLD_VISIBLE = ((486.1327,1.52238),(587.5618,1.51680),(632.8,1.51509),(656.2725,1.51432))
HOLD = ((334.1478,1.54272),*HOLD_VISIBLE,(852.11,1.50980),(1060.0,1.50669),(1970.09,1.49495))
C_D_F_NM = (656.2725,587.5618,486.1327)
ABS_25 = ((380,.983),(405,.993),(436,.992),(460,.993),(500,.994),
          (546,.996),(580,.995),(620,.994),(660,.994),(700,.996),(1530,.980),
          (1970,.840),(2325,.560))
CHECK_10 = ((380,.993),(405,.997),(436,.997),(460,.997),(500,.998),(546,.998),
            (580,.998),(620,.998),(660,.998),(700,.998),(1530,.992),(1970,.933),(2325,.793))


def calibrate():
    fitted = fit_sellmeier_fixed_poles(TRAIN,POLES)
    error = lambda fn,samples: max(abs(fn(w)-n) for w,n in samples)
    beer = BeerTable.from_internal_transmission(ABS_25,25)
    hold_abs = max(abs(beer.internal_transmission(w,10)-t) for w,t in CHECK_10)
    c2 = error(fit_cauchy(TRAIN_VISIBLE,2),HOLD_VISIBLE)
    c3 = error(fit_cauchy(TRAIN_VISIBLE,3),HOLD_VISIBLE)
    return {
        "published_sellmeier_max_index_error": error(PUBLISHED.index,HOLD),
        "fixed_pole_fit_max_index_error": error(fitted.index,HOLD),
        "two_term_cauchy_visible_holdout_max": c2,
        "three_term_cauchy_visible_holdout_max": c3,
        "beer_10mm_holdout_max_fraction": hold_abs,
        "c_d_f_nm": C_D_F_NM,
        "published_ior": [PUBLISHED.index(w) for w in C_D_F_NM],
        "beer_sigma_per_mm": [beer.attenuation(w) for w in C_D_F_NM],
    }


if __name__ == "__main__":
    import json
    print(json.dumps(calibrate(),indent=2))
