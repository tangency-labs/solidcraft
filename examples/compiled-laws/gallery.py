"""Orthographic, flat-shaded views and Z=0 sections of the actual binary STLs."""
from array import array
import argparse
import json
import math
from pathlib import Path
import struct
import zlib

from print_iges import TRI

SIZE = 640
BG = (238, 242, 244)


def png(path, pixels):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    rows = b"".join(b"\0" + pixels[i:i+3*SIZE] for i in range(0, len(pixels), 3*SIZE))
    header = struct.pack(">IIBBBBB", SIZE, SIZE, 8, 2, 0, 0, 0)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                     + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def draw(path, case, view, *, height_scale=None):
    ring = case.startswith("T")
    mm = height_scale[0] if height_scale else (112 if ring else 76)
    zoom = SIZE/mm
    az, el = (-math.pi/4, math.asin(1/math.sqrt(3))) if view == "iso" else (0., math.pi/2)
    c, s = math.cos(az), math.sin(az)
    a, b = math.sin(el), math.cos(el)

    def rotate(x, y, z):
        v = x*s+y*c
        return x*c-y*s, a*v+b*z, a*z-b*v

    def project(p):
        x, y, z = rotate(*p)
        return (SIZE/2+zoom*x, SIZE/2-zoom*y, z)

    pixels = bytearray(BG*(SIZE*SIZE))
    depths = array("d", [-math.inf])*(SIZE*SIZE)
    material = (38, 145, 165) if ring else (213, 127, 57)
    for record in (() if view == 'section' else TRI.iter_unpack(memoryview(path.read_bytes())[84:])):
        nx, ny, nz = rotate(*record[:3])
        if nz <= 0:
            continue
        x, y, z = project(record[3:6])
        u, v, w = project(record[6:9])
        p, q, r = project(record[9:12])
        lo, hi = max(0, math.ceil(min(x,u,p))), min(SIZE-1, math.floor(max(x,u,p)))
        bot, top = max(0, math.ceil(min(y,v,q))), min(SIZE-1, math.floor(max(y,v,q)))
        if lo > hi or bot > top:
            continue
        u, v, w = u-x, v-y, w-z
        p, q, r = p-x, q-y, r-z
        det = u*q-v*p
        if not det:
            continue
        diffuse = 0.34 + 0.74*max(0, -0.46*nx + 0.58*ny + 0.67*nz)
        gloss = 68*max(0, -0.25*nx + 0.32*ny + 0.913*nz)**36 + 40*(1-nz)**4
        color = bytes(min(255, int(t*diffuse+gloss)) for t in material)
        for j in range(bot, top+1):
            for i in range(lo, hi+1):
                t = ((i-x)*q-(j-y)*p)/det
                f = ((j-y)*u-(i-x)*v)/det
                if min(t, f, 1-t-f) < -1e-9:
                    continue
                depth = z+t*w+f*r
                k = j*SIZE+i
                if depth > depths[k]:
                    pixels[3*k:3*k+3] = color
                    depths[k] = depth
    if view == "section":
        pixels = section(path, zoom)
    if height_scale:
        # A quantitative top view of the exported mesh. Cream is the
        # reference plane, blue is below it and orange is above it.
        _, base, amplitude = height_scale
        for k, z in enumerate(depths):
            if not math.isfinite(z):
                continue
            end = (192, 63, 15) if z > base else (12, 71, 142)
            fraction = min(1., abs(z-base) / amplitude)
            pixels[3*k:3*k+3] = bytes(round(a + (b-a)*fraction)
                                      for a, b in zip((255, 250, 230), end))
        png(path.with_name(f"{case}.height.png"), pixels)
        def height(x, y):
            i, j = round(SIZE/2+zoom*x), round(SIZE/2-zoom*y)
            if not (0 <= i < SIZE and 0 <= j < SIZE and math.isfinite(depths[j*SIZE+i])):
                raise ValueError((x, y))
            return depths[j*SIZE+i]
        return height
    for j in range(SIZE-32, SIZE-28):
        for i in range(26, 26+round(10*zoom)):
            k = 3*(j*SIZE+i)
            pixels[k:k+3] = bytes((27,50,63))
    png(path.with_name(f"{case}.{view}.png"), pixels)


def section(path, zoom):
    rows = [[] for _ in range(SIZE)]
    for rec in TRI.iter_unpack(memoryview(path.read_bytes())[84:]):
        a, b, c = rec[3:6], rec[6:9], rec[9:12]
        points = []
        for u, v in ((a,b), (b,c), (c,a)):
            if (u[2] > 0) != (v[2] > 0):
                t = u[2] / (u[2]-v[2])
                points.append((SIZE/2+zoom*(u[0]+t*(v[0]-u[0])),
                               SIZE/2-zoom*(u[1]+t*(v[1]-u[1]))))
        if points:
            (x, y), (p, q) = sorted(points, key=lambda pt: pt[1])
            for j in range(math.ceil(y), math.ceil(q)):
                rows[j].append(x+(j-y)*(p-x)/(q-y))
    pixels = bytearray(BG*(SIZE*SIZE))
    for j, row in enumerate(rows):
        if len(row) % 2:
            raise ValueError("open section")
        row.sort()
        for left, right in zip(row[::2],row[1::2]):
            for i in range(math.ceil(left), math.ceil(right)):
                k = 3*(j*SIZE+i)
                pixels[k:k+3] = bytes((29,69,85) if (i+j)%13 > 1 else (75,116,129))
    return pixels


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    args = parser.parse_args()
    cases = json.loads(Path(__file__).with_name("cases.json").read_text())
    html = ['<!doctype html><meta charset="utf-8"><title>SolidCraft law surfaces</title>',
            '<style>body{max-width:1200px;margin:4vh auto;padding:1rem;font:17px system-ui;color:#173543}',
            'section{display:grid;grid-template-columns:repeat(3,1fr);gap:1em} img{width:100%}',
            'h2{margin-top:2em}a{color:#126574}</style><h1>SolidCraft law surfaces</h1>',
            '<p>Views from each saved STL. Each scale bar represents 10 mm.</p>']
    if (args.root / "Showcase" / "Showcase.sc").is_file():
        html.append('<a href="Showcase/Showcase.sc">Open the two-body SolidCraft design</a>')
    for case in cases:
        path = args.root / case / (case+".stl")
        html.append(f'<h2>{case}</h2>')
        links = [(f"{case}.{ext}", ext.upper()) for ext in ("sc", "igs", "step", "3mf", "stl")]
        links += [("create.json", "Recipe"), (f"{case}.metrics.json", "Measurements")]
        html.append('<p>' + " &nbsp; ".join(
            f'<a href="{case}/{filename}">{label}</a>' for filename, label in links
            if (path.parent / filename).is_file()) + '</p><section>')
        for view, label in (("iso", "Isometric"), ("top", "Top"), ("section", "Section at Z = 0 mm")):
            draw(path, case, view)
            img = f"{case}/{case}.{view}.png"
            html.append(f'<div><a href="{img}"><img alt="{case} {label}" src="{img}"></a>{label}</div>')
        html.append('</section>')
        print(case, flush=True)
    (args.root / "index.html").write_text("\n".join(html), encoding="utf-8")


if __name__ == "__main__":
    main()
