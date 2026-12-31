# OSD 2.00 test fixtures

Original synthetic geometry for SolidCraft PR #25886. These five fixtures
may be included in the public SolidCraft test suite. All dimensions are in
millimetres. Each file has one identity placement matrix. Each drawing uses
a triangle fill pass followed by an empty outline pass.

| File | Drawings | Triangles | Fill colours | What to check |
| --- | ---: | ---: | ---: | --- |
| Cube.osd | 1 | 12 | 1 | 10 mm cube at the origin, no geometric hints |
| Assembly.osd | 3 | 36 | 1 | Three separated solids of the same colour, 12 triangles each |
| Colored.osd | 1 | 12 | 3 | A single 16 x 12 x 8 block with a colour per pair of opposite faces |
| Flange.osd | 1 | 912 | 1 | Central bore, raised hub and four through holes |
| Quill.osd | 1 | 574 | 1 | Three coaxial steps and 48 triangles sharing one cone apex |

## Expected geometry

- Cube spans (0, 0, 0) to (10, 10, 10). Triangles, normals and RGB
  define the surface. Neither Cube nor Assembly uses 08, 09 or 0A.
- Assembly has a 24 x 12 x 3 base at (-12, -6, 0) and two blocks
  starting at (-10, -4, 4) and (4, -4, 4). Each is 6 x 8 in XY, with
  heights 7 and 9 respectively. A 1 mm clearance separates each from
  the base. Volumes in drawing order are 864, 336 and 432 mm^3.
  Keep drawing boundaries even if the colours match.
- Colored has four triangles per RGB value (8-bit channels).
  X faces use (58, 133, 191), Y faces (242, 156, 53) and Z faces
  (22, 173, 141). It contains six 08 records and 24 oriented 09
  records, four per planar face. The three colour groups together
  form one closed shell. They are not individually closed.
- Flange spans Z = 0 to 12. The base is diameter 40 x 6, the hub
  diameter 20 x 6. The diameter 10 centre bore goes through both.
  The four diameter 4 holes lie at (+/-15, 0) and (0, +/-15) in XY.
  The main circles have 48 segments and the mounting holes have 20.
  There are three 08 records and fourteen full circles (0A).
- Quill has diameter/length pairs 20/8, 16/24 and 12/8 along +Z.
  The tip has a 60 degree included angle. Its apex is at
  (0, 0, 40 + 6 sqrt(3)), rounded to float32. There is no top cap or
  zero-area triangle at the apex. It has three 08 and six 0A records.

## Checks

All seven source shells are closed and consistently wound. The expected
Euler characteristic is -8 for the flange and 2 for each other shell.
Mesh volumes differ from ideal analytic volumes for the two round parts.
For a regular n-gon of circumradius r, use A(n,r) = n r^2 sin(2 pi/n)/2.
The expected faceted volumes before float32 rounding are

- Flange: 6 [A(48,20) + A(48,10) - 2 A(48,5) - 4 A(20,2)] mm^3.
- Quill: 8 A(48,10) + 24 A(48,8) + (8 + 2 sqrt(3)) A(48,6) mm^3.

## SHA-256

```text
f3d6c61f241bce0b6afb4e50634998dd54b12998af43fe8eb01d4aed64711280  Cube.osd
039f9285c0c7b6323aebce64854561d47b553e3acaba2f955af284a00e1ce495  Assembly.osd
2ca80899009ab0d04f38e2a13e79d3b133dc90541ea83f783bb3a1028f6700cc  Colored.osd
a1f54eff888e021eb39ef8b53ab03cf87cfe2e7252ed891d80b769e37091f213  Flange.osd
ef59992278f9f0ee93b791afc303cd62b7a26e43bdf606958cf917625719144f  Quill.osd
```
