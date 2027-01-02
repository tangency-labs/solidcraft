# Contact sets and joint motion

Contact sets constrain **Drive Joints**, motion-study playback and exported motion samples.
Bodies belonging to different members of an enabled set are checked along the requested
joint motion. A collision between clear start and end poses can therefore stop the motion,
including slider travel through a blocker and revolute travel across one.

```json
{"command":"contact.create","params":{"occurrences":["Base:1","Carriage:1"]}}
{"command":"joint.drive","params":{"joint":"Rail","value":30}}
```

A stopped command returns `stopped_by_contact`, identifying the occurrence pair and the
fraction of the requested motion reached. The first detected collision interval is refined
to leave the bodies just short of penetration, within the tessellated contact tolerance.
Motion links and limits participate in the trajectory checks. Moving a body between
components preserves its placement for contact checks through its body offset.

A drag (`joint.reach`) moves every joint between the dragged part and the ground along one
path, and a contact stops them all where two parts meet. The joints that leave both of those
parts where they are then go on toward the pointer, checked for contact as the first move was:
a handle carried by a linkage keeps turning on its own pivot after the linkage has reached its
stop. The reply still names the pair that stopped the reach. A joint that moves one of the two
touching parts, or something inside it, stays where the contact stopped it, also when it would
carry both together. A reach that turns an axis too (`z`) stops as a whole.

A drive can also stop where a closed loop of joints (a four-bar, a slider-crank) can no longer
close; it then returns `stopped_by_loop` instead, with the joint whose loop opens and the
fraction reached. When both apply, the motion stops at whichever comes first, and only that
one is reported. The Drive Joints dialog shows the reached value and the reason while it
previews, and the status line repeats it after OK.

The trajectory uses bounded samples of cached tessellated geometry. Spacing accounts for
effective joint travel, angular motion, distance from joint pivots and whole-body widths
along sampled face directions. This handles tilted thin plates while keeping curved bodies
practical to drive. It is not exact continuous collision detection: locally thin walls in
a larger body, unsampled face directions and very small geometric details remain limitations.

Every pair of the set is checked where a drive starts. At the positions after that, a pair that
stands as it stood at the start, one body against the other, is not checked again: parts fixed to
each other, or carried together by one moving part, cost those positions nothing. What counts is
where the bodies are, not how they are joined, so a pair that a motion link or a closed loop moves
after all is checked.

A drive does not check every position of that even spacing. It goes from one checked position to the
next as far as the pairs of the set allow: of each pair, how far one body moves against the other
(the corners of its box, in the other's frame) may be the gap between their boxes at the start of
the stretch plus the sampling step, or plus what the pair moves in one even spacing where that is
less, and the joints may turn 10 degrees in all. A pair that does not
move against the other costs nothing, and pairs far apart need no fine positions. A stretch is
judged through its middle too: where a joint turns back inside it, as a four-bar's rocker does at
its dead point, it is cut there. Where a stretch ends with bodies passing into each other, the even
spacing's positions inside it are checked, nearest the middle first, until one spacing is left, and
the stop is closed in on from there, where it is with every position checked. Where the pair that
meets already lies flush at the stretch's start, as on a contact a drag holds, the first of those
positions is checked first, and where it passes in too the drive stops there at once. A drive never
checks more positions than the even spacing has, and the sampling budget counts the positions it
really checks. The joint solve is laid out once for all the positions of a drive (a design where two
parts are joined by more than one joint is solved in full at each).

Flat parts are decided on their exact outlines instead of by intersecting their solids, which is
much faster. A part is flat when every face is either square to one direction (at any number of
levels) or a flat or cylindrical wall along it: plates, pins, shouldered pins, counterbored holes,
pockets and bosses. A hole drilled across that direction (a cylinder or a cone whose axis is square
to it, such as a countersunk hole through a plate's edge, or through its face when the plate is read
along its length) leaves the part flat too. The layer the hole passes is cut at the hole's lowest
and highest level, and there the part is taken as at most what it would be without the hole and at
least what is left with the hole's whole band taken out from side to side. Two such layers are clear
when the most of each is clear, and overlap when the least of each overlaps; between the two the
pair is left to its solids, and so is a gap where the two give different distances. Against a part
that is the same all through (one layer), a round hole with rims square to its axis is taken as it
is between the levels the two share, a slot as wide as the hole is at the level furthest from its
axis: a pin over the opening of a hole drilled into an edge is decided on the outlines and goes into
it as far as the hole is wide there. The distance in the plane to that slot holds only for a move
that keeps the two parallel and at the same levels, such as a pin slid along or across the hole:
nearer the hole's top or bottom it is narrower, so a pin moved up or down in it is measured on the
solids. Only the whole wall of a hole counts: a slotted hole, half a hole, a rounded edge, a boss or
the outside of a pipe across the direction leaves the part unread along it. A pair is checked this way wherever both parts are flat along the same direction, either
way up, a direction no hole crosses first. A pair with a countersink along the direction, or
with a part tilted out of the plane, is not flat. A contact less than 0.00002 mm deep counts as touching.
Flat parts come to rest just short of contact: within two millionths of the largest part's size, and
never more than 0.002 mm.

A wall swept straight from a spline (a polynomial B-spline, which is what a sketch's spline gives)
leaves the part flat as well. Its curve is held between two outlines of lines and arcs: one that
holds the part and one that lies in it, at most a millionth of the part's size apart. Two such parts
are clear when the outlines that hold them are clear, and overlap when the ones that lie in them
overlap; between the two the pair is left to its solids, as for a hole across. A rational spline, a
spline face that is revolved or lofted, and a spline wall on a part that also has a hole across
leave the part to its solids. So does a part whose spline walls take more than 4096 arcs in all to
hold that closely: a gear of many spline teeth, for one.

A pair that is not flat is decided on the parts' exact faces when every face is a plane, cylinder,
cone, sphere or torus bounded by straight edges and circular arcs: shafts and bores, balls and
sockets, countersinks and chamfers, tilted pins and plates. Each part is read once, the first time
such a pair comes near, and is then compared where it stands without intersecting the solids. A pair
found clear or overlapping is decided there; a pair whose faces come within the touch band, or that
has a face or edge of another kind, is intersected as before. Parts measured this way come to rest
just short of contact as flat parts do, and stay there when driven at each other again. Only a pair
whose faces take too long to search, or one closed in on after the drive has used up its checks of
such pairs, rests where it is, short of contact: the next drive may bring it nearer.

The gap of a pair decided on its solids is measured between the solids, not on their display
triangles, so such a pair comes to rest next to its contact as well, never past it. Where two curved
faces run side by side with very little room between them (an oval pin in its hole), the search for
the gap can take more steps than one measure may, and the pair then rests where it is, short of contact.

When a motion or assembly exceeds the sampling, geometry or collision-work budget, the command
returns an error and restores the document. Use smaller drive increments or a smaller contact set.
`joint.drive` with `stop_at_budget`, and every drive of a drag (`joint.reach`), stop instead at the
last position checked clear and say so in `stopped_by_budget` {budget, fraction}; the next reach
goes on from there. A drag in the app also limits each frame to 32 positions sampled along the
way (`joint.reach`'s `frame_checks`; the check where each drive starts and closing in on a contact
found come on top): a pointer far ahead of the part brings it on over several frames,
with the pointer still, instead of one long frame. Mesh bodies in contact sets are currently
rejected for swept driving. An assembly already overlapping at the start retains the recovery
behaviour that allows it to move out of that invalid placement. Disable contact to move freely.

`motion.export` uses the same checks between its requested poses, including sparse exports,
and leaves the source document unchanged. Contact checks interpolate joint values between
those poses; they do not reconstruct intermediate motion-study keyframes omitted by the
requested sample steps.
