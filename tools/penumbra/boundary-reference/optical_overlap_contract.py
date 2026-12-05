"""Offline diagnostic comparing exact source and float32 box classifications.

This has no authority to admit an optical scene or create a bond. Both inputs
must be fragments of the same captured world-frame scene: generic meshes are
deliberately outside this inexpensive diagnostic.
"""

from dataclasses import dataclass, replace

from boundary import Unresolved, f32
from box_contact import certify_box, classify_pair


@dataclass(frozen=True)
class OverlapCheck:
    source: str
    packed: str | None

    @property
    def classification_changed(self):
        return self.source != self.packed


def compare_source_and_packed(a, b, revision):
    """Classify source first, never identifying an exact bond from packing."""
    raw_a, raw_b = tuple(a), tuple(b)
    source = classify_pair(certify_box(raw_a, revision), certify_box(raw_b, revision))

    def packed_box(parts):
        converted = (replace(t, vertices=tuple(tuple(map(f32, p)) for p in t.vertices))
                     for t in parts)
        return certify_box(tuple(converted), revision)

    try:
        packed = classify_pair(packed_box(raw_a), packed_box(raw_b))
    except (Unresolved, OverflowError):
        return OverlapCheck(source.kind, None)
    return OverlapCheck(source.kind, packed.kind)
