"""Check the actual binary STL records, treating float coordinates as exact keys."""
import json
import math
from pathlib import Path
import struct
import sys

from reference import reference


def check(path, expected, euler, *, shells=1):
    data = path.read_bytes()
    count, = struct.unpack_from("<I", data, 80)
    if len(data) != 84 + 50 * count:
        raise ValueError("record length")
    records = struct.iter_unpack("<12fH", memoryview(data)[84:])
    return check_records(path, records, expected, euler, shells=shells)


def check_records(path, records, expected, euler, *, shells=1):
    edges, vertices, links = set(), {}, []
    volumes = []
    for row in records:
        if not all(map(math.isfinite, row)):
            raise ValueError("nonfinite value")
        a, b, c = row[3:6], row[6:9], row[9:12]
        x, y, z = (q - p for p, q in zip(a, b))
        i, j, k = (q - p for p, q in zip(a, c))
        n = (y*k-z*j, z*i-x*k, x*j-y*i)
        if sum(q*p for p, q in zip(n, row)) <= 0:
            raise ValueError("normal or area")
        volumes.append(sum(q*p for p, q in zip(n, a)) / 6)
        ids = []
        for p in (a, b, c):
            if p not in vertices:
                vertices[p] = len(links)
                links.append({})
            ids.append(vertices[p])
        for u, v, w in (ids, ids[1:]+ids[:1], ids[2:]+ids[:2]):
            if (u, v) in edges:
                raise ValueError("repeated oriented edge")
            edges.add((u, v))
            links[u][v] = w
    if any((v, u) not in edges for u, v in edges):
        raise ValueError("open edge")
    for link in links:
        start = next(iter(link))
        current, seen = start, set()
        while current not in seen:
            seen.add(current)
            current = link[current]
        if current != start or len(seen) != len(link):
            raise ValueError("non-manifold vertex")
    seen, components = set(), 0
    for start in range(len(links)):
        if start in seen:
            continue
        components += 1
        stack = [start]
        while stack:
            u = stack.pop()
            if u not in seen:
                seen.add(u)
                stack.extend(links[u])
    count = len(volumes)
    chi = len(vertices) - len(edges)//2 + count
    volume = math.fsum(volumes)
    if components != shells or chi != euler or abs(volume/expected-1) > 0.005:
        raise ValueError((components, shells, chi, volume))
    return dict(file=path.name, triangles=count, vertices=len(vertices), euler=chi, shells=components,
                volume_mm3=volume, reference_mm3=expected,
                relative_error=abs(volume/expected-1),
                bounds_mm=[(min(axis), max(axis)) for axis in zip(*vertices)])


if __name__ == "__main__":
    root = Path(sys.argv[1])
    cases = json.loads(Path(__file__).with_name("cases.json").read_text())
    for name in sys.argv[2:]:
        ring = name.startswith("T")
        volume = reference(name, cases[name])
        print(json.dumps(check(root / name / (name + ".stl"), volume, 0 if ring else 2)))
