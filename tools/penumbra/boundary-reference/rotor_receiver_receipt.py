"""Fail-closed identity binding for an archived, independently qualified receiver grid.

Trusted inputs come from the caller, outside the receipt. This is digest
binding, not a signature, and does not qualify a grid produced by the GPU.
"""

from dataclasses import dataclass
from hashlib import sha256
from hmac import compare_digest
import math
import re
from struct import iter_unpack


@dataclass(frozen=True)
class Scope:
    scene: str
    receiver: str
    emitters: str
    launches: str
    branch: str
    side: str
    launches_per_emitter: int


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def validate_grid(data, receipt, trusted_scope, trusted_grid_sha256):
    """Return ordered (watts, count) per emitter, or raise without partial results."""
    require(type(trusted_scope) is Scope, "invalid trusted scope")
    for pin in (trusted_scope.scene, trusted_scope.receiver, trusted_scope.emitters,
                trusted_scope.launches, trusted_grid_sha256):
        require(type(pin) is str and re.fullmatch(r"[a-f0-9]{64}", pin),
                "invalid trusted digest")
    require((trusted_scope.branch, trusted_scope.side) in {
        ("first-through", "forward"), ("one-reflection", "forward"),
        ("one-reflection", "return"),
    }, "unsupported receiver path")
    budget = trusted_scope.launches_per_emitter
    require(type(budget) is int and 0 < budget <= 2**24, "invalid launch budget")
    require(type(receipt) is dict and receipt == {
        "scene": trusted_scope.scene,
        "receiver": trusted_scope.receiver,
        "emitters": trusted_scope.emitters,
        "launches": trusted_scope.launches,
        "branch": trusted_scope.branch,
        "side": trusted_scope.side,
        "grid_sha256": trusted_grid_sha256,
    }, "receiver receipt identity mismatch")
    require(type(data) is bytes and len(data) == 16*16*16, "invalid grid size")
    require(compare_digest(sha256(data).hexdigest(), trusted_grid_sha256),
            "receiver grid digest mismatch")
    flux = [[], []]
    counts = [0, 0]
    for w0, w1, n0, n1 in iter_unpack("<4f", data):
        for i, (w, n) in enumerate(((w0, n0), (w1, n1))):
            require(math.isfinite(w) and w >= 0 and math.isfinite(n)
                    and 0 <= n <= budget and n == int(n),
                    "invalid receiver deposit")
            require(n != 0 or w == 0, "flux without receiver deposit")
            flux[i].append(w)
            counts[i] += int(n)
    require(max(counts) <= budget, "receiver count exceeds launch budget")
    return tuple((math.fsum(channel), count) for channel, count in zip(flux, counts))
