# The sheet metal contract

This page tells what a sheet metal part is. It also tells how anyone can check that an engine makes one. It comes from
#6748. An engine that makes the solid from the flat cannot meet it.

If this page disagrees with old code, an old test, a comment, a plan or an agent, this page is right.

The eight rules in section 2 are the contract. Section 3 defines what the rules need. Section 8 shows what follows from
them. If any other line disagrees with a rule, the rule is right. The only exception is section 9: until a line there is
covered, it comes before every other line.

The sentences are short, with one point in each. Each word in this table has only one meaning.

| Word | Meaning |
|---|---|
| Panel | One area of the surface |
| Edge | The line where a panel stops. Two panels that stop at the same line share that edge |
| Vertex | A point where edges meet |
| Fiber | The straight line through the metal at one point of the surface. It is square to the surface and one thickness long, on the metal's side |
| Middle | Halfway through the metal |
| Face | The wide side of the metal |
| Rim | The thin side of the metal |
| Turn | The angle that one panel is bent from the other. Two panels in one plane have no turn |
| Bend | A joined edge where the panels turn |
| Round | The curved metal of a bend |
| Start line | The line where a round starts in a panel |
| Strip | The part of a panel between its sharp edge and the start line. It is only drawn. The round replaces it |
| Inside, outside | The panels turn toward the inside. The outside is the other side |
| Seam | A joined edge where the panels do not turn, such as where a flat panel becomes a rolled panel |
| Rip | An edge that is apart |
| Lap | A style of rip. One panel continues, and the other panel stops one gap before it. It is a **whole lap** or a **partial lap** |
| Shelf | How far the panel that continues goes past the line where the two inside faces meet. The other panel rests on it when the gap is closed |
| Tear | The opening between two bends that run into each other |
| Gap | The space that a rip leaves between two panels, or a tear leaves between two bends |
| Relief | A cut at a vertex that somebody asked for |
| Corner style | What is done where two or more bends meet: only a tear, or also a round or square relief |
| Sheet | All the panels that shared edges connect, and their metal |
| Sheet rule | The thickness, bend radius, gap, corner style, reliefs and stretch limit of a part |
| Blank | The part before it is bent |
| Flat | The shape of the blank, as the engine gives it |
| Bend curve | The curve in Rule 8. It gives the length of a bend on the blank |
| Refuse | Do not make it, and give the reason. The part stays as it was before |

![The words](the-words.png)

## 1. What a part is made of

1. **A surface.** The part is one surface in 3D space, with sharp edges. The metal is on one side of it. The surface is
   made of panels. A panel can have any shape: flat, rolled, conical, or curved in both directions.
2. **Edges.** An edge that two panels share is joined or apart. So is an edge where a panel meets itself. All other
   edges are free. The metal stops there.
   - A joined edge is a **bend** if the panels turn there. If they do not turn, it is a **seam**.
   - An edge that is apart is a **rip**. It can have a whole lap or a partial lap. The mark tells which panel continues,
     or which side if a panel meets itself. For a partial lap, it also gives the shelf (3.1).
   - A seam shows where one surface stops and the next one starts, such as the start and the end of a rolled panel. A
     person can change a seam to a rip. It cannot be a bend, because the panels do not turn there.
   - An edge is there only if the surface has it. If a join merges two panels, no edge is left between them. If the edge
     stays, it has a mark, also if both of its sides are the same surface, such as one plane. It is then a seam or a
     rip.
   - The line where a closed surface starts, such as on a tube, is not an edge.
3. **Vertices.** If one bend ends at a vertex, the vertex has a mark: **stops** or **follows**. If two or more bends
   meet, the vertex has a corner style. A vertex can also ask for a relief.
4. **A sheet rule.** Each size in it, except the thickness, can also be typed for one place. It is then a mark on that
   edge or vertex.
5. **With no mark,** an edge is apart, a rip has no lap, and a bend stops. All sizes and reliefs come from the sheet
   rule. If it has no relief, there is none. A part is never refused because a mark is missing.
6. **Nothing else.** These are not the part: a 2D outline, a position on the flat, a list of cuts, a base panel, or a
   number that tells which panel came first.
7. **Any mark can be changed at any time,** also after cuts. A rip can become a lap or a bend, a gap can get another
   size, and a corner can get another style. The part is then built from the same surface with the new marks. Where a cut
   took the edge itself, there is no join left to change.

## 2. The eight rules

**The part**

**Rule 1. Metal**

- Each point of the surface has one fiber.
- The solid is all the fibers, and nothing else.

**Rule 2. Joined edges**

- If the panels turn, a round replaces the strip of both panels, along the full edge.
- The round is smooth with both panels. Its inside has the radius of the bend everywhere.
- Each point of a strip goes to the nearest point of the round.
- If the panels do not turn, the metal continues and nothing is replaced. In every rule, panels that a seam joins count
  as one panel.

**Rule 3. Edges that are apart**

- Both panels stop the same distance back, just far enough that no metal is nearer than one gap. Measure the distance
  along the middle of the metal, from the line where the two middles meet.
- Find the distance for each place by itself. Stop both panels that far back along the full rip. Use the smallest
  distance that leaves no metal at that place nearer than one gap.
- The gap is a minimum. It can be wider where the turn changes along the rip.
- **A whole lap** changes this. One panel continues to the outside face of the other panel. Its end is square, and no
  part of it goes past that face. The other panel stops just far enough that no metal is nearer than one gap.
- **A partial lap** is in 3.1. Where a lap changes, the space there can have its own size.
- A round is part of both of its panels. If a rip ends where two bends meet, it continues between their rounds, with its
  lap.
- Two bends on one panel that run into each other are also apart. Between them, the panel ends at their start lines.
- Past the end of a bend, its two panels are apart where both have metal.
- All other metal stays as drawn. Panels that do not share an edge do not change each other.

**Rule 4. The end of a bend**

- One bend can end where a panel continues. Then the mark on that vertex tells what the metal past the end does.
- **Stops:** the metal keeps the shape of its panel. It is connected to the bend where they touch.
- **Follows:** the metal curves with the bend, as far as the side of the panel or a vertex where the bend stops.
- If two or more bends meet, the corner style decides, and these marks are not used. Bends meet if they end at one
  vertex, or if they run into each other.

**Rule 5. Cuts**

- A cut removes each fiber that the tool goes into. It removes the full fiber.
- Nothing else moves, and nothing is added.
- A cut uses the metal as it is built, with its rounds, rips and tears.

**Rule 6. Refusals**

- Metal cannot be in the same place as other metal. It cannot touch metal that it is not connected to at that place.
- Refuse a part only for one of these reasons:
  - Metal is in the same place as other metal, or touches it.
  - No metal is left.
  - Section 9 says that the engine cannot do it yet.
- The message names both panels and tells where the problem is.

**The flat**

**Rule 7. The flat**

- The flat is the same surface, laid in a plane, at the depth where the metal keeps its length.
- Each length and angle on the flat is the same as on the part, at that depth.
- A panel can stretch only where the layer at that depth is curved in both directions. Then the total stretch is as
  small as possible.
- Closed metal that is nearer to a hoop than to a flat ring has no flat until a cut goes across it. The total turn of
  its rims tells which: a full circle on a flat ring, and none on a hoop. The line is at half a circle.
- If the metal must stretch more than the stretch limit, there is no flat. The limit is for the place that stretches
  most, not for the average. It is 2 % for now. It is low on purpose, and it can go up later.
- A part with no flat is still a part. The engine builds it and gives a warning. It refuses only the flat, the DXF and
  the list of bends.

**Rule 8. The length of a bend on the blank**

- This is the length around the bend: turn × (R + K × T), with the turn in radians. R is the inside radius and T is the
  thickness.
- K comes from the DIN 6935 curve: K = 0.325 + 0.25 · log₁₀(R/T). K is never less than 0 or more than 0.5.
- The depth in Rule 7 is K × T from the inside face. Bends and rolled panels use the same curve, with the inside radius
  at each place. If a panel is curved in both directions, use the smaller radius.
- Nobody types this length. There is no input for a K-factor or a bend deduction yet (9.8).
- h0witzer can replace the curve with a better published or measured model. It can also use the metal and the die. If R
  is large compared with T, it must also give K = 0.5.

**One rule for the engine.** The solid comes only from the surface, its marks and its sheet rule. The flat gives nothing
back.

**One number.** A length of less than 0.01 mm is zero.
- Metal that is nearer than that touches. A gap is never smaller than that.
- Two edges that are nearer than that are one edge. If nothing joined them, that edge is a rip.
- A tool that goes in less than that only touches.
- Metal that is nowhere wider than that is gone. Wider metal stays (7.7).
- The outline of a flat is correct to that. A flat that overlaps itself by less than that does not overlap.

## 3. What the rules need

1. **A partial lap.** The panel that continues goes past the line where the two inside faces meet, by the length of the
   shelf. Its end is square. The other panel stops as in Rule 3.
   - Measure the shelf on the inside face of the panel that continues, straight from the nearest point of that line.
   - The mark gives the shelf as a length, as a percentage, or as both. The percentage is measured on the same straight way.
     0 % is where it starts, and 100 % is where it comes to the end of a whole lap. With both, the shorter one counts at each
     place along the rip.
   - A shelf is never longer than a whole lap. It becomes shorter where the panels turn less. Where they do not turn, there
     is no shelf, and a lap of any kind is a slit on the side of the panel that stops.
   - A lap can be made along any rip, also between free-form panels.
   - **A lap that changes.** A vertex can divide a rip. Each part of the rip has its own mark, so a lap can end at the
     vertex or change sides there. Make each part as if it continued past the vertex. The change from one part to the next
     is a straight cut, along the plane through the vertex that is square to the edge. All corners are square.
   - **The space at a change** is one gap, or a size that is typed for that vertex. Each panel changes half of that space
     from the plane, on the side that leaves less metal. Only this size counts at a change. Do not round a corner or move a
     line to keep the gap of the rip.

   ![Laps](4-laps.png)

   ![A lap that changes sides](6-lap-changes-sides.png)
2. **Who marks an end as "follows".** Only two things do this: a cut, for the end that it makes, and a flange tool that
   makes the side of the flange continue the side of the plate.
   - No other tool changes this mark. Never calculate a mark from an angle, a distance or a shape.
   - If metal is moved, mirrored or copied, its marks go with it.
   - A tool that adds metal to a panel marks the edge between that metal and the panel as joined.
3. **A relief beside one bend** is a slot. It is for an end that stops where the metal continues.
   - The sheet rule or the vertex gives its width, and how far it goes into the panel past the start line.
   - The end of a slot is a rectangle or a full half circle, never a part of a circle. A full half circle starts on
     the start line or past it, so a round slot goes at least half its width past the start line. If a smaller depth
     is typed, cut it to half the width and show a message. The depth is measured along the panel, in the middle of
     the metal, on every kind of surface.
   - Cut the slot from the panel, never from the bend. The rest of that panel does not change.
4. **A relief where two or more bends meet** is round or square.
   - Its center is where the two bend lines cross. A bend line is the middle of the bend on the blank. It is half of the
     length in Rule 8 from the start line, into the bend. If the two bends are in one line, the center is on their bend
     line, at the vertex.
   - One corner of a square relief points at the place where the start lines cross. If the two bends are in one line, it
     points straight at their start line.
   - Its size is **fixed** or **scaled**. The sheet rule or the vertex tells which.
   - Fixed: the diameter of a round relief, or the side of a square relief, is typed.
   - Scaled: the size follows the bends. At scale 1, the relief just reaches the point where the start lines cross. At
     scale 1.5, it is 1.5 times as large.
   - Cut it from each panel and each bend that it reaches.
   - Two bends that meet share one relief. If three bends meet, cut one for each pair. Together they are one relief.
5. **Stretch.** At each place, square the two main stretches and add them. The total stretch is the sum of this over the
   surface, at the depth in Rule 8.
   - The average stretch is the square root of the total divided by the area. The engine gives the average and the
     largest stretch.
   - At a sharp corner where the outline turns inward, the largest stretch has no limit. Do not measure it nearer than
     one thickness to that corner.

![Stops or follows](3-stops-or-follows.png)

![The end of a bend](2-bend-ends-partway.png)

## 4. What must never matter

These lines all follow from the rules. They are tests. If you change one of these, the part stays the same:

1. **Where a closed surface starts.** Turn the cut around the tube, or turn the tube under the cut.
2. **Where the part is,** and how it is turned.
3. **The order** of a list or of picks, and the order of cuts.
4. **How a shape is stored.** A cylinder stored as a free-form surface makes the same metal.
5. **How it is divided.** A seam changes no metal, also inside one surface. It can only divide the faces.
6. **Which side is stored.** The same part can be stored from its inside or its outside. The fibers are the same from
   either side. To change the side, move each panel through the thickness, and keep each vertex at the same place along
   its edge. For a free-form surface, the kernel calculates the other side, so the two parts agree only to the tolerance
   of the kernel.
7. **The bend curve,** for the solid. The same surface makes the same solid with any curve. A tool can use the curve
   only to draw a size from the blank on the surface. Then the curve can move only the shape that this tool draws. It
   cannot move a rip or the rim of another panel.
8. **A small change.** A small change to the surface makes a small change to the part, at every size, and there is no
   new refusal. A tear, rip or relief starts when it becomes necessary: when two bends start to meet, when an edge
   starts to turn, or when two edges become one edge. That is not a jump.
9. **Other parts in the design, and later steps in another place.** A cut is the same if another part is beside the
   sheet. A hole stays when a flange is added in another place.

## 5. How it is checked

1. **The solid side cannot use the flat side.** The solid side is everything that runs before the flat: every tool, the
   cuts, the corners, the names and the solid.
   - It does not use the bend curve.
   - It does not lay metal out in a plane, under any name. This applies to a rolled panel, to two panels, and to a panel
     and its bend.
   - The only exception to these two lines is a size that a person gives on the blank (7.3).
   - The coordinates of a surface are only an address. Nothing is measured in them.
   - The compiler refuses a call from the solid side to the flat side. CI also deletes the flat side and makes every
     part again with every tool. Each solid must be the same.
2. **One way in, one way out.**
   - A tool takes the surface and gives back a surface.
   - One routine makes the solid from the surface, for every shape. There is no second builder.
   - That routine can ask a panel only two things: where a point is, and which direction is square to it.
   - Nothing before that routine replaces a surface with a simpler one, or records its kind.
3. **No silent loss.** The engine makes the part correctly, or refuses it and gives the reason. A refusal is a failure,
   unless Rule 6 asks for it. If the reason is metal that touches, the message must name two places that touch. The
   tests calculate that metal and check that it touches.
4. **Point by point.**
   - The tests calculate the fibers themselves, from the surface, its marks and the sheet rule. They share no code with
     the engine. They get only the solid, its names and its refusals from it.
   - They check points 0.02 mm to each side of every rim, hole, gap and tear: those that they calculate, and those that
     the engine made. The points are 1 mm apart or less.
   - They check the inside, the middle and the outside of the metal. They also check the bends.
   - They compare the volume. It must agree to 0.001 %.
   - They check that each name is on the correct panel or bend, and that each side is the correct kind of surface (7.8).
   - The points change in each run.
   - They check the flat in the same way, with lengths and angles measured along the metal.
5. **Every rule on every shape:** a plate, an angle, a tray, a cube corner, a tube, a cone, a ball, a ring and free-form
   panels. Use every tool, at many angles. [parts.md](parts.md) lists the parts and their sizes. h0witzer keeps other
   parts back. The builders see only whether those pass.
6. **Every rule must catch a wrong engine.** For each rule, there is an engine that is wrong on purpose. The rule must
   catch it. The builders do not write those engines. Main's engine is one of them. parts.md names the parts that it
   must fail.
7. **Only two things mark the end of a bend as "follows":** the routine that cuts a sheet, and a flange tool that
   continues the side of the plate (3.2).
   - CI runs every tool that can cut a sheet. It fails if a cut does not mark the end that it makes.
   - A missing mark is our error to correct. The part still builds. The person who uses the app gets no question and no
     refusal.

## 6. The answer key

1. **Where a correct number comes from.** Calculate it by hand from this page, or measure it on a real part. Never take
   it from a build, main's flat or an old test. The calculation is in the repo before the engine builds that part for
   the first time.
2. **If the new engine and an old test disagree,** calculate the part by hand. If the old test is wrong, remove it.
3. **What must still work:** saved designs open, names stay on their faces and rims, commands take the same inputs, and
   nothing crashes.
4. **Only h0witzer changes this page or its tests.** Such a change does nothing else. The builders get copies. The run
   that counts uses the originals, in a place where no builder can write.

## 7. Rules for the engine

1. **What is saved.** The engine saves only the surface, its marks and its sheet rule. CI saves each part in this way.
   Then it opens the part in a new program and builds it. Only a cut takes anything away from the saved surface. It takes
   the places where its tool goes into metal, and the places in a gap where the panel would have metal. If it takes the
   full edge of a bend, what is left of the round is saved as a rolled panel, with a seam at the start line. Rips, laps,
   bends, tears, slots, reliefs and gaps are made from the marks each time the part is built.
2. **The flat decides nothing on the 3D part:** no position, size, name or refusal. Only a size that a person gives on
   the blank is measured on the blank.
3. **Who can use the bend curve.** One function has the curve. It takes an angle, a radius and a thickness. It gives one
   length.
   - Only the flat, and the tools that take a size on the blank, can call it. Those tools are corner reliefs, corner
     breaks, bend notches, perforation past a bend, Fold and Jog. There are no others.
   - They use it to draw the size on the surface, before the solid is made. A corner relief is drawn on a copy for that
     build. It is never saved in the surface. The routine that makes the solid cannot call the bend curve.
   - A corner break or a bend notch is measured along the metal, around its own corner or bend. A part with no flat can
     have one too.
4. **The flat stays up to date.**
   - After each step, it shows the same metal as the solid: every panel, bend, rim and hole, and nothing else.
   - For each bend, it gives the bend line, the turn, the inside radius, and the direction as seen from a named side.
   - Some parts have no flat until a later step, such as a rip. After that step, the flat shows everything done to the
     part.
   - To save time, an engine can calculate again only what a step changed. The result must be the same as a new flat
     from the full surface. CI compares the two.
5. **When a step changes.** If an earlier step changes, make the cut again at the position of its tool in space. If a
   later step moves the metal, the hole moves with it.
6. **Names.** The parts of a panel keep the name of the panel. The naming engine of the app tells them apart. The sheet
   engine only reports which panel, edge or vertex each face and rim came from. It never reports a number or a position.

   Nothing is found, kept or chosen by a number or a place. That means no index, count, order or ordinal, also not one
   that a step defines. It also means no position, distance, direction, ray, nearest, first or largest. This holds for
   tie-breaks too. If the names do not find one thing, the step asks which one. The place of a tool in space (7.5) is
   its geometry. It is never used to find a panel or an edge.
7. **Warnings.** A warning never changes the part. If a shop cannot cut or bend it, build it and give a warning.
   Examples are:
   - a slot that is narrower than the laser can cut;
   - a finger that is thinner than the metal;
   - a flange that is too short for the press brake, or too short for its full round;
   - a part of a bend that the press brake cannot hold;
   - a bend that stops where the metal continues, with no relief. It will crack there.

   **What a press brake can hold.** It can hold a place on a bend only if the metal goes from one panel to the other there,
   with no rim between. This one line is for a hole, a slot and a cut of any other shape. The warning shows each part of
   the bend that is not held, and gives its length. The sheet rule can give the width of the die. Then the metal must also
   go half of that width to each side of the bend line, measured on the blank.

   One separate routine removes slivers. It works anywhere on a sheet, for a sliver from any cause. No bend, rip, tear,
   relief or cut removes slivers.
8. **Kinds of surface.** Each side of a panel is saved as the kind of surface that was drawn. The sides of a cylinder are
   cylinders, also if the panel goes around more than once, such as a spiral. Then a person can pick the axis and read
   the radius. The sides of a hole are fibers, never the surface of the tool. Where those fibers make a cylinder, as at
   a round hole cut square through a flat panel, they are saved as a cylinder, and its edges as circles.

## 8. What follows from the rules

These lines add nothing. They show the answer where a rule can be read in two ways.

**From Rule 1**
- Rims are square. No rim is slanted through the thickness.
- Each panel and each bend has one face on each side of the metal. No curved face, rim or line is a row of small
  straight pieces, on the solid or on the flat.
- Metal that is not connected makes separate bodies. This applies if a cut separates it, or if only rips are between. A
  loose disk is also a body. Each body has its own flat.
- Separate sheets can overlap. Check the metal of one sheet only against itself.

**From Rule 2**
- If a panel is too short for the full round, the round stops where the panel stops.
- This one map gives the side of a slanted or curved panel around the bend. It also gives the position of a hole in the
  round, on the surface and on the flat. If a tool cuts the round, the cut goes back to the strip by the same map.
- A hem is a rolled panel, with a seam where it starts. It keeps the radius that was drawn. At its ends, it is connected
  to the metal beside it in the same way as a bend that stops.

**From Rule 3**
- Two panels at 90° with thickness 2 and gap 1 each stop 2.71 from the sharp edge. If the turn changes along the rip,
  the distance changes too.
- A panel that ends beside a round follows the round, one gap away.
- A bend stops where its own panels stop. A rip or a tear can shorten a round. The strip does not come back.
- With thickness 2 and a shelf of 1 and 50 %, the shelf is 1 at a turn of 90° or more. At 60° it is 0.577. At 0° there is
  none.
- A tear with no lap follows the line where the two rounds meet, as far as both start lines. The panel that both bends are
  on keeps its corner at the point where the start lines cross.
- The direction of a bend makes no difference. Two bends up, or one up and one down, stop at the same distance from that
  point. The same is true for a relief.
- If three bends meet, do this for each pair.
- If two bends in one line end at one vertex, the opening between them goes straight to their start lines.
- If two bends end at one vertex but do not run into each other, as in the notch of an L-shaped plate, each one stops
  there. The metal between them keeps the shape of its panel.
- If one panel continues past the end of a rip, it loses only the metal that is nearer than one gap to the other panel.
- If its rips leave a panel no width, it is gone. Tell the user. The other panels keep their rims.
- Panels that do not share an edge can be nearer than the gap. This applies to a rim near a rim, a rim near a face or a
  round, and a face near a face. If they touch, refuse the part (Rule 6). Their bends can still run into each other.
- The rims follow the edges of the surface. A rim is divided at a corner, where one line or curve changes to another,
  and where a person put a vertex on the edge. The engine divides it nowhere else.

![Where the gap applies](1-walls-that-meet.png)

![An end plate beside a bend](5-end-plate.png)

**From Rule 5**
- Cuts give the same part in any order, and all at once.
- A tool that stays in a gap removes no metal. If the rip becomes a lap later, the lap is cut there.
- If a cut takes away the metal on one side of a rip, the metal on the other side does not change. Its panel is drawn to
  the sharp edge, and it stopped short only because of the metal that is now gone. But a cut adds nothing, so it stays
  where it was. Where the cut took the edge itself, the rim that stays is now a free edge, and a later change of the rip
  does not move it.
- What a cut leaves of a bend stays bent. This is also so if only one panel still holds it, and if the cut takes the full
  edge of the bend.
- If a cut takes the full edge of a bend, there is no join left to change (7.1). The full edge goes from one end of the
  bend to its other end. In a row of bends and rips, each bend has its own edge.
- On a curved panel, a hole is wider on one side. A rod of radius 10 goes through the shell of a ball, 58 to 60. The
  hole has radius 10.345 on the outside, because the cut removes full fibers.
- If a cut leaves no metal, refuse the cut.

**From Rule 6**
- A panel that is rolled tighter than its own thickness is refused.
- A panel can be rolled so tightly toward the other panel that the two inside faces never meet. Then a partial lap has no
  shelf, and the metal is in the same place. The part is refused.

**From Rule 7**
- A closed tube, a ball, and a cube corner with three bends have no flat.
- A cone that is rolled tighter than 5 thicknesses can stretch a little. Its depth in Rule 8 changes along it, so the
  layer at that depth is curved in both directions.
- If one of its panels has no flat, the body has no flat.
- A flat can overlap itself. The engine makes it and gives a note.
- There are two reasons for no flat: this shape cannot lie flat, or this engine cannot do it yet. The second is
  permitted only for what section 9 lists.

## 9. Not covered yet

The message names the reason each time.

1. **A bend along a curved edge,** such as a flange on the rim of a tube. Until it is covered, that edge can be a rip. A
   bend there is refused.
2. **The flat of a panel that must stretch (Rule 7), if a bend joins it to another panel.** The engine makes the solid.
   The flat says that it cannot be done yet.
3. **An edge that more than two panels share.** The part is refused.
4. **A feature that is made to go only partway.** Examples are a countersink, a counterbore, engraving, a formed shape,
   and work after Secondary Operations. The step is refused. One general way to do all of these comes later. A plain cut
   is not one of these: it removes the full fiber wherever its tool goes into the metal, also when the whole tool is
   inside the metal (Rule 5).
5. **A position on the flat.** No routine takes a position on the flat and gives a position on the surface. Only
   h0witzer can add one. A size in 7.3 is not such a position. It is measured from its own bend or corner.
6. **A cut that ends in the metal of a lap past the edge of the surface.** This occurs only if the corner is stored from
   its inside. The surface has no place there that can keep the end of the cut. The cut is refused. If the corner is
   stored from its outside, the same cut is made. A cut that goes out through the end of the lap is made in both.
7. **A corner relief that takes the full edge of a bend.** The part is refused.
8. **A bend length from a shop's own bend chart.** For now, the curve in Rule 8 gives every length. An input for a bend
   allowance or a bend deduction comes later. It does not change the solid (4.7). If a saved design has a typed K-factor
   or bend length, the design keeps it, and the flat gives a warning that it does not use it.

## 10. What no test can prove

A person must read the code to check three things. An outside reviewer does this for every change. The reviewer gets
only the code and this page.

1. Nothing on the solid side unrolls the metal under another name (5.1). One routine is not several behind one door
   (5.2).
2. The stretch of a flat is the smallest possible (Rule 7). Two separate programs must agree on it, for the curved parts
   in parts.md.
3. A number was calculated by hand (6.1). The reviewer calculates it again.
