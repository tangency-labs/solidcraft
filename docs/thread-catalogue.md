# Tapped holes

A tapped hole's thread is read by the same thread service as every thread in a design (the
kernel's thread catalogue, solidcore's `threads` module; [Threads](threads.md)): the Hole tool
takes a thread of any series that has an internal side, its sizes the service's, and drills it
with the service's drill. There is no separate tapped-hole table. The hole saves its `thread`
designation as the service reads it (`M6`, `M8x1`, `1/4-20 UNC`, `1/4-32 UNEF`, `3/8-20 UN`,
`0.390-27 UNS`, `1/4 BSW`, `G 1/4`, `Rp 1/4`, `Rc 1/4`, `1/4-18 NPT`, `Pg 9`, `Tr 20x4`) and its
class as `thread_class`.

Internal units are millimetres. An inch thread's diameters are its inch values times 25.4,
unrounded; its pitch is 25.4 divided by threads per inch. Numbered screw sizes are nominal screw
diameters (`#10` is 0.190 in), not numbered drill diameters. Pipe fractions are nominal labels:
G 1/4 has a basic major diameter of 13.157 mm, not 6.35 mm.

## Series a hole takes

The Hole window's Series list offers the series of the catalogue that have internal threads,
grouped as the catalogue groups them, and its Size list the series' sizes. A thread is made on the
sides its tolerance classes are for: an R thread (ISO 7-1's external taper thread) is a shaft's,
and its hole is Rc (BSPT's sizes are listed by their R thread; a hole takes them as Rc); Rp, Rc
and the STI insert holes are a hole's; a thread whose standard gives no class (Square, BA, the
metric buttress, Pg, the knuckle thread) is made both ways. A designation naming an external-only
thread is refused, naming the hole's (`R 1/2`: a hole takes `Rc 1/2`). A knuckle thread is only
listed, never modelled: its round form is no polygon.

## The drill

The hole is drilled with the service's drill for the thread, the first of:

1. the federal handbook H28's (1969) drill for classes 1B and 2B, appendix A3 table A3.1, that
   leaves nearest 75% of thread, the first the table lists on a tie: 1/4-20 UNC No. 7, 0.2010 in,
   5.1054 mm; 1/4-28 UNF No. 3, 0.2130 in, 5.4102 mm; #10-32 UNF 0.1590 in, 4.0386 mm;
2. ISO 2306's drill from its tables (M8: 6.8 mm; G 1/2: 19 mm; an R thread the drill of the Rp
   thread of its size), or the Pg rule's;
3. for any other ISO metric size, ISO 2306's rule, the diameter less the pitch rounded to 0.1 mm
   from 0.5 mm (M7x0.9: 6.1 mm);
4. else the internal thread's minor diameter, of its basic groove, to 0.001 mm; a taper thread's
   at the small end of the external thread, its gauge length from the gauge plane (1/2 NPT: E0
   less h, 17.813 mm).

The Hole window shows an inch size's drill in inches and its millimetres in the field's tooltip.
These are starting drills for cutting taps, not form taps: material, depth, tolerances, drilling
accuracy and the tap maker's guidance still decide the drill, and the command's `diameter` chooses
another.

## Choosing another drill

The drilled hole is the internal thread's minor diameter, so a drill is accepted within that
diameter's limits, as the thread service gives them: those of the hole's tolerance class where it
has one (M8 6H: 6.647 to 6.912 mm, ISO 965-1; 1/4-20 UNC 2B: 4.9784 to 5.2578 mm, ASME B1.1); with
no class, from the basic minor diameter D1 to the standard's tap drill (M8: 6.647 to 6.8 mm, ISO 724
and ISO 2306); for a taper thread, from its drill, the minor diameter at its small end, to its minor
diameter at the gauge plane (Rc 1/2: 17.806 to 18.631 mm, ISO 7-1). A smaller drill would leave the
tap cutting inside the thread's minor diameter; a larger one leaves the thread out of its limits. The
field's tooltip gives the minor diameter and the range. A new size takes its own drill again. A
tapped hole of a design saved before these drills keeps the drill it was saved with while it keeps
its size, even one outside this range ([Threads](threads.md), Drills).

Tapped holes create the physical pilot bore and the thread, listed (cosmetic) or, with `modeled`,
cut into the wall as the Thread command cuts a modelled thread: the wall is first set to the
thread's minor diameter (the middle of the class's limits with a class, else the basic one; a
taper thread's wall stays as drilled), then the service's groove is cut there: the entry is where
it starts, and towards the bottom it stops square at the thread depth, clear of a blind hole's
bottom, or fades out (`ease_out`, ISO 3508). A taper thread is one taper from the entry: its first
wall only.

## Classes

A tapped hole can save its thread's tolerance class (`thread_class`) for drawings. It doesn't
change the drill; a modelled thread is made at the middle of the class (its wall and its groove).
The class is one of the internal classes the service gives the
thread, as written: ISO metric the recommended classes of ISO 965 its tables give (`4H`, `5G`,
`5H`, `6G`, `6H`, `7G`, `7H`, `8G`, `8H`), Unified `2B` and `3B` and, for UNC and UNF from 1/4 in,
`1B`, Acme `2G` to `4G` and from 1/2 in `2C` to `6C`. A class written in the designation
(`1/4-20 UNC-2B`) is the hole's class too. A class the thread does not take is refused, naming
those it does: 1B on 1/4-32 UNEF reads "`1/4-32 UNEF` in a hole takes class 2B or 3B, not 1B". A
pipe thread's one internal tolerance is no class to choose, and a thread whose standard gives no
class takes none. The Hole window shows the minor diameter limits the service gives the class
(1/4-20 UNC 2B: 4.9784 to 5.2578 mm), as a guide: a drill is checked against its own range above.

## Trial

On a small plate, open Hole, choose Tapped, then switch Series between ISO metric coarse, ISO
metric fine, UNC, UNF, UNEF, UN constant pitch, UNS, BSPP (G), BSPT (R, Rp, Rc), NPT, Whitworth
BSW and Trapezoidal. Try M8, M8x1, M7x0.9, 1/4-20 UNC, #10-32 UNF, 1/4-32 UNEF (classes 2B and 3B),
3/8-20 UN, 1/4 BSW, G 1/4, Rp 1/4, Rc 1/4 and 1/4-18 NPT, listed and Modeled, with the End Square
or Fade. Check the displayed drill, create the hole, save, reopen and check the designation and
bore.
