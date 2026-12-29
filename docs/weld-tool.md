# Weld graphics

How to use the tool is in the user guide, [Welds](book/src/guide/welds.md). This page is for scripts and developers.

Open **WELDMENTS → CREATE → Weld**, next to Frame Member. The floating panel edits
local settings. **OK** saves one graphic and closes the panel; **New weld bead**
saves it and keeps the settings for the next number. **Cancel** or Esc discards
the current form. Undo removes the last saved graphic.

Welds are saved separately from timeline features and bodies. A weld whose picks
place it builds its bead after every feature, display only, for the Welds folder:
`W1 bead` (or the weld's label followed by `bead`; a weld built as several bodies
adds `(2)`, `(3)`…), in a bronze colour. A bead is not a body: it is not listed
under Bodies, does not count in mass properties and is not exported. Most welds
need no real body. `weld.to_bodies` (**Convert to Bodies**) makes a body of each bead: an
ordinary one that follows neither the weld nor its parts. A weld that does not build when the design is opened, or
that never built in this session, has no bead; `weld.status` says why. A weld that
built earlier in the session and then stops building (its part or face is gone, or
the size does not fit) keeps its last good shape: the bead it last built stays in
the Welds folder, `weld.status` marks it `last_good_shape: true`, and the folder
shows the bead in the theme's error colour, the app's one error red in both themes.
The keeping lasts only for the session: nothing new is saved. A weld is built again
only when its settings or the parts its picks name change.

A configuration can suppress welds too: `config.configure {"welds": [id, ...]}` (or
`config.column {"weld": id}`) adds a column `suppress_weld:W1` (the weld's label when it has one),
and each row's `true` or `false` turns that weld off or on when the row is activated. Deleting
the weld removes its column.

For a weld that builds, `weld.status` lists the parts it joins as `members`: those
picked, then with `found: true` those its bead lies on. The panel's "Joins" line
names the same parts.
The symbol is built from the same settings, for every weld type and groove shape.

A weld needs picks, or a `path` for a floating weld: without either it is refused.

Programmatic creation runs directly:

```json
{"weld_type":"fillet","size":{"a":"3 mm"},"face":"convex","field_weld":true,
 "picks":{"line":[{"edge":[30,0,8],"body":"Web","index":4}]}}
```

Pass that object to `weld.create`. It returns `{"id":42,"number":"W1"}`
(the identity varies). `weld.delete` takes `{"id":42}`; both commands are
undoable. They never open the form.

Picks on joints that do not connect, or sketch curves that do not meet, make a
weld each, as in the panel: all of them or none, in one undo step. The reply then
has every id in `all`. An edit (`replace`) stays one weld. Only a joint whose picks
name another type of weld than the fillet, butt or edge weld asked (a gap's face
among a fillet's edges) is left out: `notes` says which one, and the type to make.

A plate that steps back at an end of a fillet's joint, where the size asked does not
fit on the narrow part, makes a weld for each part of the joint, also by an edit:
the size asked on the wide part, the largest that fits on the narrow one. Each has
its own number and symbol and a From/To at the plate's corners. A note gives the
sizes. A notch, slot or hole along the joint, or a From/To given, leaves it one weld.

The input and output schemas are published through `engine.describe`.
The panel previews plain numeric sizes; the engine builds the supported symbol
from evaluated settings after resolving size expressions on save.
The stable type ids, in order, are `fillet`, `butt`, `edge`, `plug`, `spot`,
`seam`, `stud`, `surfacing`, `tack`, and `interface`. Save only the chosen type's sizes:

| Type | Size keys |
| --- | --- |
| fillet | a or z; Advanced: z1, z2, s (deep throat) |
| butt | h, s (omit s for full penetration) |
| edge | w; s (its weld metal thickness, from the face to the bottom of the penetration: the number its symbol gives) |
| seam | w; Advanced: l |
| plug | h (a curved face's crown or dip), s (depth of filling; omit s for a full plug); Advanced: e |
| spot | d |
| stud | d; Advanced: e |
| surfacing | t; Advanced: w |
| tack | pitch: l, e; count: l, n; points: l |
| interface | none: it covers the whole area where its two parts touch |

At least one size is required, but for an edge weld and a plug. Default settings contain only fillet `a = 3`.
Values are length expressions, evaluated once and stored in millimetres.
Tack `n` is a unitless positive integer stored as a number (maximum 100000).
Sizes must be within the annotation record's 0.000001–100000 mm bounds.

`picks` groups are `line`, `groove`, `point`, `hole`, `ring`, `area`,
`backing` (one face: the backing strip under a butt weld with a backing root) and `start`
(for surfacing rows, size `w`: the one straight edge of the part they run along; without
it they follow the longest edge of the face). A surfacing weld with flat faces in `area`
and closed contours of a sketch in `path` lies only on the part of the faces inside
them. Each entry is either `{"point":[x,y,z]}`, or
`{"edge":[x,y,z],"body":"Body1","index":0}` (use `face` for a face).
Coordinates also accept `{"x":0,"y":0,"z":0}`. A bare
`{"body":"Body1","index":0}` pair means a face in
groove/area/backing groups and an edge in the other groups. References must
identify existing exact topology; they are saved with their names and found again on the
parts as those change (`weld.status`: `lost` or `ambiguous` where they are not). The `symbol` is a validated `geom::weld::Weld`, built by the panel on every save.
Butt keeps face, side and process even when penetration `s` is empty.
A weld on both sides may give its other side a weld of its own in `other_side` (type, groove,
penetration, face, blended toes and sizes; ISO 2553:2019 4.4.3 and 5.4.2): each side is built on its own, and
where the parts cannot take the other side the arrow side is built with a notice saying why.
`weld.create` refuses `other_side` without `both_sides`. Along a sketch (`path`) no weld is
built on an other side of its own, so `weld.create` refuses `other_side` there, and `both_sides`
for a fillet, butt, edge, tack or surfacing weld. A groove `x`, `k`, `uu` or `jj` there is built from both faces, so it
takes `both_sides`.

**Preferences → Design → Weld symbol standard** selects `iso2553_2019_a`
(default), `iso2553_2019_b`, `aws_a2_4_2020`, `jis_z_3021_2016`, `gb_t_324_2008` or
`gost_2_312_72`. A design can have a standard of its own (`weld.standard`, which
sets, clears or reads it): the panel starts on it instead of the preference, a
new weld takes it when it names none and is refused when it names another, and
setting or changing it rewrites every existing weld's `symbol_standard` in one
undo step — one standard per design keeps a drawing from mixing ISO's system A
and B, which ISO 2553:2019 (4.7.2.1, Table 5) marks differently, so a mixed
drawing misreads. Switching to AWS, which calls a fillet out by its leg, sizes
a fillet given by its throat `a` by the equal leg that keeps that throat at the
joint's own angle and with its own face (an a5 fillet becomes a 7.1 leg at a right
angle, a 10 leg at 120°), so its bead stays the same; a new fillet in an AWS design
is sized so too. A weld whose joints meet at different angles, where no one leg
keeps the throat, refuses the switch, named. Every weld switches or none
does: a weld whose symbol still has no form under the new standard (a deep
penetration fillet under AWS) refuses the switch, named. Clearing is allowed only in a design with no welds; new welds
then fall back to the preference. The preference itself reinterprets nothing: each new graphic
saves `symbol_standard` when it is made. The panel uses the same
convention: ISO A puts the identification line above for arrow side and below
for other side. All conventions keep the arrow leader. The symbol and shared
action bar remain pinned below the scrolling form. **New weld bead** is a framed
icon-and-label button at the left, using the existing weld bead icon; **Cancel**
and **OK** form the normal pair on the right. At narrow widths the left label
truncates without overlapping the pair. The button retains the `dialog:apply`
automation target and its tooltip; saving a bead keeps the tool open.

Butt `groove` is `square`, `v` (default), `bevel`, `u`, `j`, `y`, `hy`, `x`
or `k`. In the cutout of a corner between bends a `partial` weld lies on the side
clicked; that side is saved with it (`corner_sides`: `inside`, `outside`, or
`middle` where the picks tell neither), so it stays there when the part moves.
A second one from the other side builds where both together are no deeper than
the sheet. A `full` weld saves its side as well. Where an open seam runs up from
the corner between its walls the side clicked does not count: a `partial` weld
fills the corner from the inside, its root, as it does the seam.
Every groove has its symbol. `penetration` is `full` (default, omit `s`) or `partial`
(requires `s`). `root` is `as_welded` (default), `melt_through`, `backing_run`,
`backing_permanent` (a backing strip left in place, ISO 2553 `M`) or
`backing_removable` (taken off after welding, `MR`).
`back_run_after` (default false) says a `backing_run` is welded after the groove, not before
it: an AWS symbol then has the groove on the reference line nearest the arrow and the run on
the next one, else the other way round; ISO and GB/T name a run laid after in the tail, JIS
either; GOST's text leaves it to the weld's code.
Root treatment and cap height are shown in the sketch; the geometry symbol
record cannot express them. `root_height`, with a `melt_through` root, is how high its
root reinforcement is asked: the symbol gives it (ISO 2553:2019 4.5.5).
`root_insert` is `spacer` (between the edges of a weld on both sides) or `consumable` (an insert that melts into
the root bead of a weld on one side), with its material and dimensions in `root_insert_note`: both stand in the
symbol's tail, and neither is drawn in 3D. The symbol has their signs too: an empty box on the
reference line for a spacer, an empty square on the side away from the groove for an insert. In the Weld panel the
tick is under **Finish**, where the weld can have one; the weld list has both in `root_insert`. `root_gap` is optional, non-negative millimetres:
the bead is built at that gap, and no part is moved. `add_fillet` (default false) lays a fillet over the groove of a T.

Fillet equal-leg hints follow the plain numeric value: z = a × √2 or a = z / √2.
Unequal legs use their own `z1` and `z2` fields. Deep throat `s` maps to the
supported ISO deep-penetration callout. Unequal legs are both on the symbol. AWS gives a fillet's legs, not its throat.

Tack `tack_mode` is `pitch` (default), `count` or `points`. Its sketch and size
fields follow the mode.
Advanced belongs to Size, directly below its sketch/fields. Clicking a sketch
dimension focuses its field and scrolls that field into view. The sketches are
schematic: dimensions change their drawn lengths, and repeated elements are
capped at six in the illustration. Intermittent spans keep their own sketch
inputs, separate from tack length, pitch and count. Spans and Chain / Staggered live together in Extent;
Ends stays in Advanced for every line type. The sketch letter `w` for edge/seam
width is the owner's chosen provisional letter; a plug's depth of filling is `s`
(ISO 2553:2019 5.6, 5.7).

`penetration_shown` draws the melted zone under the bead.

`process` is optional ISO 4063 text: 1–3 ASCII digits (`"135"`, group `"13"`),
an optional variant (`"131-D"`), several joined by `+` for a hybrid (`"522+15"`); it is
always used as the supported symbol's tail. The panel filters processes by type and derives
display texture from the number; texture is not saved. Process defaults are
135, 135, 141, 135, 21, 22, 78, 135, 135 in the type order above.

Choices are saved as names: `side` is `arrow` or `other`; `ends` is `square`,
`tapered` or `rounded`; `spot_look` is `marks`, `ball`, `marks_ball`, `marks_pin`,
`pin` or `dent` (a resistance seam reads `ball` as its nugget alone, `marks_ball`
as its marks and nugget, anything else as its marks); `nugget_depth`, a seam's only,
is the fraction of each sheet its nugget reaches into, over 0 and under 1, half when
left out. The nugget is built only for a resistance seam through two flat sheets: on
curved sheets `ball` and `marks_ball` are refused (pick `marks` there), and a fusion
seam keeps `nugget_depth` but does not draw it; a fusion spot or seam (an arc, friction
stir, electron beam or laser process) has `fusion_depth`, the fraction of the last sheet it
reaches into, over 0 and at most 1 (it melts through), half when left out, and
`fusion_shape`, `straight` or `tapered`, by its process when left out; a resistance seam has
`seam_pitch`, a length: single spots that far apart along it, one band when left out. None is on the
symbol: it gives the size where the sheets meet (ISO 2553:2019 5.8, 5.9), read from the
built weld, while `d` and `w` are the width on the face; `reference_plane` is `sketch`; `face` is `flat`, `convex` or
`concave`. Butt and plug open flat; the others open convex.
`field_weld` puts the flag on the symbol. `all_around` lays the weld round the whole foot; left out, it is set where the
picks close on themselves. Tack is a type.

`from` and `to` are what a weld runs from and to: `{face: [x,y,z], body, index}`, `{point: [x,y,z]}`
(a corner of a part) or `{plane: "XZ"}` (or a construction plane's name), each with an `offset`,
the length left unwelded at it. The weld follows them: they are saved as `limits`, and `extent`
is what they last measured, and a length typed with `from` alone, kept as typed where the path is
too short for it. A flat face counts with its whole plane. Each side of a weld on both sides ends
at them along its own path. When one is gone, the weld stays as long as it was last measured and
says so.

`density` (kg/m³) and `overlap` (mm) are optional and empty by default. Empty
density means no mass. `overlap` is how far neighbouring rows of a surfacing layer lap (0: they only
touch; empty: half a row), or how far blended toes run out over the parts (empty: 2). Optional `smooth_edges` is how
a smooth surfacing layer ends at its edges: `square`, `run_out` (45°) or `rounded` (empty: rounded on a part, square
on a sketch). Optional `spans` contains
`count` (integer 1–10000), `length_mm` and `pitch_mm` (positive finite dimensions,
accepting length expressions). Pitch is centre to centre. Chain and staggered lengths are on the symbol.
Use the Pattern tool to repeat spot welds.

Resistance spots on steel are checked against the pitch, edge distance and flange width the
standards ask: ISO/DIS 14373:2013 (a draft) in ISO documents, AWS C1.1M/C1.1:2012 Table 1 in AWS
ones, with the draft's edge distance. What falls short is told as a notice; no weld is refused or
changed. The pitch is also checked between the spots of two welds on a common sheet, as imported
points are. The material of the sheets decides: stainless steel and aluminium are checked in AWS
documents (C1.1 Tables 15 and 10); in ISO ones, and for other materials or sheets of two metals, the
weld says that its spots are not checked. A sheet with no material counts as steel. One whose own
material has a name that tells no metal, or two, is not checked. Not checked either: thicknesses outside the standard, and
the edge distance on stainless steel in AWS documents, for which Table 15 has no value; the weld says so.

Manufacturing data, all optional and saved only when set: `position` (ISO 6947
main position `PA`–`PK`), `quality` (`ISO 5817`, `ISO 10042`, `ISO 13919-1` or
`ISO 13919-2` with level `B`, `C` or `D`, e.g. `"ISO 5817-C"`), `wps`, `ndt`
(`methods`: `VT`, `PT`, `MT`, `UT`, `RT` to an extent in per cent above 0 and at
most 100, plus a `note`), `tail_text`, `filler` (designation) and `treatment`
(`preheat`, `pwht` for post-weld heat treatment, both in your own words, and
`low_hydrogen: true`; at least one of them), `joint_standard` and `weld_code` (what a symbol to `gost_2_312_72` starts
with, 64 bytes each). Texts are one plain line (WPS and
pre-heat 64, filler and post-weld heat treatment 128, tail text and NDT note 256
bytes).

`tolerances` holds a weld's own values in place of its standard's, up to which
nothing is told: `gap`, `overlap`, `drift`, `toe`, `misalignment`, `convexity`
and `concavity` (lengths) and `tilt` (degrees). An edit (`replace`) that leaves
them out keeps the saved ones, `null` takes them off.

A design can carry an execution class to EN 1090-2 for its welds as one
weldment: `weld.execution_class` with `class` (`EXC1` to `EXC4`) sets it,
`clear: true` removes it, and without either it is read. In the app it is set under **Execution
Class** in the Welds folder's right-click menu. Only the class name is
saved and it changes no weld; the weld check tells a quality level lower than it asks for.
**Define weld → Testing** suggests how much of a fillet or butt weld to test beside looking at it, by
BS EN 1090-2:2008+A1:2011 12.4.2.2, Table 24: you pick what the weld is (transverse or longitudinal,
its joint and load: the design does not hold these), and a click puts the extent for the design's class
in the weld's `ndt`. Nothing is planned by itself. The per cent is of all welds of one WPS together.

A design can save the order its welds are made in: `weld.sequence` with `order`
(weld identities, first made first) sets it, `[]` or `clear: true` removes it,
and without either it is read as `[{step, id, weld}]`. Welds left out have no
place in it, and a deleted weld leaves it.

`weld.edit` sets or clears these fields (`process`, `position`, `quality`,
`wps`, `filler`, `tail_text`, `ndt`, `treatment` as a whole, `density`) on several welds at once: `ids`, then `set`
(a null removes a field) and `clear` (field names). Every weld is checked as
`weld.create` checks it, and they all change or none does, in one undo step. A
symbol built from a weld's settings follows them; one given its own stays.
`set` also takes `size` (`{"a": 5}`: only the sizes a weld has, its others stay), `face` and `spans` (a part left out
stays, null is a continuous weld). For welds of one type **Edit Welds** has a box for each of these.
In the app, pick several welds in the Welds folder and right-click **Edit Welds**: a
box shows what they share, says **Different** where they differ, and only what you
change reaches the welds.

A weld is called by its number, W1, W2 and so on. `weld.rename` with `id` and `name` gives it another:
`W12` (or `12`) is its number, refused while another weld has it; any other name, at most 16 bytes, is
shown in place of the number, which the weld keeps; an empty name shows the number again.
`weld.renumber` numbers every weld W1 to Wn in the order they were made; names stay. Each is one undo
step, and no bead is built again. In the app: **Rename** in a weld's menu, F2 or a slow second click on
its row, and **Renumber Welds** in the Welds folder's menu.

In the app the treatment and the testing note are in **Define weld**, folded under
the tail's boxes.

A design can hold the welding procedures its welds are made to, entered as your own documents print
them (the fields of ISO 15609-1:2019). A weld names one by its `wps`. It holds none until you enter
one, and the app derives nothing from them and never says a procedure is qualified.
`weld.procedure.set` enters one, or replaces the one of its number; `weld.procedure.list` gives them,
each with the welds that name it and the settings in which a weld differs from it (`differs`);
`weld.procedure.delete` removes the design's copy. None of these changes a weld.
`weld.procedure.apply` with `number` does: every weld that names the procedure, or the welds in `ids`,
take its number, process, filler and density, treatment and quality, each where the procedure gives it,
and the position where it has just one. A weld in one of several processes keeps it; any other takes
the first. What the procedure leaves out, and `low_hydrogen`, stay the weld's own. A field taken out of
the procedure later is told as a difference too, on the welds that still have what it gave, and
applying it takes the value off them; a value the procedure never gave stays. For example (a made-up
procedure):

```json
{"procedure": {"number": "WPS-017", "wpqr": "WPQR-9",
  "cover": {"processes": ["135"], "positions": ["PB"], "thickness_mm": {"min": 3.0, "max": 12.0}},
  "filler": {"designation": "ISO 14341-A G 3Si1", "form": "wire", "diameter_mm": 1.2},
  "preheat": "min 100 °C", "interpass": "max 250 °C",
  "runs": [{"run": "1", "current": "180 to 220 A", "voltage": "22 to 24 V"}]}}
```

Your own procedures and fillers can be kept in a library in your user profile, for every design. Search
for **Enter Weld Procedure or Filler**: the form enters one, and changes or deletes one you picked from its
list. A new number beside an old one is a new entry. By command,
`weld.library.set` enters one, `weld.library.list` and `weld.library.delete` manage it,
`weld.library.export` and `weld.library.import` share it as a JSON file
([weld libraries](formats/weld-library.md)). There is none until you enter something.
`weld.library.apply` copies a procedure into the design and gives it to its welds, as
`weld.procedure.apply` does. A procedure changed in the library changes no design: the list says
`in_design: different` until it is applied again. `another` is a procedure of that number that did not come from your
library, as another shop's: the design's own counts for its welds. Changes to the library are no undo step.

`weld.procedure.check` compares welds with what the design's procedures cover, and
`weld.library.check` with those of your library, so you can see which to apply. Each point is `fits`,
`outside` or `not_checked`, with what the weld has there and, but for the weld type, the clause of
ISO 15609-1:2019 that asks for it: the process, the weld type, the position, and for each part its
material, its thickness (a pipe's wall) and a pipe's outside diameter. The thickness is read where the
weld joins the part: on the flange of a beam it is the flange's. Where that cannot be told for certain,
as on a flange right over the web or on a beam's sawn end, it is `not_checked`. The procedures come with the best first, a preliminary one marked.
Only what you typed is compared; the app derives no range. `not_checked` means that the procedure or the
weld does not say, or that only you can tell: the same process number in another variant, or a material
that is not listed by its name and may be of the group covered. A part's material is the one you gave it.
Nothing is changed, and a weld outside its procedure is never refused.

Your library can hold welder certificates too, once you enter one: search for **Enter Welder
Certificate**, a form as the one above, or use `weld.library.certificate.set`. For a test to ISO 9606-1
(BS EN ISO 9606-1:2017) the form can propose what it covers: open **Test piece**, enter the weld, process, plate or
pipe, thickness, diameter, position and filler group, and click **Propose the range**. Each value is told with
its table. Hold them against the certificate, which counts, and change what differs. A test without filler
(142, or 311 with no filler group) covers only its own material group (5.6): enter that under **Material
group** first. A butt weld from 12 mm counts only if it was welded in at least 3 layers (Table 6). Not worked
out: the filler's covering or core, backing, single or multi-layer, branches under 60°, leftward or rightward
welding in 311 (5.9), and tests of a butt with a fillet weld or in several processes. The commands are
`weld.library.certificate.set`,
`.list` and `.delete`. The fields are the variables of AWS D1.1/D1.1M:2025 Table 6.13, the ranges as the
certificate prints them. `weld.library.certificate.check` compares welds with them, as
`weld.library.check` does with procedures, and says which certificates have expired on a day (`on`,
today in UTC when left out): `valid_until` is the last day a certificate is valid. What a weld does not
hold (progression, backing, filler group, multiple electrodes) is told as `not_checked`. Nothing is
blocked, and the app never says a welder is qualified. Once your library holds a certificate, or a procedure or
filler, the Welds folder's right-click menu has **Welder Certificates**, or **Weld Procedures and Fillers**.
**Export with Certificates** in the certificate's form writes the saved library, certificates too, to a file
you pick; no outside program can ask for that. What a certificate says, and the name of a file you
export your library to, is never written by SolidCraft to the crash journal, the log or a problem report. A
plugin's own error message is written there as the plugin words it. When one of these commands fails, the
reason is shown on your screen only.

The Assistant asks before it reads, changes, deletes or exports a certificate, for what it reads goes to the
company that runs the AI. **Always allow** for an export without certificates does not cover one with them.
**With the permission Allow everything it does not ask: it can read, change, delete and export certificates,
a change or deletion cannot be undone, and welder names and certificate numbers are then sent over the
internet to the company that runs the AI, unless the AI runs on your own computer.** What it was allowed to read stands in its chat, which SolidCraft writes to disk only
when you export the conversation; an agent program may keep files of its own. For the
Assistant `.list` leaves names and notes out and says how many (`names_left_out`) unless it is called with
`names: true`.

**An outside program is never told whose a certificate is:** an MCP client, a script, the command line, a
plugin. It gets of each certificate its row, what it covers and the day it is valid until, also with
`names: true`, and the answer says that the rest is left out (`personal_details_left_out`). The row is the
certificate's place in your library, the same in `.list` and `.check`; deleting one moves those after it up.
`weld.library.export` with `certificates: true` is refused to such a program. It can enter a certificate, and
the answer does not repeat it. Once the Assistant's chat has touched certificates, such a program
gets the chat's state but none of its messages (`assistant_read`, `assistant_wait`), and a picture of the
window leaves the chat out, until you start a new chat. In the window you still see all of it.

A procedure's note, manufacturer and WPQR number and a weld's label or tail
go with the design, so name nobody there.

Certificates stay in your user profile, never in a
design, and are left out of an exported library unless you ask for them (`certificates: true`).

Once the design or your library holds any of these, the Weld panel shows them under the symbol's tail:
the procedures that cover the weld, to pick one, your fillers, and how many certificates cover it.
"Show the welders" lists them by the welder's identity until the panel closes. A picture SolidCraft takes of its
window, for the Assistant, a problem report or a markup, never shows them. The
design takes its copy of the procedure when the weld is saved, in the same undo step. A weld that is not
as its procedure says reads "Differs from WPS-017" at the top of the panel, with Apply. That is the
design's own procedure, or the one it was copied from, once you have changed that in your library. Where
your library has another procedure of the same number, the design's counts and one line says so;
`weld.library.apply` gives the design yours. Parts that only the finished bead touches are compared once the weld is saved.

Welds are numbered W1, W2, … in creation order. A weld may carry a `label`
(at most 16 bytes, unique, never `W<number>`) shown in place of its number;
renumbering gives W1…Wn in creation order and keeps labels.

`weld.export` writes the saved welds as a QA list, as `{"format":"json"}` (the default) or
`{"format":"csv"}`. With a `path` it writes the file and takes the format from the ending
(`.csv`, `.json`) when `format` is left out; without one the text comes back in the reply. It
reads the records, and from the beads as they lie now the joint's length, the passes a weld lays by
itself and the mass. A weld whose beads are not at hand (a file just opened from the command line)
is built to read them, which takes longer. Nothing is changed, and a weld that does not build is
listed like any other, without those values. Welds come in number order. `ids`,
`numbers`, `process`, `weld_type`, `components` and `statuses` narrow the list (a weld must pass every filter
given). `components` takes names or ids: the welds on a body in one of them, or in a component inside it. A weld whose parts
are all gone is in no component's list; the reply names it in `param_warnings`. `"bom": true` puts a UTF-8 byte order
mark before a CSV for Excel; the default is none.

`report` says which list: `qa` (the default, described below), `inspection`, `filler`, `ndt_lots` or `table`. One call
writes one of them.

- `inspection` is a sheet to inspect by, one row a weld, every weld: its size on each side as built, the
  QA list's own values (`sides` in the JSON; `arrow_side_size` and `other_side_size` in the CSV, each
  value in mm after its letter, `a 4.0;s 6.0`, `n` a count; a side whose runs are of several sizes has
  the smallest, then each with its length as in `run_sizes_mm`, `a 1.4;(a1.4 104;a3 100)`), `quality` (the acceptance criteria), `execution_class`, the NDT planned, `position`, `wps`, `process`, and the parts its picks
  name with the `material` given to each and its `thickness_mm`. A thickness is given for a flat plate
  only, a material only where one was given. The fields left for the inspector are the other items a
  visual test's record holds (ISO 17637 clause 5): `component_manufacturer`, `testing_body`,
  `joint_type`, `imperfections`, `imperfection_location`, `extent_tested`, `test_devices`, `result`,
  `tester` and `test_date`. They are filled in on the sheet. Where a weld has test results
  (`weld.inspection`: `method`, `result`, `date`, `report`, `remark`, saved with the weld; entered in Edit Weld, under Testing, or from the weld's menu), `result`,
  `test_date` and `imperfections` (the remarks) are filled in from them, and the JSON has them whole as `tests`.
  Who tested is never kept in the design. In the CSV
  a weld's parts share a field, `;` between them, in the same order in `parts`, `material` and
  `thickness_mm`; a part whose own name holds a `;` reads as two there, and the JSON keeps it whole.
  `design` is the design's name. `status` says `suppressed` for a suppressed weld, which is not laid;
  for a weld that lost its parts or does not build, ask with `"with_status": true`. The JSON's `format`
  is `solidcraft.weld_inspection`.
- `filler` adds up `deposited_length_mm` and `mass_kg` for each process and filler, with the `ids` of
  its welds and their `numbers` (3 for W3). `welds_without_length` and `welds_without_mass` say how many are not in the sum.
  Suppressed welds are left out. The JSON's `format` is `solidcraft.weld_filler`.
- `ndt_lots` takes the welds of each WPS as one inspection lot (BS EN 1090-2:2008+A1:2011 12.4.2.2):
  their `ids`, `weld_length_mm` together, and `to_test_mm` by method (`mt_to_test_mm` … in the CSV), each
  weld's length times the extent planned on it. Both sides of a fillet count; a groove welded from both
  sides counts once. `shorter_than_900_mm` says that a lot is under the least length the clause asks of
  one; it is empty in a design without a class or at EXC1, for welds with no WPS, and where lengths that
  are not known (`welds_without_length`) could make it up. The double extent of the first 5 joints of a
  new WPS is not worked out: the design does not say which those are. Suppressed welds are left out. The
  JSON's `format` is `solidcraft.weld_ndt_lots`.
- `table` is the weld table, one row a weld: number, type, size on each side, count (spots and studs),
  deposited length, process, filler, quality and mass. Suppressed welds are left out. The JSON
  (`solidcraft.weld_table`) also has the totals: `types`, `fillers` as in `filler`, and `weight`:
  `parts_kg` (the bodies, as in the bill of materials), `weld_metal_kg` and `total_kg`, both together. A weld
  converted to bodies is weighed with the parts, not twice: `welds_in_parts` names it (`counted_in_parts` in its
  row). `welds_without_mass` names the welds that are in neither, mostly for want of a density. A list narrowed
  by a filter gives its own weld metal only, not `parts_kg` or `total_kg`.

In the app all four are under **Export Welds** in the Welds folder's right-click menu, and in a weld's own for
the picked welds alone. The save dialog's file type says CSV (with a byte order mark, for Excel) or JSON.
**Weld List with Status** fills the status columns, which takes longer. In the folder's menu the weld list can also
be written for one type, process, component or status alone; one by status has those columns filled too. A
component's lists can be narrowed further by type, process or status, and so can those of several welds picked (group the
folder by one thing, pick what is in a group, and narrow by another). Welds on no body the design has any more are in no
component's list: the message after the export names them.

The JSON is `{"format":"solidcraft.weld_qa","version":1,"units":…,"welds":[…]}`, one object a
weld with its `sides` nested. Every key is always there; a value that is not known is
`null`, never `0`. The CSV has one row per side under fixed English column names (units in the
name, `.` as the decimal mark), every field quoted, a missing value an empty field, and text a
spreadsheet would run as a formula written with a leading `'`. Both rows of a two-sided weld
carry the same `id`, and `side_count` says how many rows the weld has.

- `joint_length_mm` is a value of the weld, repeated on each of its CSV rows: count it once per
  `id`. It is the whole path the weld runs along, as far as its parts meet, whatever From/To or
  intermittent lengths are laid on it; once for a weld on both sides (the arrow side's) and
  whatever its passes. It is `null` / empty for a weld that runs along no path (spot, plug, stud,
  tack, surfacing) and for one that does not build.
- `deposited_length_mm` is the length laid. For an intermittent weld it is the sum of its lengths as
  they are laid on each side: those left out are not counted, those set on their own count as set,
  and one running past the joint's end counts up to it. For a From/To it is that stretch, no
  further than the joint's end; for any other weld it is that side's joint length. It is not the
  travel summed over passes. In the CSV it is that row's side. In the JSON the weld's value is the
  sum of its sides when every side's length is known. It is `null` / empty where it is not known: a
  weld that does not build, a side that is not laid, lengths the builder could not lay as set, or
  one bead all the way round for both sides.
- `passes` is the saved passes per layer (JSON list, CSV `1;2;3`), with `layer_count` and
  `pass_total`; all three are `null` / empty for a weld with no pass layout. They are one side's: a
  weld on both sides has them on each. Where the other side is laid in others (an uneven X), its side
  in the JSON has its own `passes`, and its CSV row gives all three as they are there.
- A side whose runs are of several sizes (a bent sheet's thin ends beside its bends) gives the smallest
  as its `size` and names each size with the length laid of it: in JSON `runs`, a list of `size` and
  `deposited_length_mm`, there for such a side only; in CSV the column `run_sizes_mm`, as
  `a1.4 104;a3 100` (the sizes that differ, then the length), empty for any other. The lengths add up
  to the side's `deposited_length_mm`, and are left out where they do not.
- `status` and `status_reason` are `null` / empty unless `"with_status": true` or `statuses` is
  given. Then each listed weld is found again on its parts and built on a copy of the design, as
  `weld.status` does, which takes longer: `status` is weld.status's `status` (`built`,
  `no_longer_fits`, `lost`, `ambiguous`, `failed`, `suppressed`, `converted`) and `status_reason` its `why`.
  `statuses: ["built"]` lists only the welds that build. Nothing is saved.
- `execution_class` is the design's (`weld.execution_class`), `null` / empty where it has none.
- Each side has its own type, sizes and spans: `weld_type`, `size` and `spans` of each of the JSON's `sides`, the
  size columns and the column `side_weld_type` of its CSV row. The weld's own `weld_type` is the arrow side's.
- `density_kg_m3` is the density saved with the weld, and `mass_kg` that density times the volume of
  its beads as they are built, both sides together: count it once per `id`. The penetration (`s`)
  of a fillet or an edge weld is left out: it is melted base metal, not deposited. Without a density, or
  where the weld is suppressed or does not build, `mass_kg` is `null` / empty.
- `spots_or_studs` is how many spots or studs the weld has as it is built, those left out not counted:
  a value of the weld, repeated on each of its CSV rows. It is `null` / empty for any other type (tacks
  are counted by `size_n`) and for a weld that does not build.
- `symbol_text` is the text a weld to GOST 2.312-72 has on its symbol; `null` / empty for a standard
  that draws signs, and while the joint standard's number or the weld's code is not given.
- `symbol_standard`, `field_weld` and `all_around` are the symbol's saved settings. `symbol_look`
  holds the parts of its look set on the weld itself (colour, line width and lettering height in
  screen points, font, and in JSON alone `tail_lines` and `jogged`), in CSV `symbol_colour`, `symbol_line_width_pt`, `symbol_font` and
  `symbol_font_size_pt`; `bead_colour` is the weld's own bead colour, and `review` the mark set by hand (`weld.review`, or Review Mark in the weld's menu): draft, checked or approved. A colour is `[r, g, b]` in
  JSON and `#RRGGBB` in CSV; what is not set on the weld is `null` / empty.
- `treatment` is the weld's `preheat`, `pwht` and `low_hydrogen`, in CSV the last three columns; `null`
  / empty for a weld with none.
- `finishing` is how its face is finished after welding (`chipping`, `grinding`, `machining`, `polishing`).
- `three_sides` says the weld is marked as one on three sides of a part, which `gb_t_324_2008` alone has a sign for.

Joint finding (`weld_joints::find_joints`) is part of picking: for two placed parts it
returns where a weld can run between them, from planar faces and straight edges:
inside corners (an edge of one part on a face of the other: T, corner and lap joints)
and flush joints (an edge of each side by side, the faces beside them flush: butt and
edge joints), each with its faces, its straight run and the signed gap at the run's
ends (negative where the parts overlap). It proposes no weld type. The default reach is
5 mm. Curved faces and edges are not searched yet. Two plates set edge to edge give two
joints along their common line, the inside and the outside corner, each once. With more
than two parts picked, `weld_joints::find_joints_among` cuts each run where another of
the picked parts stands on it (a plate standing in a wall's corner, a gusset), so no run
goes through a third part.

`weld.import_points` reads resistance spot-weld points from a CSV file (`path`) or CSV text
(`text`) and saves one spot weld (process 21) a row. The file has a header row; columns are
found by name, in any order: `x_mm`, `y_mm`, `z_mm`, `diameter_mm`, and optionally
`external_id`, `top_sheet` and `sheets` (names separated by `;`). Numbers are plain
millimetres in the design's coordinates. `coordinates` is required. `top_face`: each
point lies on the outer face of its top sheet, within the builder's placement tolerance.
`interface`: each point lies between two sheets and its row names the upper one in `top_sheet`;
the point is moved square through that sheet to its outer face and saved there, and the reply gives
the distance (`moved`). In a gap it must lie on the face of one of the sheets, within the same
tolerance. Otherwise nothing is assumed, moved, merged or skipped: a missing diameter, a point on no face or on
several, a point on two bodies with no `top_sheet`, and a named sheet the spot's line does not
meet are errors that name the row. Every sheet under the spot, named or found, is saved in
`area`, so the builder builds that whole stack or refuses the row. A row at the place of
another row or of a spot the design has (within `duplicate_distance`, 0.05 mm unless given, on
the same sheets) is refused, and so is an `external_id` that is in the file twice or already on
a point of the design. With `"duplicates": "skip"` a row whose id or place the design has already
is left out and listed in `skipped`; with `"update"` the weld with the row's id takes the file's
point, sheets and diameter, and keeps its number, label and other settings (a weld of several spots
is refused: they share one diameter). An id or a place that is in the file twice stays an error.
With both, the reply lists the design's ids of this `system` that the file no longer has in
`missing`; their welds stay. `"group": "Line 1"` puts the new welds in that group of the Welds
folder, and makes it when there is none.
The id is saved on the spot's point as its `source`, with the `system`
the command is given; the same id may be there once per system. Every row is built once before
anything is saved: one failing row imports nothing and the error lists every failing row;
with `"partial": true` the rows that fit are imported and the reply lists the others. Either
way the import is one undo step. In the app, Import Weld Points on the Welds folder's right-click
menu, or in the command search, opens a window that asks for the file and these choices and then
lists what became of every row.

## Weld-on Parts

**WELDMENTS → CREATE → Weld-on Parts** places a stud, weld nut, weld screw, earth tab, insulation pin or boss together with
its weld, in one undo step. The part is a standard part: it has its row in the bill of materials and counts in the
mass. Its weld is an ordinary weld in the Welds folder.

1. Find the part: type a name, a standard or a size, or pick a group, and click its picture. Then set a listed size or
   **Custom**, and the length. **Change part** goes back to the pictures.
2. Click the places: flat faces, the rim or wall of holes, or sketch points on a face. Studs and pins go on a tube or a
   round bar too, and a row of them runs along it, or round it with a direction across it.
3. Or click one place and arrange a row, a grid or a circle from it. Without a direction, a row runs along the
   longest straight edge of the face.
4. **OK** places the parts. **Apply** places them and keeps the panel for the next ones.

Clicks on a bare flat face become points in one sketch on that face, with dimensions to the plate's edges or, on a round
plate, to its centre. All weld-on parts on the face share that sketch, also one of your own that a part stands in already.
The dimensions are whole steps of 0.05 mm, or 0.005 in. The sketch hides itself; its eye shows it again. Change a dimension there to move a
part. Scripts ask for the points with `sketch: true`, or with a sketch's name.

The line at the bottom says which process welds the part. A place where the part does not fit is left out, with the reason. No hole
is drilled: a nut on a plate without a hole, or on one too narrow for the collar under it, is placed with its collar in the plate, and that is
told. Only a hole wider than the nut is refused.

In the history the parts of one **OK** are one step after their sketch: a folder with all that makes the part and seats it. Double-click it
to change all of them; its arrow shows what is in it.

Double click the part in the tree or its step in the history to change its size, length, material or arrangement: its weld
follows and keeps its number. Double click one of several in the view to change that one alone: it becomes a part of its own. Several of one
part have one symbol, with their number and spacing, or with their number in the tail where they are not evenly in a row. Deleting the part deletes its weld. With the weld alone deleted the part stays, and
**OK** in its panel welds it again. A copied part comes without a weld.

| Part | What is drawn at its foot |
|---|---|
| Stud or pin, drawn arc (783) | the weld collar, with the sizes of ISO 13918 where it gives them |
| Stud or pin, short cycle (784) or tip ignition (786) | a thin ring, and a melted layer under the foot |
| Threaded weld-on end, threaded boss, earthing boss (135) | a fillet all round |
| Earth tab | a thin ring round the disc under its foot, and a melted layer under that |
| Flanged nut, weld screw | nothing outside; three melted spots at the rim |
| Square nut, hexagon nut | nothing outside; four or three melted spots at the corners, which show a little |

The sizes of rings, layers and spots are drawing sizes, not taken from a standard. The
sleeve and the paper of an insulated cup head pin are shown in the drawings only: no source gives their sizes. A locking nut's thread is
squeezed a little, which is not drawn. The nut tables (ISO 21670,
DIN 928, DIN 929) were gathered from suppliers and not read in the standards. `weld.part.library` says of every kind where its sizes were
read, whether they are one maker's and which are in no source.

A part with a metric thread has it noted on its face. **Modeled thread** in the panel cuts it into the part instead, which takes seconds; the
preview stays plain. Where the thread would end at the plate it stops a little short of it.

In the **Weld** panel, type Stud welds a stud that is there already. A click on a bare plate opens Weld-on Parts.
Scripts use `weld.part.place`, `weld.part.edit` and `weld.part.library`.
