# The named parts

These parts go with the [contract](contract.md). The words have the same meanings as there.

If a line does not say something else:
- The thickness is 2 mm, the inside radius is 3 mm, and the gap is 1 mm.
- There are no reliefs.
- The metal is on the inside of the surface.
- Sizes are in mm. Volumes are in mm³. A volume is correct if it agrees to 0.001 %.

"By hand" is calculated from the contract alone. "Main" is what version 0.73.0 gave on 2026-12-26.

## Parts main's engine has to fail

If main's engine passes one of these, the test is wrong.

| Part | Rule | By hand | Main |
|---|---|---|---|
| Closed tube, radius 30 mm, 100 mm long | Rule 7 | 36,442.47 mm³ | 36,249.14 mm³: it slits the tube, and nobody asked for that |
| Same tube, stored from its inside face | 4.6 | 36,442.47 mm³ | 36,235.33 mm³ |
| Same tube, a 16 x 16 mm window at every 15° around it | 4.1 | 35,904.70 mm³ each | 35,711.36 mm³ from 30° to 330°, refused at 345°, 0° and 15° |
| Same tube, a slanted slit 2 mm wide through one side. Its middle line goes from 20 mm left and 30 mm below the tube to 20 mm right and 110 mm up. Tool at any angle | 4.1 | 35,891.13 mm³ | refused |
| Same tube and slit, then a 16 x 16 mm window straight through that side, centered 50 mm up. Then the same in the other order | 4.3 | 35,426.84 mm³ | refused, in both orders |
| Cube corner: three 100 x 100 mm panels, all three edges are bends | Rules 3, 7 | 57,746.58 mm³ | refused: it cannot unroll |
| Cone, radius 30 to 20 mm, 100 mm high | Rule 1 | 30,315.98 mm³ | 30,123.31 mm³ |
| Cone, radius 30 to 29.999 mm | 4.8 | 36,441.85 mm³ | refused |
| Ball, radius 30 mm | Rule 1 | 21,145.01 mm³ | refused |
| Ring like a doughnut: 40 mm from its center to the middle of the tube, tube radius 12 mm | Rule 1 | 34,741.01 mm³ | refused |
| Angle 100 x 50 mm, 60 mm wide, a hole of radius 2 mm square through its bend | Rule 5 | 17,518.20 mm³ | refused |
| Tray 100 x 60 x 30 mm, corners ripped | Rule 3 | 27,555.68 mm³ | 27,435.74 mm³: it cuts a square from each corner, and nobody asked for that |

## Parts that any engine must get right

| Part | Rule | By hand | Main |
|---|---|---|---|
| Plate 100 x 60 mm | Rule 1 | 12,000.00 mm³ | right |
| Same plate, a 20 x 20 mm hole | Rule 5 | 11,200.00 mm³ | right |
| Plate 100 x 60 mm with a 20 mm flange on a 100 mm edge, with three different bend curves | 4.7 | 15,256.64 mm³ each | right, with K 0.25, 0.44 and 0.5 |
| Angle 100 x 50 mm, 60 mm wide | Rule 2 | 17,553.98 mm³ | right |

## Parts that main's engine was not run on

| Part | Rule | By hand |
|---|---|---|
| Plate 100 x 60 mm with a vertex that a person put on a 100 mm edge, 40 mm from a corner | Section 8, from Rule 1 | 12,000.00 mm³. That edge has two rims, and each other edge has one |
| Plate 100 x 60 mm. A cut across the full plate leaves a strip along a 100 mm edge. Then a window 20 mm wide leaves a strip beside that edge. Both times the strip is 0.005 mm wide, then 0.02 mm | Section 2, "One number" | the strip of 0.005 mm is gone. The strip of 0.02 mm stays |
| Cube corner, a rod of radius 2 mm square through the middle of each bend | Rule 5 | each hole is 6.667 mm wide on the outside, measured straight across, and removes 35.78 mm³ |
| Angle whose panels are drawn with a 45° side across the bend, its end marked "follows" | Rules 2, 4 | 1 mm from the sharp edge, the side is 38.66° around the bend |
| Same side on the flat | Rules 7, 8 | that point is 2.522 mm from the start line, into the bend |
| Square angle, then a 45° tool straight down through the bend. The plate gets narrower away from the edge | Rule 5 | 38.66° around the bend, the side is 3.13 mm along the bend from where the tool crosses the sharp edge |
| Square angle, panels 100 and 50 mm long, 60 mm wide. A level tool takes everything below 2.5 mm, and with it the edge of the bend | Rule 5 | what is left of the round stays bent: 30° of it. 5,651.33 mm³ |
| Same, the tool takes everything below 0.5 mm | Rule 5 | the edge stays, so the bend stays: 64.16° of its round. 5,937.49 mm³ |
| Same, everything below 2.5 mm, but only for 31 of the 60 mm along the bend | Rule 5 | the bend stays. Above the cut, there is still 30° of its round: 11,404.28 mm³ |
| Same, both panels divided by a seam at 30 mm | 4.5 | the same part: 11,404.28 mm³ |
| Square tube 40 x 40 mm, 100 mm long, all measured on the outside, a bend on each of its four edges. A slot square through one bend, from 30° to 60° of its round, along all 100 mm | Rule 5, 7.7 | one piece, and both sides stay bent: 28,607.67 mm³. The warning says that 100 of the 100 mm are not held |
| Same, the slot is only 99 mm long | Rule 5, 4.8, 7.7 | 28,611.86 mm³. The warning says 99 of the 100 mm |
| Tube 100 mm long, surface on its inside face, radius 50 mm at one end and 50 + 0, 0.02, 0.1, 0.5 and 2 mm at the other | 4.8 | 64,088.49, 64,101.06, 64,151.35, 64,403.44, 65,357.94 mm³ |
| Closed tube, radius 30 mm, 100 mm long, a rod of radius 8 mm square through one side, at every 15° around it | 4.1 | 36,021.60 mm³ each |
| Same tube, a 16 x 16 mm window, then a slit 1 mm wide along its whole length | 7.4 | no flat until the slit. Then 181.177 x 100 mm, with a window of 16.806 x 16 mm in it |
| Plate 100 x 60 mm with a 20 x 20 mm hole and a separate block beside it, then a 20 mm flange | 7.4, 4.9, Rule 8 | 14,456.64 mm³. The flat is 100 x 75.872 mm with the hole in it, 7,187.17 mm² |
| Panel along y = x²/(100 mm), x from 0 to 50 mm, 40 mm high, metal on the hollow side | Rule 1 | 4,528.34 mm³, flat 56.604 mm long |
| Same, two rods of radius 5 mm straight through along y, at x = 15 mm and at x = 36 mm, 20 mm up. One cut after the other | Rule 5 | 4,127.58 mm³ |
| Rip between two panels at 90°, gap 0.5 mm | Rule 3 | each panel stops 2.354 mm from the sharp edge |
| Two flanges at a corner, no shared edge, each set back 1 mm | Rules 3, 6 | refused: metal in the same place, 1 x 1 mm along the corner |
| Same, set back 1 and 2.5 mm | Rule 3 | both flanges stay as drawn, 0.5 mm apart. A tear 1 mm wide separates their bends |
| Plate 60 x 60 mm, the same two flanges 25 mm high, set back 0 and 2.5 mm | Rule 3 | 12,162.29 mm³. Both flanges stay as drawn, 0.5 mm apart, with the same tear between their bends |
| Two flanges in line, 0.3 mm apart | Rule 3 | both stay as drawn, 0.3 mm apart |
| Floor 60 x 50 mm, two walls 40 mm high bent up from one 50 mm edge by 90° and by 60°, each 25 mm long. They share only a corner | Rule 3 | 9,724.45 mm³. The walls stay as drawn. A tear 1 mm wide between their bends goes straight to the start lines |
| Same, one wall 90° up and the other 90° down | Rule 3 | 9,815.75 mm³, with the same tear |
| Same, both up, by 90° and by 80° | Rule 6 | refused: the walls touch at the corner that they share |
| Plate 100 x 60 mm, two 20 mm flanges in line on a 100 mm edge, each 50 mm long, a rip between them | Rule 3 | 15,214.07 mm³. The slit is 1 mm wide and goes to the start line |
| Channel, inside radius 4 mm, with an end plate that stops inside it, whole lap to the floor and to the wall | Rule 3 | the corner of the end plate has a radius of 3 mm, one gap from the round |
| A flange 30 mm long in the middle of a 100 mm edge, no relief in the sheet rule | Rule 4 | nothing is cut: the bend and the plate stay connected at both ends |
| Same, a rectangular relief 1.5 mm wide and 0.5 mm deep | 3.3 | a slot 1.5 mm wide beside each end. It goes 0.5 mm past the start line |
| Bend 20 mm long. Its wall gets 1 mm wider at each end for each 1 mm of height, up to 12 mm, and is 40 mm high. The plate is 60 mm deep and goes on 0.5 mm past each end of the bend. No marks. The metal inside, then outside | Rules 3, 4 | 5,588.19 mm³, then 5,760.92 mm³. Past the ends of the bend, both panels stop as at a rip. Past the plate, the wall keeps all metal that is one gap or more from it |
| Plate with corners at (-20, 0), (80, 0) and (60, 40) mm. A wall 20 mm high on its slanted edge, with a rip. A flange 20 mm high at y = 0, from x = 0 to 50 mm, with rectangular reliefs 2 mm wide and 3 mm deep | 3.3, Rule 3 | 8,194.27 mm³. The slot at x = 0 runs into the rip. The point of the plate is loose: 35.68 mm². With the wall, there are three pieces |
| Strip of a tube, radius 30 mm outside, 20 mm high. It goes around three times and climbs 25 mm for each turn. The same going down | 7.8, Rule 7 | 21,865.48 mm³. Each side is one cylinder. The flat covers 10,932.74 mm². Its long sides are 551.76 mm |
| Closed tube, radius 30 mm, 100 mm long, cut 1 mm wide, measured along the tube, on a line that climbs 40 mm for each turn, from one end to the other. The same going down | 7.8, Rule 5 | 35,531.41 mm³. One strip is left. Each side is one cylinder |
| Rip between a tube of radius 20 mm and a lid at 45° | Rule 3 | 6.13 mm back on one side, 1.37 mm on the other |
| Rip between a tube of radius 6 mm and a lid at 45° | Rule 3 | no metal is nearer than 1.00 mm. The widest gap is 1.10 mm |
| Box 60 x 40 x 20 mm with rounded corners, open at the bottom, and a flat lid on it. The outside radius of the corners is 4 mm, then 2.5 mm. The metal is inside. Seams join the flat walls to the round corners. A rip goes all around, between the lid and the walls | Rule 3 | 10,235.25 mm³, then 10,327.75 mm³, each in two pieces. With the radius of 4 mm, both panels stop 2.71 mm from the sharp edge all around. With the radius of 2.5 mm, the corners of the lid are sharp, and the walls stop 2.67 to 2.71 mm from the sharp edge |
| Tray 82 x 88 mm, inside radius 2 mm, gap 2 mm. All four walls turn 70°, so they lean out. Measured along the wall, they are 13.1 mm high at y = 0, 17.7 mm at x = 82 mm, 18.2 mm at y = 88 mm and 16.5 mm at x = 0. The corners are rips. On the wall at y = 88 mm, a return 30.3 mm long turns 135° back over the tray. It goes from x = 2 to 80 mm at the bend and from x = 6 to 76 mm at its end | Rules 3, 6 | 26,785 mm³, to within 1 mm³, in one piece. Each wall stops 3.12 mm from the sharp edge. A taller wall goes on past the top of the lower one and loses only the metal that is nearer than one gap to it. The end of the return is 0.48 mm above the plate, and that is allowed |
| Tray corner, one bend of radius 3 mm and one of radius 8 mm | Rule 3 | between the two bends, no metal is nearer than 1.00 mm. The widest gap is 1.04 mm |
| Tray with six sides, corners ripped, inside radius 0.98 mm, then 1.02 mm | 4.8, Rule 2 | no loose metal in a corner, both times |
| Lap with a shelf of 50 %, at turns of 20°, 44° and 120°, with gaps of 0.5, 1 and 2 mm | 3.1 | the shelf is 0.176, 0.404 and 1.155 mm, for each gap |
| Lap with a shelf of 1 mm and 50 %, at turns of 60°, 90° and 120° | 3.1 | the shelf is 0.577, 1 and 1 mm |
| Rip that starts at a turn of 90° and ends where the panels do not turn, with a whole lap, then with a shelf of 1 mm and 50 % | Rule 3, 3.1 | both are made. At that end, each is a slit 1 mm wide, on the side of the panel that stops |
| Rip 60 mm long, a shelf of 1 mm and 50 %, the lap changes sides at 20 mm and at 40 mm, at turns of 45°, 90° and 135° | 3.1 | straight lines and square corners. At each change, the two panels that continue are 1 mm apart |
| Same at 90°, with a space of 0.2 mm typed for each change | 3.1 | the two panels that continue are 0.2 mm apart there. The rest does not change |
| Same at 90°, the lap ends at 20 mm, and the rip has no lap after that | 3.1 | the panel that continues ends at 19.5 mm, and the other one stops as far back as at the lap until 20.5 mm |
| The same changes on the rip that ends where the panels do not turn | 3.1 | the two panels are 1.00 mm apart along each part of the rip |
| One panel, 40 mm high, rolled along a curve that leaves a corner and comes back to it at 90°. The curve is a cubic with its control points at (0, 0), (120, 0), (0, 120) and (0, 0) mm. A rip where the panel meets itself | 1.2, Rule 3 | 13,009.42 mm³, in one piece. The same with the surface on its inside face |
| Same, with a whole lap. One end continues, then the other one | 1.2, Rule 3 | 13,205.27 mm³ each |
| Lid with corners at V = (0, 0, 0), A = (40, 0, 0), (0, 40, 0) mm and B, 40 mm from V at 190°. Its metal is under it. Two flat walls under the lid meet on the edge from V to L, 40 mm from V along (-cos 30°, 0, -sin 30°). One wall has corners V, A, (40, 0, -20) mm and L, and the other one V, B and L. The metal of both is on the lid's side. All three edges are rips | Rule 3 | 5,273.78 mm³, in three pieces. Under the corner of the lid, the first wall keeps the metal that is one gap away from the lid: a horn of 1.90 mm² |
| Tray corner, both bends of radius 3 mm, then one of 3 mm and one of 8 mm, with a whole lap, then with a shelf of 1 mm and 50 % | Rule 3, 3.1 | the lap goes down to the plate, and the nearest metal is 1.00 mm along it. The shelf becomes nothing where the start lines cross |
| Same, the lap changes sides on the wall | Rule 3, 3.1 | one panel continues above the change. The other one continues below it, through the bends |
| Plate 60 x 60 mm with a wall 20 mm high on two edges that meet, all measured on the outside. A partial lap where the walls meet, with a shelf of 1 mm, and only a tear at the corner. Then a 10 x 6 mm hole square through the wall that stops, away from the bend and the lap | 3.1, Rule 5 | 10,953.19 mm³ before the hole, 10,833.19 mm³ after it. On the flat, the outline stays the same, there is one hole, and the area is 60.00 mm² less |
| Flat panel with a rolled panel after it. Change the seam between them to a rip | Rule 3 | a slit 1 mm wide. Each panel stops 0.5 mm from the seam |
| Tray with round reliefs, fixed diameter 6 mm, with two different bend curves | 4.7, 3.4 | nothing moves outside the reliefs |
| Same, round reliefs at scale 1 | 3.4 | the diameter is 8.304 mm on the blank |
| Plate 40 x 30 mm, then a seam and a panel rolled up from it, radius 5 mm on the drawn side, metal on the inside, turned 270° | Rule 6, 4.5 | 3,530.97 mm³. Its end is 3 mm above the plate |
| Same, turned 350° | Rule 6 | refused: the end of the rolled panel is in the plate. The message names both |
| Panel rolled as a spiral that opens 1.5 mm for each turn | Rule 6 | refused: metal in the same place. Both places are on the one panel |
| Whole lap at 90°. A cut takes a hole out of the lap, between the sharp edge and the inside face of the other panel | 9.6 | stored from its outside, the cut is made. Stored from its inside, it is refused |
| Same, the cut goes on through the end of the lap | 9.6, 4.6 | made in both |
| Tray with square reliefs, fixed side 6 mm, then at scale 1 | 3.4 | the sides of the square are along the bends |
| Two flanges in line with a square relief between them, fixed side 6 mm, then at scale 1 | 3.4 | the square stands on a corner. At scale 1, it goes from one start line of the bends to the other |
| Tray 100 x 26 x 30 mm with round reliefs, fixed diameter 28 mm | 9.7 | refused: the reliefs take the full edge of the bends at the short sides |
| Saddle z = k · x · y, with k = tan 5° / 50 mm, x from -90 to 90 mm, y from -50 to 50 mm, metal on either side. The slot is in the surface: x from -5 to 5 mm, y from -10 to 50 mm | Rule 7 | 34,992.50 mm³. On the flat, the slot is 9.350 mm wide at its open end and 9.996 mm at its closed end. The long edge with the slot is 179.876 mm, and the other one is 180.549 mm. The average stretch is 0.050 % (two separate programs) |
| A ball's shell of 58 to 60 mm, a rod of radius 10 mm through both sides | Rule 5 | 86,185.17 mm³ left |
| The pumpkin, one slice, 1.2192 mm thick. Its drawn face is not in this folder yet | Rules 1, 7 | 11,100.83 mm³. The flat covers 9,105.02 mm². The average stretch is 0.030 % and the largest is 0.19 % (two separate programs) |
| Half of a ball, radius 30 mm | Rule 7 | no flat: it must stretch much more than 2 % |
| Closed hoop, radius 1000 mm, 30 mm wide | Rule 7 | no flat until somebody cuts it. A flat ring is wrong, also if it stretches only 1.5 % |
| Belt around the middle of a ball of radius 200 mm, 6 mm wide, then the same belt 1° higher | Rule 7, 4.8 | no flat until somebody cuts it, both times. The rims turn 0° and 6.3° |
| Belt that is narrower in its middle: radius 200 mm there, curved out with radius 200 mm, 6 mm wide | Rule 7 | no flat until somebody cuts it |
| Band around the same ball at 45°, 6 mm wide | Rule 7 | the rims turn 255°, so the flat is a ring, with radii 143.698 mm and 137.728 mm. The average stretch is 0.359 %. The largest is 0.623 % (two separate programs) |

Each part is also tested in these ways. The part must stay the same each time:
- Turn it. Move it. List its panels in another order. Store it from its other side, with each vertex at the same place
  along its edge (4.6).
- Divide a panel with a seam, with the same surface on both sides. Write a panel as a free-form surface.
- Build it with another part beside it.
- Add a later step in another place on the part. Only the metal of that step can change.

On each part, no rim is divided except where section 8 divides it.

After each step, the flat is compared with the solid. h0witzer keeps other parts back.
