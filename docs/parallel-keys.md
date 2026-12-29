# Parallel key sizes

A parallel key locks a pulley, a gear or a coupling to a shaft. The key sits half in a slot cut
along the shaft, the **keyseat**, and half in a slot cut along the bore of the hub, the
**keyway**. The Keyway feature (`keyway.insert`) cuts either slot, or both, from a key size.
SolidCraft keeps the sizes in one finite table, `crates/doc/src/key_sizes.rs`; this page says
where its numbers come from and how they are read. Internal units are millimetres.

This is the only table of key sizes in SolidCraft. A window that needs the keyway of a bore, such
as one for gears (pull request #22278 has a small table of its own for gear bores), reads its sizes
here.

## Sources

The sizes are DIN 6885-1 (*Passfedern, hohe Form*). ISO/R 773:1969 and BS 4235-1:1972 give the
same series of sizes for shafts over 6 mm and up to 500 mm. The numbers are facts from these
published standards, typed from the printed standard. No CAD product's library is used.

## How a size is read

- Each size is for the shafts **over** its first diameter and **up to and including** its second.
  A 22 mm shaft takes a 6x6 key, and a shaft a hair over 22 mm an 8x7 key.
- A diameter between two sizes is never interpolated.
- The table has no size for a shaft of 6 mm or less, or over 500 mm. A Keyway on such a shaft
  needs its width and depths given.
- A size is called by the key's width and height: `8x7`. The name can be written `8 x 7`, `8X7`
  or `8×7`.
- With no size named, the Keyway takes the size of the shaft's diameter, else the bore's, and
  takes it again at every rebuild. A size named stays. Where the diameter is not one the named
  size is for, the Keyway is still cut, and its warning names the size for that diameter.

## Columns

| Column | Meaning |
|---|---|
| over, up to | The shaft diameters the size is for (mm). |
| b x h | The key's width and height (mm). The width is the width of both slots. |
| t1 | The keyseat's depth, in from the shaft's surface (mm). Its floor is `d − t1` from the opposite side of the shaft. |
| t2 clearance | The keyway's depth, out from the bore, for a key that slides in the hub (mm). Its floor is `d + t2` from the opposite side of the bore. |
| t2 interference | The keyway's smaller depth for a key driven in tight (mm). |
| l | The shortest and the longest key of the size (mm). The standard gives them for shafts up to 130 mm only. |
| r | The least and the most radius at the bottom of the slots (mm). |

Key lengths are made in this series (mm): 6, 8, 10, 12, 14, 16, 18, 20, 22, 25, 28, 32, 36, 40,
45, 50, 56, 63, 70, 80, 90, 100, 110, 125, 140, 160, 180, 200, 220, 250, 280, 320, 360, 400. A
keyseat with round or square ends whose length is not in the size's range, or not in this series,
gets a warning that names the nearest length of the series in the size's range.

## The table

| over | up to | b x h | t1 | t2 clearance | t2 interference | l | r |
|---|---|---|---|---|---|---|---|
| 6 | 8 | 2x2 | 1.2 | 1.0 | 0.5 | 6 to 20 | 0.08 to 0.16 |
| 8 | 10 | 3x3 | 1.8 | 1.4 | 0.9 | 6 to 36 | 0.08 to 0.16 |
| 10 | 12 | 4x4 | 2.5 | 1.8 | 1.2 | 8 to 45 | 0.16 to 0.25 |
| 12 | 17 | 5x5 | 3.0 | 2.3 | 1.7 | 10 to 56 | 0.16 to 0.25 |
| 17 | 22 | 6x6 | 3.5 | 2.8 | 2.2 | 14 to 70 | 0.25 to 0.4 |
| 22 | 30 | 8x7 | 4.0 | 3.3 | 2.4 | 18 to 90 | 0.25 to 0.4 |
| 30 | 38 | 10x8 | 5.0 | 3.3 | 2.4 | 20 to 110 | 0.25 to 0.4 |
| 38 | 44 | 12x8 | 5.0 | 3.3 | 2.4 | 28 to 140 | 0.25 to 0.4 |
| 44 | 50 | 14x9 | 5.5 | 3.8 | 2.9 | 36 to 160 | 0.4 to 0.6 |
| 50 | 58 | 16x10 | 6.0 | 4.3 | 3.4 | 45 to 180 | 0.4 to 0.6 |
| 58 | 65 | 18x11 | 7.0 | 4.4 | 3.4 | 50 to 200 | 0.4 to 0.6 |
| 65 | 75 | 20x12 | 7.5 | 4.9 | 3.9 | 56 to 220 | 0.4 to 0.6 |
| 75 | 85 | 22x14 | 9.0 | 5.4 | 4.4 | 63 to 250 | 0.7 to 1.0 |
| 85 | 95 | 25x14 | 9.0 | 5.4 | 4.4 | 70 to 280 | 0.7 to 1.0 |
| 95 | 110 | 28x16 | 10.0 | 6.4 | 5.4 | 80 to 320 | 0.7 to 1.0 |
| 110 | 130 | 32x18 | 11.0 | 7.4 | 6.4 | 90 to 360 | 0.7 to 1.0 |
| 130 | 150 | 36x20 | 12.0 | 8.4 | 7.1 | | 1.2 to 1.6 |
| 150 | 170 | 40x22 | 13.0 | 9.4 | 8.1 | | 1.2 to 1.6 |
| 170 | 200 | 45x25 | 15.0 | 10.4 | 9.1 | | 1.2 to 1.6 |
| 200 | 230 | 50x28 | 17.0 | 11.4 | 10.1 | | 1.2 to 1.6 |
| 230 | 260 | 56x32 | 20.0 | 12.4 | 11.1 | | 2.0 to 2.5 |
| 260 | 290 | 63x32 | 20.0 | 12.4 | 11.1 | | 2.0 to 2.5 |
| 290 | 330 | 70x36 | 22.0 | 14.4 | 13.1 | | 2.0 to 2.5 |
| 330 | 380 | 80x40 | 25.0 | 15.4 | 14.1 | | 2.0 to 2.5 |
| 380 | 440 | 90x45 | 28.0 | 17.4 | 16.1 | | 2.0 to 2.5 |
| 440 | 500 | 100x50 | 31.0 | 19.5 | 18.1 | | 2.0 to 2.5 |

## How the transcription is checked

The tests in `crates/doc/src/key_sizes_tests.rs` hold each row to what a key and its two slots
must be, so a number typed wrong breaks a test:

- The sizes follow one another with no gap from 6 mm to 500 mm, and each is wider than the last.
- The two slots together are deeper than the key is high by the play the standard leaves over the
  key's back: 0.2 mm for keys up to 3 mm wide, 0.3 mm from 4 to 16 mm, 0.4 mm from 18 to 90 mm,
  and 0.5 mm for the 100x50 key.
- With the interference depth, the two slots are less deep than the key is high by 0.3 mm for
  keys up to 6 mm wide, 0.6 mm from 8 to 32 mm, and 0.9 mm from 36 mm on.

## Left out

- The slots are cut with a sharp bottom. The root radii are data only.
- The tolerances of the slots' widths (P9, N9, JS9) and depths are not modelled.
- Inch keys (ASME B17.1). They can follow once a design can choose its standard (#40773).
- Thin parallel keys (DIN 6885-3), Woodruff keys, taper keys, and the forms of DIN 6885-1 that are
  drilled or tapped for a retaining screw.
- A keyseat on a cone, and a keyway that stops inside the bore.
