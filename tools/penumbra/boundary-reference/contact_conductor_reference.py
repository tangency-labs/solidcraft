"""Explicit contact reference materials, never selected by a body name or RGB F0."""
from math import isfinite
import struct

# C, d, F wavelengths used by Penumbra's three-channel glass experiment (µm).
BANDS_UM = (.6562725, .5875618, .4861327)
TI_REFERENCE = "titanium-johnson-christy-1974"
TEST_REFERENCE = "synthetic-control"
# Visible-band brackets only, from the CC0 refractiveindex.info transcription:
# https://github.com/polyanskiy/refractiveindex.info-database/blob/master/database/data/main/Ti/nk/Johnson.yml
# Original measurements: https://doi.org/10.1103/PhysRevB.9.5056
# Room-temperature evaporated polycrystalline titanium; not an identified alloy
# or an oxide/coating model for the authored CAD prop.
TI_TABLE = (
    (.471, 2.32, 3.10), (.496, 2.36, 3.19),
    (.582, 2.60, 3.58), (.617, 2.67, 3.72), (.659, 2.76, 3.84),
)


def _interpolate(wavelength, data):
    for (a, na, ka), (b, nb, kb) in zip(data, data[1:]):
        if a <= wavelength <= b:
            w = (wavelength - a) / (b - a)
            return na + w * (nb - na), ka + w * (kb - ka)
    raise ValueError("contact index wavelength is outside the tabulation")


def contact_planes(model, roughness):
    """Two GPU vec4s: absolute n and alpha, then k and a zero spare word."""
    if not isfinite(roughness) or not .1 <= roughness <= 1.:
        raise ValueError("contact roughness must be in the qualified [0.1, 1] range")
    if model == TEST_REFERENCE:
        n, k = (.24, .42, .71), (3.2, 2.4, 1.8)
    elif model == TI_REFERENCE:
        n, k = zip(*(_interpolate(w, TI_TABLE) for w in BANDS_UM))
    else:
        raise ValueError("contact needs an explicitly nominated optical source")
    return struct.pack("<8f", *n, roughness * roughness, *k, 0.)
