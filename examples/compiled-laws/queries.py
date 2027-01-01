"""Compare fitted sections and projections with independent fixture values."""
import argparse
import json
import math
from pathlib import Path
import subprocess

from check_iges import require
from exchange import make_recipe
from showcase import CASES, write_json


def projected(records):
    require(len(records) == 3, "expected interior, edge and corner")
    worst = 0.
    for r in records:
        target, hit = r["expected"], r["actual"]
        error = math.dist(target, hit)
        require(error <= 0.005 and abs(r["distance"]-0.1) <= 0.005, r)
        require(abs(math.dist(hit, r["query"])-r["distance"]) < 1e-7, r)
        worst = max(worst, error)
    return dict(max_foot_error_mm=worst)


def section(records, case, moved):
    ring = case.startswith("T")
    nodes = []
    edges = {}
    duplicates = 0
    worst = 0.

    def node(p):
        for i, q in enumerate(nodes):
            if math.dist(p, q) <= 1e-5:
                return i
        nodes.append(p)
        return len(nodes)-1

    def local(p):
        x, y, z = p
        return (4-z, y+8, x-2) if moved else p

    for row in records:
        line = list(map(local, row["points"]))
        require(len(line) == 33 and row["length"] > 0, "empty branch")
        for x, y, z in line:
            a, r = math.atan2(y,x), math.hypot(x,y)
            if ring:
                R, radius, A, n, m, phase = CASES[case]
                v = 0 if r > R else math.pi
                expected = R + math.cos(v)*(radius + A*math.cos(n*a + m*v + phase))
            else:
                R, A, k, phase = CASES[case]
                expected = R + A*math.cos(k*a + phase)
            error = math.hypot(z, r-expected)
            require(error <= 0.005, (row["face"], x, y, z, expected, error))
            worst = max(worst, error)
        i, j = node(line[0]), node(line[-1])
        if i > j:
            i, j = j, i
            line.reverse()
        if (i, j) in edges:
            # plane_sections returns shared boundaries once per incident face.
            face, previous = edges[i,j]
            require(face != row["face"] and all(math.dist(x,y) <= 1e-5 for x,y in zip(line,previous)),
                    "distinct arcs sharing endpoints or duplicate on one face")
            duplicates += 1
            continue
        edges[i,j] = row["face"], line
    adjacent = [[] for _ in nodes]
    for i,j in edges:
        adjacent[i].append(j)
        adjacent[j].append(i)
    require(all(len(a) == 2 for a in adjacent), "open or branching section")
    unseen = set(range(len(nodes)))
    count = 0
    while unseen:
        count += 1
        stack = [unseen.pop()]
        while stack:
            for j in adjacent[stack.pop()]:
                if j in unseen:
                    unseen.remove(j)
                    stack.append(j)
    require(count == (2 if ring else 1), ("wrong loop count", count))
    return dict(loops=count, segments=len(edges), shared_uses=duplicates, max_radius_error_mm=worst)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    failed = False
    for op in ("section", "moved", "project"):
        for case in ("T1", "T2", "S1"):
            prefix = args.output / f"{case}-{op}"
            try:
                result = subprocess.run([args.exe, json.dumps(make_recipe(case, CASES[case])), op],
                                        capture_output=True, text=True, timeout=300)
                prefix.with_suffix(".log").write_text(result.stdout+result.stderr, encoding="utf-8")
                result.check_returncode()
                rows = [json.loads(line) for line in result.stdout.splitlines()]
                data = projected(rows) if op == "project" else section(rows,case,op == "moved")
                write_json(prefix.with_suffix(".json"), data)
                print(case, op, data, flush=True)
            except (ValueError, subprocess.SubprocessError) as error:
                failed = True
                print(case, op, str(error), flush=True)
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
