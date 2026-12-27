# Press-in hardware catalogue

Sheet metal hardware that is pressed into a punched hole (self-clinching nuts, flush nuts,
studs and standoffs) needs a sheet of a minimum thickness, a mounting hole of a set size, and
a minimum distance from the hole's centre to an edge. SolidCraft keeps a finite table of ISO
metric coarse sizes (`crates/doc/src/hardware_catalog.rs`); this page says where its numbers come
from. Internal units are millimetres. The table is SolidCraft's own: its layout, kind names and
part ids are ours, and it names no maker's products or part numbers.

## Kinds and sizes

| Kind | Sizes |
|---|---|
| `nut` | M2, M2.5, M3, M4, M5, M6, M8 |
| `flush_nut` | M2.5, M3, M4, M5, M6 |
| `stud` | M3, M4, M5, M6, M8 |
| `standoff` | M3, M4, M5 (blind or through, same hole) |

A size is in the table only when two makers print it. Left out: inch sizes, fine pitches, M2 in
every kind but the nut, M10 and up, flush nuts above M6, standoffs of M2.5 and M6 or more, and
floating, broaching, thin-sheet and other special types.

| Kind | Thread | Hole (+0.08/-0.00) | Thinnest sheet | Centre to edge |
|---|---|---|---|---|
| nut | M2 | 4.25 | 0.8 | 4.8 |
| nut | M2.5 | 4.25 | 0.8 | 4.8 |
| nut | M3 | 4.25 | 0.8 | 4.8 |
| nut | M4 | 5.4 | 0.8 | 6.9 |
| nut | M5 | 6.4 | 0.8 | 7.1 |
| nut | M6 | 8.75 | 1.4 | 8.6 |
| nut | M8 | 10.5 | 1.4 | 9.7 |
| flush_nut | M2.5 | 4.4 | 1.5 | 6.0 |
| flush_nut | M3 | 4.4 | 1.5 | 6.0 |
| flush_nut | M4 | 7.4 | 1.5 | 7.2 |
| flush_nut | M5 | 7.92 | 1.5 | 8.8 |
| flush_nut | M6 | 8.75 | 3.2 | 8.8 |
| stud | M3 | 3.0 | 1.0 | 5.6 |
| stud | M4 | 4.0 | 1.0 | 7.2 |
| stud | M5 | 5.0 | 1.0 | 7.2 |
| stud | M6 | 6.0 | 1.6 | 7.9 |
| stud | M8 | 8.0 | 2.4 | 9.6 |
| standoff | M3 | 4.2 | 1.0 | 6.0 |
| standoff | M4 | 7.2 | 1.3 | 8.0 |
| standoff | M5 | 7.2 | 1.3 | 8.0 |

## Sources

Every row comes from two makers' printed tables, read side by side:

- **PSM International**, catalogue version 0810 (the PDFs at rgafasteners-psm.com): self-clinching
  nuts, printed p.2-13 ("P-S & P-CLS types (metric)"); blind-hole standoffs, printed p.2-42
  ("P-BSO blind hole type (metric)").
- **PSM International**, product guide pages on psmfasteners.com: "P-F type (metric)" for flush
  nuts and "P-FH & P-FHS types (metric)" for studs ("General dimensions"). The M2 nut is from
  the [self-clinching nuts page](https://psmfasteners.com/product_guide/sheet-metal-fasteners-guide/self-clinching-nuts/),
  "P-S & P-CLS Self-Clinching Nuts (Metric)", shank code 0.
- **TR Fastenings**, knowledge base, "Hole sizes - metric (mm)" tables of the nut, flush nut, stud
  and blind standoff installation pages (self-clinch fasteners). The M2 nut is code 0 on the
  [nut page](https://www.trfastenings.com/Knowledge-Base/Self-Clinch-Fasteners/Nut-Installation-and-Tooling).

Each table gives, per thread, the minimum sheet thickness, the hole in the sheet (+0.08/-0.00 mm)
and the minimum distance from the hole's centre line to the sheet edge. Neither maker's table
has a separate distance for a bend.

The mounting-hole table retains its existing minimum-sheet checks: the nuts' M2 to M5 use
0.8 mm, and M6 and M8 use 1.4 mm. The optional part's shank codes are listed separately below;
the shorter M6 codes are printed by both makers. Changing the gauge after cutting a hole still
warns when the sheet falls below the mounting-hole table's minimum.

## Where the makers differ

The table takes the stricter value, the larger distance or thickness. Holes are a band (+0.08
mm over the size), so the table takes a size inside both makers' bands.

| Row | Difference | Taken |
|---|---|---|
| nut M6 thinnest sheet | Both print shorter codes; existing mounting check is 1.4 | 1.4 (mounting check unchanged) |
| flush nut M5 centre to edge | PSM 8.0, TR 8.8 | 8.8 |
| flush nut M6 thinnest sheet | PSM 3.1, TR 3.2 | 3.2 |
| flush nut holes | PSM 4.37 / 7.37 / 7.92 / 8.74, TR 4.4 / 7.4 / 7.9 / 8.75 | 4.4 / 7.4 / 7.92 / 8.75 (in both bands) |
| stud M6 thinnest sheet | PSM 1.5, TR 1.6 | 1.6 |
| stud M8 centre to edge | PSM 9.6, TR 9.0 | 9.6 |
| standoff holes (M4, M5) | PSM 7.15, TR 7.2 | 7.2 (in both bands) |
| standoff thinnest sheet | PSM ">1.0" and ">1.3", TR 1.0 and 1.3 | 1.0 and 1.3 (a sheet of exactly that thickness is accepted) |

PSM's stud table prints its hole tolerance column as "-0.08 -0.00"; its design guide and the TR
table both say +0.08/-0.00, which the table uses.

## Showing the purchased part

**Show the part** in Press-in Hardware makes a separate purchased body from each mounting-hole
record. It is off when absent from a design. The mounting hole, its checks, drawing callouts and
HARDWARE notes are unchanged. A nut's head stands on the picked face; a stud's pin or a
standoff's barrel stands out of that face. A flush nut has its open end at that face, entirely
inside the hole. **Opposite side** (`other_side`) puts the part on the other side. The existing `flip` key
still reverses sketch-hole drilling, whether or not the part is shown.

The bodies are simple exact cylinders and bores with cosmetic threads, without fillets or
teeth. A stud has no drawn head and a standoff has no drawn hex head: those heads are pressed
into the sheet's own material. Including them as separate material would overlap the sheet and
produce an interference that is not present in the installed part. The body represents only
what fills the mounting hole and what stands outside the sheet. The standoff's part is the
blind kind: only one of the two makers prints metric through standoffs, so a through
standoff has its hole but no part of its own yet.

The part can be picked and inspected. Modelling on its faces or naming it as a cut, Combine or
Move operand is refused with guidance to edit the mounting-hole feature. Automatic body scopes
leave it out. It is derived again after the timeline, so later sheet operations cannot absorb it.
A pattern or feature mirror whose seed holes have different **Show the part** choices keeps all
its mounting holes and parts-list quantities, but warns and omits the ambiguous copied bodies.
Pattern the shown and hidden seeds separately. Different side choices are carried by the panel
side and do not have this restriction.

The outer-size sources are PSM's product guide pages for self-clinching nuts ("P-S & P-CLS"),
flush nuts ("P-F"), studs ("P-FH & P-FHS") and blind standoffs ("P-BSO", "General Dimensions"),
and the [TR Fastenings Self Clinch brochure, 2024](https://trfastenings.blob.core.windows.net/sitecontent/bc7b15adf0bc4ba8b37501bf7b2071ef.pdf),
pages 3, 11, 13 and 26. The following figures are in millimetres. Where the makers differ, the
part uses the larger diameter or height outside the sheet (E, T), and the smaller diameter or
depth inside the hole (C, shank depth). A code is eligible only at the larger of the two minimum
sheet thicknesses. This keeps the part inside the hole without extending through a sheet face.
No maker's name or part number is stored on the part. Bores use the nominal thread diameter;
cosmetic threads add no volume. If a later diameter edit makes the mounting hole smaller than
the shank, the part is left out with a warning rather than overlapping the sheet.

| Nut thread | C, PSM / TR | E, PSM / TR | T, PSM / TR | Chosen C / E / T |
|---|---|---|---|---|
| M2, M2.5, M3 | 4.22 / 4.20 | 6.3 / 6.35 | 1.5 / 1.5 | 4.20 / 6.35 / 1.5 |
| M4 | 5.38 / 5.38 | 7.9 / 7.95 | 2.0 / 2.0 | 5.38 / 7.95 / 2.0 |
| M5 | 6.38 / 6.33 | 8.7 / 8.75 | 2.0 / 2.0 | 6.33 / 8.75 / 2.0 |
| M6 | 8.72 / 8.73 | 11.05 / 11.10 | 4.08 / 4.08 | 8.72 / 11.10 / 4.08 |
| M8 | 10.47 / 10.47 | 12.65 / 12.65 | 5.47 / 5.47 | 10.47 / 12.65 / 5.47 |

E is printed with ±0.25 mm by PSM and ±0.2 mm by TR; the body uses the chosen nominal size.
Both makers agree on these nut shank codes, written as minimum sheet thickness (shank depth):

| Nut thread | Codes, sheet from (depth) |
|---|---|
| M2 to M5 | 0.8 (0.77), 1.0 (0.97), 1.4 (1.38) |
| M6 | 0.92 (0.89), 1.2 (1.15), 1.4 (1.38), 2.3 (2.21) |
| M8 | 1.4 (1.38), 2.3 (2.21) |

A nut uses the longest code the current gauge allows. In a thicker sheet its shank ends at its
longest listed code and leaves the rest of the hole open. Its bore runs through head and shank.

| Flush nut thread | C, PSM / TR | Minimum sheet (length), PSM / TR | Chosen codes, sheet from (length) |
|---|---|---|---|
| M2.5, M3 | 4.35 / 4.35 | 1.5 (1.50) / 1.53 (1.53); 2.32 (2.30) / 2.32 (2.30) | 1.53 (1.50), 2.32 (2.30) |
| M4 | 7.35 / 7.35 | Same as M2.5 and M3 | 1.53 (1.50), 2.32 (2.30) |
| M5 | 7.90 / 7.90 | Same as M2.5 and M3 | 1.53 (1.50), 2.32 (2.30) |
| M6 | 8.72 / 8.72 | 3.1 (3.05) / 3.18 (3.05) | 3.18 (3.05) |

A flush nut uses the longest eligible code, with a bore all the way through and neither end
past a sheet face. A gauge that permits no code produces a warning and no body.

| Blind standoff thread | C, PSM / TR | Chosen C |
|---|---|---|
| M3 | 4.19 / 4.2 | 4.19 |
| M4, M5 | 7.12 / 7.12 | 7.12 |

A stud's cylinder is the thread's major diameter. For a stud or a blind standoff, overall length
L is measured from the head's outer face, at the sheet's far face, to the free end. With sheet
thickness t, it stands L − t out of the picked face. L not longer than t produces a warning and
no body. A blind standoff's bore opens at its free end and uses these minimum depths, agreed
by both makers:

| Overall length L | Minimum bore depth |
|---|---|
| 6 | 3.2 |
| 8, 10 | 4 |
| 12 | 5 |
| 14, 16 | 6.5 |
| 18, 20, 22, 25 | 9.5 |

A typed length between listed values takes the depth of the next shorter listed length; above
25 mm it retains 9.5 mm. Under 6 mm there is no standoff part, with a warning. A thread size
without outer sizes also leaves the hole and produces a warning without a body.

## Near a bend

The makers' tables give a distance to an edge only. Handbooks of self-clinching fastener makers
say to use the same centre-to-edge value near a bend, measured to where the bend starts (the
outer end of the flat sheet), not to the bend line, for example NP Fasteners'
"Self Clinching Fasteners - Do's and Don'ts". SolidCraft does the same: the check measures from
the hole's centre to the edge of the flat panel the hole is in, whether that edge is a free edge
or a bend. The sheet metal design rules' hole-to-bend distance, which depends on the press
brake's die opening, is a different check for plain holes and is not part of this table.

## What the table is not

A size's numbers are starting points for a design check, not a substitute for the maker's
datasheet of the part you buy. Materials, sheet hardness and the part's variant change them.
