# Shared arithmetic for SSI certificates

For finite binary64 a and b, sum_bounds(a,b) encloses the real a+b,
product_bounds encloses a·b, and quotient_bounds encloses a/b (b ≠ 0).
Where TwoSum applies, rounded sum s and error e satisfy a+b=s+e
exactly; only the endpoint on e's side needs stepping outward.
Otherwise use IEEE adjacent representable numbers around the result.
An overflow interval retains its finite endpoint; a nonzero exact product
or quotient rounded to zero retains the appropriate signed subnormal bound.
Nonfinite inputs and division by zero yield an invalid enclosure, not a
numerical certificate.

The shared generic Krawczyk code assembles M=I−C[J] and a caller-directed
upper bound on its infinity norm. This does not by itself prove existence:
the caller still needs a valid enclosure [J] for the whole box and a
self-mapping test. For equal-size step coordinates,
||M||∞ < 1 gives contraction, and strict K(X) ⊂ int(X) gives existence;
a disjoint K(X)∩X excludes a root. Compensated dot2 is deliberately only an
estimate, never a certified sign.

We reuse the kernel's expansion implementation and contraction-matrix
assembly, not a new floating-point algorithm.
- [IEEE 754-2019, Standard for Floating-Point Arithmetic](https://doi.org/10.1109/IEEESTD.2019.8766229).
- [Ogita, Rump and Oishi, Accurate Sum and Dot Product (2005)](https://doi.org/10.1137/030601818).
- [Krawczyk, Newton-Algorithmen zur Bestimmung von Nullstellen mit Fehlerschranken (1969)](https://doi.org/10.1007/BF02234767).

Regressions: 2⁻⁶⁰⁰ × 2⁻⁶⁰⁰ is positive in ℝ despite rounding to zero;
f64::MAX + f64::MAX is finite in ℝ despite binary64 overflow.
The directed-arithmetic tests verify the enclosing endpoint on each side.
