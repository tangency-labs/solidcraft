"""Known-basin probability test of inverse weighting, not a manifold solver."""
from math import floor, fsum, log1p, sqrt
from random import Random

from refractive_fold_reference import inverse


def accumulated(probabilities):
    probabilities = tuple(probabilities)
    if not probabilities or min(probabilities) <= 0 or fsum(probabilities) > 1:
        raise ValueError("nonzero root probabilities must sum to at most one")
    return [fsum(probabilities[:i+1]) for i in range(len(probabilities))]


def expected_capped(contributions, probabilities, maximum):
    """E[min(Geom(p),M)] * p, by summing the geometric survival function."""
    accumulated(probabilities)
    if len(contributions) != len(probabilities) or maximum < 1:
        raise ValueError("invalid contributions or cap")
    return fsum(c*(1-(1-p)**maximum) for c,p in zip(contributions,probabilities))


def estimate(contributions, probabilities, trials, seed, maximum=None):
    """One proposal incl. misses; an independent geometric retry count."""
    thresholds = accumulated(probabilities)
    if len(contributions) != len(probabilities) or trials < 2:
        raise ValueError("invalid sample inputs")
    if maximum is not None and maximum < 1:
        raise ValueError("invalid cap")
    rng = Random(seed)
    mean = m2 = 0.0
    misses = 0
    for sample in range(1, trials+1):
        u = rng.random()
        for i, end in enumerate(thresholds):
            if u < end:
                p = probabilities[i]
                count = 1 if p==1.0 else 1+floor(log1p(-rng.random())/log1p(-p))
                if maximum is not None:
                    count = min(maximum, count)
                value = contributions[i]*count
                break
        else:
            value = 0
            misses += 1
        delta = value-mean
        mean += delta/sample
        m2 += delta*(value-mean)
    return mean, sqrt(m2/(trials-1)/trials), misses


if __name__ == "__main__":
    parts = [fsum(inverse(73,24,branch=i).bins) for i in range(3)]
    p = (.05, .65, .10)  # Manufactured basins including 20% initial failure.
    ref = fsum(inverse(73,24).bins)
    from math import isclose
    assert isclose(fsum(parts),ref,rel_tol=1e-12)
    total = estimate(parts,p,240000,20261206)
    capped = estimate(parts,p,240000,20261206,maximum=8)
    expected = expected_capped(parts,p,8)
    print(f"physical={ref:.9f} roots={parts} proposals_missed={total[2]}")
    print(f"uncapped={total[0]:.9f} standard_error={total[1]:.9f}")
    print(f"cap_8={capped[0]:.9f} theoretical={expected:.9f} loss={1-expected/ref:.6%}")
    assert abs(total[0]-ref) < 4*total[1]
    assert abs(capped[0]-expected) < 4*capped[1]
