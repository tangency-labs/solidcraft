# Thread designations

Every designation in a design is read by the kernel's thread service ([Threads](threads.md)): the
Thread and Hole windows, scripts and MCP use the same strings, and the service names each thread
in one spelling, its family's, which finds it again.

Generated size choices are the catalogue's sizes of the series chosen, in its spelling. An ISO
metric coarse size leaves out its pitch: **M8** means diameter 8 mm and the coarse pitch 1.25 mm.
A fine size keeps it, **M8x1**, and a custom size is worked out by the metric rule, **M7x0.9**.
Typing **M8x1.25** names M8. Authored designation text is not rewritten just by displaying a
window. Catalogue dimensions are millimetres regardless of the design's display units.

What a designation says besides its size is read by the service too: a lead (**M16xPh3P1.5**,
lead 3 and pitch 1.5, two starts; **Tr40x14(P7)**), a tolerance class after the size
(**1/4-20 UNC-2A**, **M8x1-6g**) and a trailing **LH** (left hand). A Thread's class can be its
own choice instead (`class`), as a tapped hole's is (`thread_class`); a class written in the
designation must be the same one.

## Unified inch

`<size>-<TPI> UNC|UNF|UNEF|UN|UNS`, with an optional class `-1A`, `-2A`, `-3A` (external) or
`-1B`, `-2B`, `-3B` (internal): `1/4-20 UNC-2A` has major 6.35 mm and pitch 1.27 mm; `#10-32 UNF`
has major 4.826 mm and pitch 25.4/32 mm. The size can be #0 through #12, a fraction (`1 1/8`, or
hyphenated `1-1/8`) or decimal inches. The classes are those the service gives the size on the
face's side (class 1 for UNC and UNF from 1/4 in only); one of the other side is refused.

## Other series

The service reads each family's own spellings, such as `1/4 BSW` or `1/4-20 BSW`, `7/32 BSF`,
`2BA`, `G 1/2`, `R 1/2`, `Rc 1/2`, `Rp 1/2`, `1/2-14 NPT` or `1/2 NPT`, `1/8-27 NPTF`, `Pg 9`,
`Tr 20x4` or `Tr20x4`, `1/2-10 ACME`, `1/2-10 Stub ACME`, `S20x4`, `2.5-8 BUTT` and the knuckle
thread's `Rd 40 x 1/6`. See [tapped holes](thread-catalogue.md) for the series a hole takes and the
drills.
