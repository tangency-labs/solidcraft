"""Independent scalar CPU oracle for the production WGSL pinhole primary jitter.

See camera_sobol/primary in crates/gpu/src/wavefront/wavefront.wgsl.
This verifies coordinates and PCG lineage, not camera capture authenticity,
native normalize equivalence or thin-lens ray construction.
"""
from dataclasses import dataclass
from functools import reduce
from operator import xor


MASK = (1 << 32) - 1
DENOMINATOR = 1 << 24
X = tuple(1 << (31-i) for i in range(32))
# (I + shift)^i over GF(2); binomial(i, j) is odd iff j is a submask of i.
Y = tuple(sum(1 << (31-j) for j in range(i+1) if j & i == j) for i in range(32))


def _uint32(*values):
    if any(type(x) is not int or not 0 <= x <= MASK for x in values):
        raise ValueError("primary inputs must be unsigned 32-bit integers")


def _hash(x):
    a = ((x ^ (x >> 16))*0x7feb352d)&MASK
    b = ((a ^ (a >> 15))*0x846ca68b)&MASK
    return b ^ (b >> 16)


def advance_primary_rng(seed, pixel, ordinal):
    """Both primary samplers consume the two legacy PCG state transitions."""
    _uint32(seed,pixel,ordinal)
    s = seed ^ pixel ^ ((ordinal*0x9e3779b9)&MASK)
    # Composition of the affine LCG; avoids applying the WGSL two-call loop.
    a,b = 747796405,2891336453
    return (s*a*a + b*(a+1))&MASK


def _scrambled(w, axis):
    digits = []
    for p in range(23):
        digit = (w >> (31-p))&1
        prefix = w >> (32-p)
        flip = _hash(axis ^ _hash(prefix ^ (((p+1)*0x9e3779b9)&MASK)))&1
        digits.append(str(digit ^ flip))
    return 2*int("".join(digits),2)+1


@dataclass(frozen=True)
class SobolPrimary:
    numerator_x: int
    numerator_y: int
    post_primary_rng: int

    @property
    def offsets(self):
        return self.numerator_x/DENOMINATOR, self.numerator_y/DENOMINATOR


def sobol_primary(seed,pixel,ordinal):
    """Return exact offset numerators over 2**24, and post-primary PCG state."""
    _uint32(seed,pixel,ordinal)
    gray = ordinal ^ (ordinal >> 1)
    bits = tuple(reduce(xor,(v for i,v in enumerate(d) if gray & (1<<i)),0)
                 for d in (X,Y))
    key = _hash(seed^0x534f424f)^pixel
    for _ in range(4):
        key = _hash(key)
    axes = tuple(_hash(key^tag) for tag in (0x585f4158,0x595f4158))
    return SobolPrimary(*(_scrambled(w,k) for w,k in zip(bits,axes)),
                        advance_primary_rng(seed,pixel,ordinal))
