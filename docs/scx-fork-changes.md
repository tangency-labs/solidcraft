# What the fork changed in SolidCraft

**This file and [`scx-fork-commits.tsv`](scx-fork-commits.tsv) describe the fork at `f5733d3d3f2`.** What came later is in [section 4](#4-since-f5733d3d3f2): each new topic or behaviour decision gets a row there, together with its entry in [`scx-behaviour-decisions.md`](scx-behaviour-decisions.md).

This lists what the published fork branch changed compared with SolidCraft's main, by topic. It is there so that nothing is lost when the move to the new geometry kernel (scx) lands in pieces. The public plan is [#42580](https://github.com/tangency-labs/solidcraft/issues/42580).

- **Compared:** the fork's `scx-prototype` at `f5733d3d3f2` with `6589c047a1d` (2026-12-28), the main it was last merged with. 1,246 commits without merges, 3,223 files.
- **Which commit belongs where:** [`scx-fork-commits.tsv`](scx-fork-commits.tsv) gives every one of those commits one topic number, or `N` for housekeeping (formatting, build fixes, lock files). `also` names other topics the commit is part of, where the decision list or a format step shows it. `how` says how the topic was given: `read` by hand from the subject, `rule` by a script's keywords and then looked over, or `guess`.
- **How sure it is:** topics were written from the commit subjects, the decision list and the format notes. The code of each commit was not read, and nothing was built or run. 115 commits hold several changes at once or say little, and their topic is a guess (`guess` in the file).
- **Not covered by the commits:** the branch also has 207 merges, and conflicts were solved in them. 707 of the 3,223 files differ from main without any ordinary commit touching them, more than half of them in the kernel crates. Some decisions also came in with a merge; those are marked "(merge)". A piece taken from the fork by commits alone can therefore miss something, so compare the files as well.

## 1. Topics

**Groups:** A = useful on either kernel, B = needs scx, C = different behaviour, D = file format, N = not meant for main.
**Decisions** are the numbers in [`scx-behaviour-decisions.md`](scx-behaviour-decisions.md).
The list also holds decisions that are not built yet, such as 216. This table doesn't mark those: the entry's own status says so.
**Upstream** says what our commits and notes name; the issue tracker was not looked at again. "Related" is an issue or pull request on the same subject.
**In plan** says whether #42580 has a line for it (read on 2026-12-29). A "no" with a decision number can still be found through the plan's link to the decision list.

| No. | Area | What changed | Group | Decisions | Main commits | Upstream | In plan |
|---|---|---|---|---|---|---|---|
| 1 | Kernel layer | `crates/kernel` works on scx's bodies directly; solidcore's adapter, `crates/smlib` and the record types in `kernel-api` are gone. | B | – | `c00671fc726`, `0ac49605c12`, `7415921ed6a`, `c8d3ff0fa90` | #42580 (the plan); not started | yes |
| 2 | Kernel layer | Kernels hand bodies to each other as scx's neutral body model, with STEP as the second way. | B | – | `b304383e84b`, `19adf1f25b5`, `f2b13d77ce3` | part on main: #42711; #43567 open | yes |
| 3 | Kernel layer | The app and the feature crates ask the kernel questions about a body and don't read the kernel's own record. | A | – | `627a913ce58`, `f5324a1b839`, `106e4671db4`, `e5b80baae8a` | part on main: #43125, #43127, #43128 and others | yes |
| 4 | Shared maths | Value types and maths come from scx's base crates, through `crates/values`, `crates/math` and `crates/geom`. | B | – | `6618ff1ee8d`, `82381e5dd60`, `df5d7673d94`, `3bfbb6667c2` | not started | yes |
| 5 | Shared maths | Sines, roots and other such functions are scx's correctly rounded ones, so a result can differ from main in the last bit. | C | 19 | `5aead202314` | not started | no |
| 6 | Shared maths | Geometry helpers (outline tidies, junctions, helix, points on faces, distances to a curve) call scx in place of SolidCraft's own copies. | B | – | `3ff3a594412`, `bb2240ff51e`, `204efa4d98d`, `8b9a184c0f6` | not started | yes |
| 7 | Kernel layer | Every kernel call has a work limit and stops when the user cancels; a search that ran out says so. | B | – | `42422783abd`, `6c674dc0e26`, `a91914a0277`, `928ad3149d4` | not started | no |
| 8 | Kernel layer | The kernel stamp and the model cache go by one digest of scx's results; the result number per operation is gone. A design without a stamp counts as built on solidcore. | B | 10 | `0857b60d075`, `fa461a934fc`, `ef4a6e4613a`, `31b0d77181a` | not started | no |
| 9 | Kernel layer | Faces and edges are named from the history scx reports of each operation. | B | – | `cb8bc4ea70d`, `81eaefcc255`, `a386ea21cc0`, `4560e526d55` | not started | no |
| 10 | Messages | What scx refuses is told in the app's own words: the kind of fault, the place, no internal codes. | B | 38, 56 | `50e6cebce51`, `e194675bb2a`, `7f9cc648a06`, `029f1da6005` | not started | no |
| 11 | Missing in scx | What scx can't do yet is refused by name: T-spline sheets, a 3D Blend Curve above Tangent, an Edit Face move that follows an expression, a surface loft between closed sections in one plane, and the adapter's own list of gaps. | C | 185, 219 | `24ef61965d0`, `e0edd9375b2`, `be2aa7e34f6`, `04df12f1048` | main has these features (#38282, #35062, #37565, #40389) | no |
| 12 | Kernel layer | The adapter follows each new scx version: changed arguments, new answers, new kinds of refusal. | B | – | `01f45cf3321`, `098d4e71d81`, `52df57585d0`, `b54744d8649` | not started | yes |
| 13 | Kernel layer | Main's later changes to files the port had replaced were carried over by hand at each merge. | B | – | `df3c9a2011a`, `297f4dc5fed`, `aa8bb5626de`, `0420d87e39c` | not started | yes |
| 14 | Display | The GPU renderer takes scx's surfaces of revolution, and faces that reach a pole. | B | – | `309e138a39b`, `3ba28f5cb43` | not started | no |
| 15 | Web app | The browser build has its own path for sampled displays. | B | – | `eeeb906f546` | not started | no |
| 16 | Checks | The check after each feature looks only at what the feature changed; the full check runs at save and export, and warns but never blocks the file. | C | 7, 12, 22, 40 | `8376c4db583`, `226389b7c3d`, `425d4817544`, `154c488e581` | not started | no |
| 17 | Checks | "Certify geometry" off samples as solidcore did, on proves; a feature refused with it off is not run again proved. | B | 8, 16, 35 | `cc848c3a581`, `2d6a443b9e3`, `33390470097` | not started | yes |
| 18 | Checks | With "Certify geometry" off, a refusal found on another core is tried again, as on one core. | A | – | `6862e6dcf76` | issue #34565 | yes |
| 19 | Checks | What was sampled and not proved is told in plain words, in the body's details or as a warning. | B | 133 | `7ca05d7e5e1`, `84a93d66d28`, `3d0017e620b`, `3bf594af351` | not started | no |
| 20 | Export | An export names the faces it wrote unproved and says when the file is marked not certified. | B | – | `e5663889a3f` | not started | no |
| 21 | Checks | A check on request lists what is wrong, what stayed undecided and what is not proved, each on its own. | C | 157 | `e4cd7c262b7`, `a12ce1392dd` | not started | yes |
| 22 | Messages | Every warning the kernel gives of a result is said on the feature, once. | B | 175 | `6640b2d8b06`, `90dd1cd66c0` | not started | no |
| 23 | Checks | What counts as sound follows main's rules on scx's check: closed sheets, touching corners, faces that fold. | B | – | `47fa9d45d6c`, `d2437e961ea`, `4bf811c298c`, `b89af8e1b37` | not started | no |
| 24 | Tolerances | Anything thinner than the design's resolution is absent from the result, and the feature says so. | C | 17, 32 | `c2f248dc768`, `4deb31b3961`, `eedba5a3f5a`, `9332ef44dfb` | not started | no |
| 25 | Tolerances | Two bodies whose gap is within a fixed small bound count as touching, and a cylinder that touches a slab along a line joins as a second body. | C | 31 | `7d899e317da`, `039fa0c47d8`, `be75b44da21`, `3584d037f73` | not started | no |
| 26 | Tolerances | Model limits: a move past the largest coordinate is refused, and a box side of exactly 0.00001 mm is a box. | C | 218 | `e67130a3a5e`, `0593b99858c`, `b4f75f06d80` | main has the box rule (#42630) | no |
| 27 | Names | A sphere's pole and a cone's tip are no edges: not drawn, not picked, not numbered. | C | 57 | `ba2e86d494b`, `06bd794ca0b`, `29c4db59494`, `99c41d83223` | not started | yes |
| 28 | Chamfers | A chamfer by distance and angle builds the true angle, and is refused where no such chamfer exists. | C | 1, 108 | `6a688a01157`, `c5d07c7b54d`, `aa4cda81530` | not started | yes |
| 29 | Chamfers | A chamfer's setback on a curved face is measured along the face. | C | 99, 178 | `182fcb1d330`, `5c205a7cef2` | not started | no |
| 30 | Chamfers | A chamfer that would come out at another size than asked is refused, or says "built at X instead of Y" where the section bends. | C | 67, 225 | `420db375287`, `54e40b17e6c`, `8f5a0f9c919` | related: #41301 | yes |
| 31 | Chamfers | A chamfer runs on past a narrower corner chamfer, down past the end of its edge, and is one face across a seam. | C | 4, 5, 143 | `84a7c2fb2ae`, `1a07e1d499c`, `e53e08341e0`, `e375788dd9f` | main has part (#33634) | no |
| 32 | Chamfers | Chamfers that meet are built with their overlap taken once, and equal chamfers past corner rounds build. | C | 26, 50 | `4aa2a5ed93d`, `ab978a08004` | related: #15984 | no |
| 33 | Chamfers | Two chamfers wider than the flat between them meet in a ridge; "One Plane" in the window asks for one plane. | B | 168 | `16586619769` | not started | no |
| 34 | Chamfers | There is one rule for chamfers at a knife edge, with no "as before" form for older designs. | C | 90 | `28ed480a4ef` | main differs (#33301) | no |
| 35 | Chamfers | On an upright edge the first distance goes by the shape, not by how the edge was made, and Flip swaps it there too. | C | 195 | `eb9d2133353`, `bf54dd80ccb`, `bf212e44390` | related: #41384 | no |
| 36 | Chamfers | A Vertex Chamfer as long as its edge cuts to the far vertex. | C | – | `a0c2f36749e` | main has it (#32077) | no |
| 37 | Rounds | A variable fillet is a rolling ball, its radius evenly spread along the edge's length. | C | 2, 3, 130 | `afcf00ef9a1`, `aa4cda81530`, `79c557e3d9c` | not started | yes |
| 38 | Rounds | A variable fillet's radius law runs once along all picked edges, a closed loop included. | A | 103 | `049568883be` | not started | no |
| 39 | Rounds | A variable round may have radius 0 at both ends of its edge. | C | 211 | `e45f1bf68db` | not started | no |
| 40 | Rounds | A round wider than the face beside it keeps that face's far edge, for every edge of a fillet, or rolls past it when asked. | C | 48, 51, 80, 87, 214 | `b5f082fca15`, `fdd3e7942bf`, `f802fbca4bb`, `a9021da33ec` | main has the choice (#30466) | no |
| 41 | Rounds | Rounds of one fillet that cross are made one after the other, larger first; a pick on an edge that a larger round removes is still rounded. | C | 18, 39, 44, 166, 190 | `9cdc6926a82`, `37122e39335`, `b9f1ba9ffa9`, `7642c4b82c2` | not started | no |
| 42 | Rounds | A round or chamfer wider than its step ends at the foot of the step, and says when it no longer reaches the top. | C | 171, 179, 222 | `a7c6ab76758`, `c9599771150`, `49dd4103568` | related: #38511, #38792 | no |
| 43 | Rounds | Pins and bosses beside or above a round stay; a round that runs over a low pin or tube covers it. | C | 125, 170, 207 | `980b45b0036`, `e813bd3abd9`, `ecc60a1a967` | related: #36692 | yes |
| 44 | Rounds | A round or chamfer that reaches a closed cavity opens into it. | C | 129 | `67800e4a04d`, `79c557e3d9c` | main has it (#34856) | no |
| 45 | Rounds | "End on Curved Face": a new round ends on the tangent plane of a curved face, or follows the face as asked. | B | 182 | `83da8278e20`, `55be5a0d569`, `c57e4df5244`, `271909b05d4` | not started | yes |
| 46 | Rounds | "Ends": a fillet or chamfer stops at the picked edge's end or runs on, for all ends or for single ones. | B | 154, 206, 216 | `86b91badd07`, `529c3655042`, `bd44d8fdff6`, `78ac083a7c9` | not started | no |
| 47 | Rounds | Corner styles for fillets (auto, setback, rolling ball, G2), also per corner; a style that can't be built is refused with "Use Auto". | B | 93 | `5667e4006ae`, `9b70bf67280`, `1ad97fb1b9d`, `c7a74391ab2` | not started | yes |
| 48 | Rounds | Corners where rounds of different sizes meet are the exact surfaces, or are refused. | C | 138, 145 | `c8fad8ae111`, `6515e8a4a63`, `0e3beafbb1f`, `beae8e2da43` | not started | no |
| 49 | Rounds | A round is one face where only a seam crosses its neighbour. | C | 144 | `beae8e2da43` | not started | no |
| 50 | Rounds | An edge that a slot parts gets one round or chamfer that runs through behind the slot. | C | 188 | `296df933678` | main differs | no |
| 51 | Rounds | A round or chamfer that runs into a cylinder wall tangent to its end plane ends square there, with a cap. | C | 102 | `35de2d928d9` | not started | no |
| 52 | Rounds | A round or chamfer that cuts through an edge nobody picked says where. | C | 148 | `373a6089984` | not started | no |
| 53 | Rounds | A pick that can't be honoured gives a valid body and a visible note naming the pick. | C | 29 | `be94f28dea2`, `d4b99efc7ff` | not started | no |
| 54 | Rounds | A feature that loses all it stands on to a round is carried on to the new surface; a thread or shaft spline that would leave a round behind is refused. | C | 187, 221 | `296df933678`, `d643cd50804` | related: #36291, #42589 | no |
| 55 | Messages | "Too large" names a size that builds, not "the largest that fits", and the search stops when size isn't the cause. | C | 181, 184 | `4fe13facdf2`, `120d93e7d90`, `082394c2959`, `c0312af2240` | not started | no |
| 56 | Rounds | Where a loose edge of an imported part stops a round, the message names that edge. | C | 204 | `8e65fdeb46a`, `6547d1023b6` | not started | no |
| 57 | Rounds | A blend carried on over an opening or a wall is refused, not closed over. | C | – | `94f5fde56d1`, `1d7578ad5ed`, `7c4d4b1628f` | not started | no |
| 58 | Rounds | G2 corners and patches are held to the allowed curvature, also where scx matched the patch. | B | – | `9f8d6efb564`, `a0717fa285c`, `64246f38986`, `e8e01ca4dbd` | not started | no |
| 59 | Rounds | The tangent chain passes on a stopped test, notes when it was decided on a sample, and ends at a setback patch. | B | – | `c2fa7f04655`, `314063ee8ea`, `b5d757fa93a` | not started | no |
| 60 | Lofts | A loft holds the angle asked at an end along the whole end; a saved loft keeps its old rule until someone changes it. | B | 159 | `236a4da4eab`, `0f62768edaf`, `527a99314ac` | not started | yes |
| 61 | Lofts | A loft or sweep whose wall would pass through itself is refused by name. | C | 131 | `79c557e3d9c` | not started | yes |
| 62 | Lofts | How a loft spaces its sections and where circles start follows scx: shared parameters, distances between control points, one angle for circles. | C | 23, 122, 140 | `adb5c30ed56`, `503d458f641`, `5f0a8269765`, `699f41046fa` | related: #34991 | no |
| 63 | Lofts | Lofts and sweeps are held to their rails within 1/10,000 of their size, follow one rail by bending, and may have rails when they end in a point. | C | 6, 115, 223, 233 | `fd3359b9d05`, `5908af27553`, `98155b9f46b`, `bdd0512a3ab` | related: #33625, #36339 | no |
| 64 | Lofts | A loft or extrude keeps its region when a line that cuts it becomes construction. | A | 101 | `04e8eb31bee` | not started | yes |
| 65 | Lofts | A loft or blend that leaves a round edge smoothly stays on one side of it all the way round. | C | 217 | `c4a40658a32`, `15a0b7e91d6`, `7d8c8d8485c`, `b5d7e6a5d8a` | related: #37918 | no |
| 66 | Lofts | A loft or a Boolean says where its one solid touches itself at a point. | B | – | `842330b2203` | not started | no |
| 67 | Sweeps | A sweep trims its legs in a mitre at a sharp corner, and a whole turn is swept in halves and joined. | C | 36, 46 | `a25a5298cc6`, `d343f7dcd1c`, `4bccd821771`, `58ae74e652f` | not started | no |
| 68 | Sweeps | A sweep round a bend tighter than its profile cuts round it, or is refused naming the fold. | C | – | `f351d683740` | not started | no |
| 69 | Extrude | An outline that crosses itself is refused; solidcore built its signed area. | C | 54 | `25d7b96538a`, `18932070924` | not started | no |
| 70 | Extrude | Walls that lean together and meet before the end asked for are said on the feature, Through All included. | C | 152 | `5be99163446`, `61d83238eea`, `11797bec7be` | not started | no |
| 71 | Extrude | Walls are as drawn: a circle's wall is one face, a spline's spans one wall, arcs of one circle one wall; an extrusion without caps is one sheet. | C | 128 | `75ae9f74535`, `94be97b36fc`, `cdbc015e229`, `95cf472ed30` | not started | no |
| 72 | Extrude | To Next, To Object and turned revolves end on the nearest exact face. | B | – | `040f4a57ef9`, `cedd6e1fc64`, `aaee4b40f12`, `e893409d496` | not started | no |
| 73 | Threads | Threads, coils and helical holes are scx's screw surfaces; a thread saved before cone tips keeps the end it had. | C | 25, 134 | `eda9c549446`, `64e0752cd51`, `66606ec1019` | main has the cone tip (#34549) | no |
| 74 | Offset, draft | A gap or a used-up face is said on the feature, and Draft and Offset Face name what no longer meets. | C | 137, 172 | `75e8a1d1728`, `621ffcfc35f`, `9103c8449fd`, `87e109109e8` | not started | yes |
| 75 | Offset, draft | Offset Face on a pocket's floor cuts a spanning step and leaves ribs and pins, a round tip follows its side, and sheets offset apart stay joined only along edges they shared. | C | 139, 167, 169, 197 | `35686f1a4f0`, `71e69cb566c`, `8bbcbc404c9`, `5474983719d` | related: #37343 | no |
| 76 | Shell | Shell says why it fails or what stays closed: walls that meet, insets that part, an opening that stays shut; a barrel past its axis and an opened round end build. | C | 43, 52, 53, 149, 224 | `b4dda3b2916`, `d3c19b47c6e`, `622df4130e0`, `77198c9e0c9` | related: #18284, #42475 | no |
| 77 | Offset, draft | A wall fitted less closely than usual says how accurate it is. | C | 198 | `ec6f5f0ddc6` | not started | no |
| 78 | Thicken | Thicken fills the corner between two sheets that don't quite touch, or says where it stays open. | C | 202 | `6938daaa109`, `73a8911b4ec`, `c70705d6711` | not started | no |
| 79 | Draft | A draft of 0° saved by the port's earlier builds stands a face upright and says so when it was tilted; a new one is refused, as on main. | C | 95, 262 | `c0f6db80941`, `39ece962700`, `65d1a443747`, `4263d4f28c6` | not for main | no |
| 80 | Draft | Parting Draft names overhangs and undecided faces, and a face kept undrafted must meet its neighbours at an angle. | C | 141, 142 | `beae8e2da43` | not started | no |
| 81 | Holes | A hole that can't leave out the material above it is refused with a reason, not drilled through it. | A | – | `ac0db37ddf2`, `22c8d3c77e9`, `e2a0a3febf0` | not started | yes |
| 82 | Holes | A hole clears all start-face material inside its footprint, even past a slot. | C | 41 | `1e03b5ce323` (merge) | not started | no |
| 83 | Holes | A hole starts on the exactly nearest face, and a hole callout reads four sides round the rim. | A | – | `2ea94a631f1`, `90b2a4b5228` | not started | no |
| 84 | Delete Face | Delete Face takes a later round off and puts it back, and names or takes what hangs over the edge. | C | 118, 176 | `a3539905e15`, `8ce1570d7ab`, `f72ebc573a7`, `0d3b37e1f54` | related: #30837 | no |
| 85 | Offset, draft | The wall under a dome cut off flat runs on to the outside of the body. | C | 150 | `cf94d11d628` | not started | no |
| 86 | Surfaces | Mutual Trim cuts only where a surface really crosses the other: a line of contact is no cut. | C | 110 | `5163a3fad00`, `645fcf6fadc`, `85eafa56f3a`, `9a385a9314f` | not started | no |
| 87 | Surfaces | Surface Fillet and Chamfer extend every side that reaches the other surface, and bevel both legs of a V. | C | 229, 232 | `22dcdc294bf`, `9234e9e32b6`, `66fbc71dee6`, `e46d472feb0` | main has part (#36215, #37815, #42906) | no |
| 88 | Surfaces | Surface Extend moves each edge by exactly the distance typed, runs Tangent off flat, and refuses an extension back through its own face. | C | 124, 147 | `f18ed9b857d`, `9bba2c7aed6`, `ccf0f614a46`, `51c4f4ad4f3` | main has part (#31971, #34464) | no |
| 89 | Surfaces | Blend Surface turns a chain's corners in a face for each side, and is sewn within its own gap or refused. | C | 227 | `859448f202b`, `5570e2b7ee6`, `b747bf03d63`, `1facce10a9e` | not started | no |
| 90 | Surfaces | A Ruled Surface takes the sharp edge at a closed rim, and keeps its side when its edges are edited. | C | 212, 231 | `7cc456e6446`, `d1010f1be88`, `ed379a5472f` | related: #41013, #43662 | no |
| 91 | Surfaces | Edit Face, Rebuild Surface, Fair and Surface Match run on scx's control nets; older net edits are read by the steps before them, and a face turned over since is refused. | C | 205, 210 | `09c40c66778`, `3411fce5ebf`, `5c3698e96a8`, `298654f1e11` | not started | no |
| 92 | Surfaces | Three or more sheets may share one edge: which way they face, what a saved pick finds and what is refused there. | C | 116, 126 | `297dc35f0bd`, `a5dce0bfcbf`, `eae399e9317`, `3faa471cb9f` | not started | no |
| 93 | Surfaces | Midsurface joins walls at a slight kink, and a sheet faces the way its saved pair says. | C | 109, 121 | `4770e5b3e47`, `858104729fd`, `7b6f9c98ffa`, `02d171527ea` | related: #36535 | no |
| 94 | Surfaces | Boundary Surface and Patch run on scx's fill, with a whole rim taken where a seam cuts it. | B | – | `93a9e514f36`, `8f2615f329e`, `4045566989a`, `47d6989ea34` | main has the rim rule (#27910) | no |
| 95 | Names | Pieces and edges of the same name are numbered by exact position, not by the kernel's order or a mesh. | C | 27, 28 | `4ea199e94e0`, `faa50c81dba`, `f57c07ae87b`, `7918280829b` | not started | yes |
| 96 | Picks | Decisions that read the display mesh now read the exact faces and edges, a pick's point and depth included. | A | 47, 49, 58 | `d2d0de38146`, `7512f74f391`, `17afd257909`, `1d186a34921` | part on main | yes |
| 97 | Picks | Where two corners share a pixel, the one nearer the eye is taken. | A | – | `42baf0ac1a9` | not started | yes |
| 98 | Picks | A pick shared by two touching bodies goes by the other picks. | A | – | `e89aa1a65cf`, `98648a4369a` | not started | yes |
| 99 | Picks | A double-clicked face opens the feature that made it, also on placed copies. | A | – | `1a218730137`, `b8da4e0d068`, `fba53ddf1bb` | not started | yes |
| 100 | Picks | A pick lost because an earlier feature failed names that feature, also after the design is opened again. | A | 100 | `33d57f4128c`, `dcc59802161`, `581a97d74bc`, `da45d791fed` | related: #12139 | yes |
| 101 | Picks | A feature attached to a face that a later cut splits covers every piece; one that needs one face takes the largest. | A | 94 | `44ee26a1a7f`, `a4a78772fa7`, `cbe4f66c7f3`, `1c873b67f7b` | not started | no |
| 102 | Names | A piece named after its body followed a rename; taken back on 2026-12-29, because main keeps each piece's own name. | C | 34 | `6b2c5795b2c`, `9052c41e761`, `dba123ae087` | main has its own rule (#40814, #40993) | yes |
| 103 | Picks | A saved blend pick whose name is gone is found by its saved point among that feature's faces or between the other picks. | C | 33 | `9f1b5d98864`, `4622852ba51`, `729e909c1ce`, `43ef1af3150` | related: #15226 | no |
| 104 | Messages | Messages number a body's faces, edges and vertices from 1. | A | 98 | `40c5f8237ed`, `bc27a414f5a` | issue #34670, PR #34727 | no |
| 105 | Names | A torus's curved face is named by its role, and old numbered picks still find it. | A | 104 | `b3c7d9fee89`, `2eb0fb5ddf3` | not started | no |
| 106 | Picks | A pick on one piece of a parted edge, at a loft's corner, on a stacked copy or on a round of one face goes by its saved point. | C | 189, 192, 213, 215 | `6f5b0c07cfc`, `fe1585b22a4`, `4e2aae45dcf`, `750695995fa` | not started | no |
| 107 | Saved designs | Picks saved on solidcore, on a piece of an edge cut at a seam or on a face named by its place alone, are found on scx. | C | 151, 156 | `d1f5119fcaf`, `40b177e72e4`, `acb3c6f2376`, `73e9ed6d5d1` | not started | no |
| 108 | Scripts | A pasted or scripted step keeps its names as recorded, and pasting takes a body only whole. | C | – | `35446255e30`, `77756dd02d8`, `87ca16be805`, `3379f70919e` | not started | no |
| 109 | Saved designs | A rebuild counts as "the same" only when proved the same solid; one that differs is kept as saved and said. | C | 97, 135, 146, 174 | `eb1cf6038d5`, `962e74a8426`, `e525b1a8ff8`, `0e58391587a` | main compares its own way (#34113) | yes |
| 110 | Saved designs | A saved body this build can't read fails its feature by name, and its data is kept. | C | 112, 123, 155 | `5fca055f7cb`, `da00cb2d915`, `adf13bb37f9`, `5ac0ac25866` | not started | yes |
| 111 | Saved designs | A body kept as saved is there once when its feature builds again. | C | 180 | `fe24ed5c5b7` | main has it (#38762, #40408) | no |
| 112 | Saved designs | A body the saved design lacks is left out on opening, and a linked assembly opens without records that can't be read. | C | 208, 209 | `6b092c3f06e` (merge) | main has it (#37589, #39791, #41648) | no |
| 113 | Saved designs | A part an older version showed at the wrong size opens at its right size and says so. | C | 230 | `62481affe62`, `e22b43a1853`, `0f83b96755a` | related: #42759 | no |
| 114 | Sketches | A saved projection or body section keeps its curves and its regions when the kernel reads them as other curves. | C | 65, 196, 200, 201 | `260ac2667dc`, `bf212e44390`, `88df2ed00a9`, `6547d1023b6` | not started | no |
| 115 | Saved designs | Surfaces, lofts and revolves of older designs keep the side and the closing they were saved with. | C | – | `0515f82f6d6`, `cde28a32892` | not started | no |
| 116 | Saved designs | Bringing an older design up to date builds each feature once. | B | – | `7b26446ddc1`, `57608867ce7` | not started | no |
| 117 | Patterns | Copies of a body carry its rounds and are blended again with a later round; what is still refused is said. | C | 194 | `ec6f5f0ddc6`, `bf212e44390` | main has it (#34474) | no |
| 118 | STEP import | Each STEP file is read to its own stated accuracy, and larger gaps are taken in with a note, not marked for repair. | C | 9, 11, 153 | `5eedc0c5da4`, `e685ef4fb15`, `adba54d212f`, `6957fb88ec2` | not started | no |
| 119 | STEP import | Repair Part is offered for parts that came in open or with faces left out, and mends curve cusps without raising a tolerance. | C | 13, 21, 119 | `60a9c020dc5`, `809be46f811`, `17f0287d752`, `390fa114161` | main has the cusp repair | no |
| 120 | STEP import | A broken STEP file opens with what can be read, and names what it left out and in which part. | C | 85, 88, 132 | `cae2f04a7dd`, `8c9e1149f8b`, `72dba1b5766`, `01690f53859` | not started | yes |
| 121 | STEP import | A 3D scan or point cloud in a STEP file is left out and said. | C | 199 | `e90f7280fd4`, `e9bdbce5559` | not started | no |
| 122 | STEP import | Construction geometry, plies and alternative shapes are no bodies of a new import. | C | 177, 186 | `b168981569d`, `ad80e18aa77`, `51f1c113b2a` | not started | yes |
| 123 | STEP import | A part given in several shapes comes in as the best one that can be read. | C | 226 | `28f77c44971` (merge) | main has it (#36644, #40762) | no |
| 124 | STEP import | A flat that contradicts its own loop follows the loops, and a shell that points into the material is turned. | C | 173, 191 | `214da5c518d`, `143e20a4e52`, `52125b43b52` | related: #25090 | no |
| 125 | STEP import | Every body of a STEP surface model comes in, with the model's layer. | C | 120 | `211c8e07f54`, `6ceb18226ef`, `4b54db2ff5c` | not started | no |
| 126 | STEP import and export | Part numbers, revisions, product names, units and layers are read and written as main does. | B | 96 | `27bb8453083`, `565c6b762c8`, `88a22fc5ece`, `b1518185617` | main has it (#30509) | no |
| 127 | STEP import and export | The physical materials in a STEP file are read and written. | B | – | `ab46254e1d5`, `94cbcdd36f1`, `1325b2c45e7` | related: #25702 | no |
| 128 | STEP export | Dimensions and tolerances go into STEP as AP242 data; an export that would lose part of them is refused. Reading them back is not there yet. | B | 127 | `a5dd08acd85`, `235adec50d4`, `b20e94039b7` | not started | no |
| 129 | Export | A closed surface is exported to STEP and IGES as a surface, and Remove History keeps it one. | C | 136 | `a12ce1392dd`, `a0dfa40bf28`, `b4010faa9d7`, `c033cbafcae` | main has it (#35269) | no |
| 130 | Files | STEP, IGES and mesh exchange run on scx, with warnings that say what was left out or repaired. | B | – | `541be5de00b`, `3d7e0d44c59`, `15320d5ffe7`, `f49dc330aca` | not started | yes |
| 131 | STEP import | A large STEP file is read on all cores with honest progress and a stop, and a file that may need too much memory is warned about. | A | – | `84c651237c3`, `e3e17aeacc2`, `3c4bece7509`, `588106deb58` | not started | no |
| 132 | Mesh export | An exported mesh shapes flat and curved faces alike or not at all, and is never written with a hole. | C | 83 | `26511642c45` | main has the choice (#24520, #25950) | no |
| 133 | DXF | 3D DXF import reads arcs through scx, and an arc from an angle to itself is left out by name. | C | 113 | `faa8ed81bf7`, `914923791cd`, `23522c0adc7`, `976aa52f4e6` | not started | no |
| 134 | SVG | SVG paths that cross themselves come in as the area their fill rule fills. | A | 62 | `b4769c653ce`, `56e223fb784`, `0c53f93ea6a` | not started | yes |
| 135 | KiCad | A KiCad outline that touches itself is cut into loops. | A | – | `b08bd458bf2`, `cd8f226178c` | not started | no |
| 136 | Other formats | Exact bodies go to and from Rhino, USD, Creo and CADIR through scx's neutral model. | B | 81 | `ec0a9e3bcff`, `c434895c818`, `da2199ecda6`, `5181a6f5ded` | not started | no |
| 137 | Other formats | The exchange snapshot's record is the body as scx's neutral model. | B | 69 | `20149d28b84` | not started | no |
| 138 | Display | Meshes are sampled first and refined when you zoom in; a proved mesh is made only for a certified export. | B | 20, 24, 37, 42, 45, 82, 84 | `e8f01c89297`, `1c866a5cef8`, `38953b6a79d`, `582da790e42` | not started | yes |
| 139 | Display | A face the display leaves out is named on the body's row, and is never exported or measured as a hole. | C | 30 | `a9c70154801`, `b9ecedb5106` | not started | no |
| 140 | Display | A failed operation marks its place in the viewport (`Failure locations`). | A | 86 | `653a4b23cbd`, `fd1a8f33d58`, `098ab3d4458`, `32c6aaf314c` | issue #34569 | yes |
| 141 | Display | Hovering a feature highlights every place its warning names, in the warning's yellow. | A | 106 | `2371e94f9f3`, `3c7f7ac8ef3`, `1c105795584`, `526eae7bfe6` | issue #34569 | yes |
| 142 | Drawings | A hatch dot finer than the model's resolution is still drawn. | C | 60 | `e199f8c0b33`, `fd367c6947f` | not started | no |
| 143 | Drawings | Exact drawing views, their boundaries and overhangs come from scx's hidden-line data. | B | – | `d53e80d35ef`, `3a70ff535ef`, `30d0bd0382e`, `14910388602` | not started | no |
| 144 | Display | Previews are drawn from sampled meshes and follow while a coil's or a primitive's size is dragged. | A | – | `a4abafe2c64`, `7613e921a4a`, `4039938acd8` | issue #34540, PR #37030 | no |
| 145 | Display | A body with no mesh no longer has every body's box worked out at every call, and the scene key is taken before the scene is built. | A | – | `cf3db6dd903`, `32c8bad87dd`, `230bee4173e`, `74ca15fb626` | not started | no |
| 146 | Windows | A refusal scrolls into view, and messages beside a tool window ask for the height they need. | A | – | `3657d296c7b`, `1463cd3edfb` | not started | no |
| 147 | Measuring | Each measured answer says whether it is exact, a bound or not decided. | C | 203, 220 | `333bd482f07`, `e44b0b0af8b`, `1d11b7d6e49`, `f5c25d14970` | related: #42521 | yes |
| 148 | Measuring | Clearance and Interference follow the design's "Certify geometry": sampled when off, proved when on. | C | 193 | `3675bde6d00`, `f6e9e712111`, `b38c24145b8`, `51e130d8d8b` | not started | no |
| 149 | Contact | Check Contact, Interference and joint drives give a certified depth or bound, and pairs too near to tell are listed as not checked. | C | 91, 92, 114 | `ef4aa8c1fd8`, `a153db5ede8`, `f526ee88a00`, `d51427050ca` | main has the depth query (#33126) | yes |
| 150 | Measuring | Classify Points has one zone for "on", and a point where the face has no normal is still answered. | C | 105, 107 | `61fea3365ac`, `15d1abb15d0`, `f9a6a2273af` | related: #32815 | no |
| 151 | Measuring | A body's size is its exact span, not a box grown by its accuracy. | B | – | `50da763f70f`, `d79a5552649`, `0c3e7ebb1b0`, `7da6b19f10f` | not started | no |
| 152 | Measuring | Thickness analysis samples inside flat faces, so a thin rim is seen. | B | – | `6398cb32852`, `2efe1597bfa` | not started | no |
| 153 | Sketches | A pick of a profile by its number, saved up to 0.63.0, keeps its lobe where several have one area; the order itself, by which an Extrude's bodies are named too, is main's. | A | 258 | `ffb3bdd277c` | not started | yes |
| 154 | Sketches | A linked circle or ellipse resized upstream counts as a sketch edit. | A | – | `1cb8a5365fd` | not started | no |
| 155 | Sketches | Sketch Intersect cuts each face exactly; only a face the kernel refuses comes from the display mesh. | C | 117 | `0f55b71082d`, `06d0529a68e` | not started | no |
| 156 | Sketches | Curves and splines in sketches are read and compared exactly, whatever form the kernel gives them. | B | – | `134d6112f40`, `70b5510b22b` | not started | no |
| 157 | Feature crates | Forms are fitted, thickened and checked on scx. | B | – | `0f975ce23f0`, `7060b5d246c`, `027fcd625a9`, `262a644879a` | not started | yes |
| 158 | Feature crates | Convert Mesh and mesh fitting run on scx, and facets that do not meet are shown where they are. | B | – | `6195ce769ee`, `9655d02b81f` | not started | yes |
| 159 | Feature crates | Weld beads, their sizes and their advice are worked out on scx. | B | – | `1e5f5e9fee9`, `deee00d9304`, `211f0180e02`, `e08fc0ed81c` | not started | yes |
| 160 | Feature crates | Sheet metal bends, cuts and flat patterns run on scx. | B | – | `e724cac7676`, `6822cbbf2e5`, `cfbf283dae9`, `14b96843e7b` | not started | yes |
| 161 | Feature crates | Emboss and the other plastic part features run on scx. | B | – | `de4c73e5cc4`, `60ef8efa1f0`, `fe88d459f42`, `d3266c46c0c` | not started | yes |
| 162 | Frames | Rotate Member starts from the side facing the profile's own x, and End Plate lights the end that was picked. | A | 59 | `714a27729a5`, `fd0f4f5fd24`, `2d29d9d10c2`, `e2a1e0bee37` | not started | no |
| 163 | Patterns | Patterns, moved copies and mirrored gears keep their own body, box and motion. | B | – | `418f34ec74f` | not started | no |
| 164 | Move/Copy | A turn about more than one axis is saved at full precision. | A | – | `6c4f97305fe` | issue #35635, PR #35643 | no |
| 165 | Booleans | Booleans and body splits run on scx: sheets keep their faces, curved tools are extended, and a refusal at a pole or a thin touch is said plainly. | B | – | `c3f18fb51d8`, `706724da497`, `d2eda920fd4`, `ffddb020fcb` | not started | no |
| 166 | Kernel layer | The feature crates and the app were moved to scx's bodies crate by crate. | B | – | `93eea28b44e`, `e5d36f9bde1`, `6d03f8b2dc9`, `b7ae80e0f62` | not started | yes |
| 167 | File format | `blend-ends`: a Fillet and a Chamfer save how they end. | D | 206 | `86b91badd07` | not started | no |
| 168 | File format | `chamfer-one-plane`: a Chamfer saves whether a flat between two wide chamfers becomes one plane. | D | 168 | `16586619769` | not started | no |
| 169 | File format | `edit-and-rebuild-loft-net`: an older net edit on a sheet loft saves which net it was made on. | D | 210 | `53239790100` | not started | no |
| 170 | File format | `edit-face-parameter-box`: an Edit Face saves its surface's parameter box. | D | 205 | `3411fce5ebf` | not started | no |
| 171 | File format | `exact-piece-numbers`: older numbers of pieces and edges are rewritten as a design opens. | D | 27, 28, 156 | `f57c07ae87b` | not started | yes |
| 172 | File format | `fillet-corner-styles`: a Fillet saves its corner style and the style of single corners. | D | 93 | `5667e4006ae` | not started | yes |
| 173 | File format | `fillet-curved-end`: a Fillet saves how it ends on a curved face. | D | 182 | `83da8278e20` | not started | yes |
| 174 | File format | `fillet-keeps-alone`: a Fillet from before keeps the older rule for far edges. | D | 214 | `d3f348cae5a` | not started | no |
| 175 | File format | `frozen-record-writer`: a body kept by Remove History says which scx wrote it and what it measured. | D | – | `20351ee4cd4` | not started | yes |
| 176 | File format | `import-construction-left-out`: a new import is marked as leaving construction geometry out. | D | 186 | `ad80e18aa77` | not started | yes |
| 177 | File format | `import-main-shapes-only`: a new import is marked as leaving plies and alternative shapes out. | D | 177 | `b168981569d` | not started | yes |
| 178 | File format | `loft-angle-along-end`: a loft saves that it holds its end angle along the whole end. | D | 159 | `236a4da4eab` | not started | yes |
| 179 | File format | `midsurface-saved-pair-order`: a Midsurface's saved pair says which way its sheet faces. | D | 121 | `858104729fd` | not started | no |
| 180 | File format | `pole-edge-numbers`: names saved while poles were edges are rewritten, and a joint origin saves which face gives its height. | D | 57 | `284c919cac8`, `8e41ae7e673`, `9cb3bd092ac` | not started | yes |
| 181 | File format | `ruled-surface-side`: a Ruled Surface saves the side it faces. | D | 231 | `a18e04a02e2` | not started | no |
| 182 | File format | `split-face-attachment`: a feature saves which targets and faces stand for a whole that a cut may split. | D | 94 | `a4a78772fa7` | not started | no |
| 183 | File format | `tied-profile-order`: picks of profiles with equal areas saved up to 0.61.0 are rewritten to main's order. `tied-profiles-largest-first`: the same for picks saved by 0.62.0 and 0.63.0 and by the port's own test builds, whose bodies of one size also keep their names. | D | 258 | `ffb3bdd277c`, `4b4b66b186e` | not started | no |
| 184 | File format | `torus-side-face-name`: a torus's face saves its role as its name. | D | 104 | `b3c7d9fee89` | not started | no |
| 196 | File format | `draft-from-pull`: a Draft saved by the port's earlier builds keeps measuring its angle from the pull direction. | D | 262 | round 55 | not started | no |
| 185 | Checks in `cargo xtask` | New checks: kernel thread stacks, failure locations, decisions taken from meshes, copies of maths functions, hand-made samplers. | A | – | `4914ad58031`, `14fcdbbd98f`, `02bce9c6f53`, `82c84a4fbf3` | not started | yes |
| 186 | Robustness | Threads that run the kernel get its larger stack. | A | – | `33af9fb4979`, `5661fbff42e`, `ca33d28f19c` | not started | yes |
| 187 | Tests | The unit-entry recipes work their rule out live and hold no recorded readings. | A | – | `57c6be022ca` | not started | no |
| 188 | Tests | UI tests clear the font changes a frame leaves, and no longer depend on timing. | A | – | `9c6e5d76ee9`, `5ed10e5540d`, `fc8ef1d3a64`, `a68e747702f` | main did part itself | no |
| 189 | Toolchain | Rust 1.100, and the code fixes for its checks. | A | – | `b2a12e11e6f`, `1dc22e9f7e5`, `54b5448dca2` | on main: #42572, #42626 | yes |
| 190 | Tests | Tests derive the right shape from their input, and tests whose recorded answer differs on scx are changed with a reason; a test over 300 s fails. | C | 14, 15 | `511ab097924`, `c061ef4da06`, `0ac0219e1df`, `d98f84a726f` | not started | yes |
| 191 | Docs | The guides say what is not there on scx yet: ribs along a picked direction need a depth, and PMI is not read from STEP. | C | – | `a9bcd42b371` | not started | no |
| 192 | Prototype only | The prototype is versioned `-scx`, runs beside a normal SolidCraft and doesn't update itself. | N | 55 | `5ddb4c3c356`, `5c94302ef43` | not for main | yes |
| 193 | Prototype only | The prototype has its own baselines for the geometry check in the app crates. | N | 61 | `320a80b1eaa`, `404ea794c30`, `49619453b64`, `68268c6ecbd` | not for main | yes |
| 194 | Prototype only | Working notes: the behaviour decisions, the gaps in scx, the bugs found while porting and the landing plan. | N | – | `93157efbf34`, `1ab177c9dfd`, `8447513bd3b`, `aa4cda81530` | not for main | yes |
| 195 | Prototype only | Measuring tools: display times in the command line's bench command and probes in the kernel test program. | N | – | `20d9e7d9462`, `e4cceef502c`, `c67911d53c3` | not for main | no |

## 2. Missing from the plan

133 of the 195 topics have no line in the plan: 15 in group A, 29 in group B, 78 in group C, 10 in group D, 1 in group N.

Two lines in the plan also need correcting:
- **"A piece named after its body follows a rename"** (group A) was taken back on 2026-12-29 (decision 34, topic 102). Main now keeps each piece's own name, and the fork does the same.
- **"13 format changes"** (group D and the list of open work): the branch has 18.

### Most important

| Topic | Group | Proposed line | Why it matters |
|---|---|---|---|
| 11 | C | **Missing in scx:** What scx can't do yet is refused by name: T-spline sheets, a 3D Blend Curve above Tangent, an Edit Face move that follows an expression, a surface loft between closed sections in one plane, and the adapter's own list of gaps. | People lose something they have on main today. |
| 107 | C | **Saved designs:** Picks saved on solidcore, on a piece of an edge cut at a seam or on a face named by its place alone, are found on scx. | Without it, old designs ask for their faces and edges again. |
| 46 | B | **Rounds:** "Ends": a fillet or chamfer stops at the picked edge's end or runs on, for all ends or for single ones. | A new choice in two windows, with its own format change. The plan names three new choices, not this one. |
| 101 | A | **Picks:** A feature attached to a face that a later cut splits covers every piece; one that needs one face takes the largest. | A change to how features hold on to faces, with its own format change; useful on solidcore too. |
| 40 | C | **Rounds:** A round wider than the face beside it keeps that face's far edge, for every edge of a fillet, or rolls past it when asked. | It decides the shape of many everyday rounds, with a format change that protects saved ones. |
| 8 | B | **Kernel layer:** The kernel stamp and the model cache go by one digest of scx's results; the result number per operation is gone. A design without a stamp counts as built on solidcore. | With both kernels in one app, the stamp and the cache must tell them apart. |
| 16 | C | **Checks:** The check after each feature looks only at what the feature changed; the full check runs at save and export, and warns but never blocks the file. | It decides when a fault is found: after the feature, or only at save and export. |
| 29 | C | **Chamfers:** A chamfer's setback on a curved face is measured along the face. | The size of a chamfer on a curved face changes, so saved designs change. |
| 24 | C | **Tolerances:** Anything thinner than the design's resolution is absent from the result, and the feature says so. | Something very thin disappears from the result by rule. |
| 169 | D | **File format:** `edit-and-rebuild-loft-net`: an older net edit on a sheet loft saves which net it was made on. | Together with topics 167, 168, 170, 174, 179, 181, 182, 183, 184: ten of the 18 format changes are not described in group D. |

### Changes people will notice

| Topic | Group | Proposed line |
|---|---|---|
| 167 | D | **File format:** `blend-ends`: a Fillet and a Chamfer save how they end. |
| 168 | D | **File format:** `chamfer-one-plane`: a Chamfer saves whether a flat between two wide chamfers becomes one plane. |
| 170 | D | **File format:** `edit-face-parameter-box`: an Edit Face saves its surface's parameter box. |
| 174 | D | **File format:** `fillet-keeps-alone`: a Fillet from before keeps the older rule for far edges. |
| 179 | D | **File format:** `midsurface-saved-pair-order`: a Midsurface's saved pair says which way its sheet faces. |
| 181 | D | **File format:** `ruled-surface-side`: a Ruled Surface saves the side it faces. |
| 182 | D | **File format:** `split-face-attachment`: a feature saves which targets and faces stand for a whole that a cut may split. |
| 183 | D | **File format:** `tied-profile-order`, `tied-profiles-largest-first`: picks of profiles with equal areas saved up to 0.63.0, or by the port's test builds, are rewritten to main's order. |
| 184 | D | **File format:** `torus-side-face-name`: a torus's face saves its role as its name. |
| 196 | D | **File format:** `draft-from-pull`: a Draft saved by the port's earlier builds keeps measuring its angle from the pull direction. |
| 106 | C | **Picks:** A pick on one piece of a parted edge, at a loft's corner, on a stacked copy or on a round of one face goes by its saved point. |
| 114 | C | **Sketches:** A saved projection or body section keeps its curves and its regions when the kernel reads them as other curves. |
| 115 | C | **Saved designs:** Surfaces, lofts and revolves of older designs keep the side and the closing they were saved with. |
| 103 | C | **Picks:** A saved blend pick whose name is gone is found by its saved point among that feature's faces or between the other picks. |
| 41 | C | **Rounds:** Rounds of one fillet that cross are made one after the other, larger first; a pick on an edge that a larger round removes is still rounded. |
| 42 | C | **Rounds:** A round or chamfer wider than its step ends at the foot of the step, and says when it no longer reaches the top. |
| 31 | C | **Chamfers:** A chamfer runs on past a narrower corner chamfer, down past the end of its edge, and is one face across a seam. |
| 32 | C | **Chamfers:** Chamfers that meet are built with their overlap taken once, and equal chamfers past corner rounds build. |
| 34 | C | **Chamfers:** There is one rule for chamfers at a knife edge, with no "as before" form for older designs. |
| 33 | B | **Chamfers:** Two chamfers wider than the flat between them meet in a ridge; "One Plane" in the window asks for one plane. |
| 35 | C | **Chamfers:** On an upright edge the first distance goes by the shape, not by how the edge was made, and Flip swaps it there too. |
| 53 | C | **Rounds:** A pick that can't be honoured gives a valid body and a visible note naming the pick. |
| 54 | C | **Rounds:** A feature that loses all it stands on to a round is carried on to the new surface; a thread or shaft spline that would leave a round behind is refused. |
| 55 | C | **Messages:** "Too large" names a size that builds, not "the largest that fits", and the search stops when size isn't the cause. |
| 62 | C | **Lofts:** How a loft spaces its sections and where circles start follows scx: shared parameters, distances between control points, one angle for circles. |
| 63 | C | **Lofts:** Lofts and sweeps are held to their rails within 1/10,000 of their size, follow one rail by bending, and may have rails when they end in a point. |
| 65 | C | **Lofts:** A loft or blend that leaves a round edge smoothly stays on one side of it all the way round. |
| 69 | C | **Extrude:** An outline that crosses itself is refused; solidcore built its signed area. |
| 70 | C | **Extrude:** Walls that lean together and meet before the end asked for are said on the feature, Through All included. |
| 71 | C | **Extrude:** Walls are as drawn: a circle's wall is one face, a spline's spans one wall, arcs of one circle one wall; an extrusion without caps is one sheet. |
| 67 | C | **Sweeps:** A sweep trims its legs in a mitre at a sharp corner, and a whole turn is swept in halves and joined. |
| 25 | C | **Tolerances:** Two bodies whose gap is within a fixed small bound count as touching, and a cylinder that touches a slab along a line joins as a second body. |
| 75 | C | **Offset, draft:** Offset Face on a pocket's floor cuts a spanning step and leaves ribs and pins, a round tip follows its side, and sheets offset apart stay joined only along edges they shared. |
| 76 | C | **Shell:** Shell says why it fails or what stays closed: walls that meet, insets that part, an opening that stays shut; a barrel past its axis and an opened round end build. |
| 79 | C | **Draft:** A draft of 0° saved by the port's earlier builds stands a face upright and says so when it was tilted; a new one is refused, as on main. |
| 80 | C | **Draft:** Parting Draft names overhangs and undecided faces, and a face kept undrafted must meet its neighbours at an angle. |
| 84 | C | **Delete Face:** Delete Face takes a later round off and puts it back, and names or takes what hangs over the edge. |
| 86 | C | **Surfaces:** Mutual Trim cuts only where a surface really crosses the other: a line of contact is no cut. |
| 87 | C | **Surfaces:** Surface Fillet and Chamfer extend every side that reaches the other surface, and bevel both legs of a V. |
| 88 | C | **Surfaces:** Surface Extend moves each edge by exactly the distance typed, runs Tangent off flat, and refuses an extension back through its own face. |
| 89 | C | **Surfaces:** Blend Surface turns a chain's corners in a face for each side, and is sewn within its own gap or refused. |
| 91 | C | **Surfaces:** Edit Face, Rebuild Surface, Fair and Surface Match run on scx's control nets; older net edits are read by the steps before them, and a face turned over since is refused. |
| 90 | C | **Surfaces:** A Ruled Surface takes the sharp edge at a closed rim, and keeps its side when its edges are edited. |
| 92 | C | **Surfaces:** Three or more sheets may share one edge: which way they face, what a saved pick finds and what is refused there. |
| 93 | C | **Surfaces:** Midsurface joins walls at a slight kink, and a sheet faces the way its saved pair says. |
| 118 | C | **STEP import:** Each STEP file is read to its own stated accuracy, and larger gaps are taken in with a note, not marked for repair. |
| 119 | C | **STEP import:** Repair Part is offered for parts that came in open or with faces left out, and mends curve cusps without raising a tolerance. |
| 128 | B | **STEP export:** Dimensions and tolerances go into STEP as AP242 data; an export that would lose part of them is refused. Reading them back is not there yet. |
| 127 | B | **STEP import and export:** The physical materials in a STEP file are read and written. |
| 132 | C | **Mesh export:** An exported mesh shapes flat and curved faces alike or not at all, and is never written with a hole. |
| 124 | C | **STEP import:** A flat that contradicts its own loop follows the loops, and a shell that points into the material is turned. |
| 121 | C | **STEP import:** A 3D scan or point cloud in a STEP file is left out and said. |
| 19 | B | **Checks:** What was sampled and not proved is told in plain words, in the body's details or as a warning. |
| 20 | B | **Export:** An export names the faces it wrote unproved and says when the file is marked not certified. |
| 22 | B | **Messages:** Every warning the kernel gives of a result is said on the feature, once. |
| 139 | C | **Display:** A face the display leaves out is named on the body's row, and is never exported or measured as a hole. |
| 148 | C | **Measuring:** Clearance and Interference follow the design's "Certify geometry": sampled when off, proved when on. |
| 5 | C | **Shared maths:** Sines, roots and other such functions are scx's correctly rounded ones, so a result can differ from main in the last bit. |
| 10 | B | **Messages:** What scx refuses is told in the app's own words: the kind of fault, the place, no internal codes. |

### Useful on either kernel

Candidates for ordinary pull requests now. Check first that main still has the fault and that nobody else is fixing it: the table names other people's pull requests for topics 104, 144 and 164.

| Topic | Group | Proposed line |
|---|---|---|
| 38 | A | **Rounds:** A variable fillet's radius law runs once along all picked edges, a closed loop included. |
| 83 | A | **Holes:** A hole starts on the exactly nearest face, and a hole callout reads four sides round the rim. |
| 104 | A | **Messages:** Messages number a body's faces, edges and vertices from 1. |
| 105 | A | **Names:** A torus's curved face is named by its role, and old numbered picks still find it. |
| 131 | A | **STEP import:** A large STEP file is read on all cores with honest progress and a stop, and a file that may need too much memory is warned about. |
| 135 | A | **KiCad:** A KiCad outline that touches itself is cut into loops. |
| 144 | A | **Display:** Previews are drawn from sampled meshes and follow while a coil's or a primitive's size is dragged. |
| 145 | A | **Display:** A body with no mesh no longer has every body's box worked out at every call, and the scene key is taken before the scene is built. |
| 146 | A | **Windows:** A refusal scrolls into view, and messages beside a tool window ask for the height they need. |
| 154 | A | **Sketches:** A linked circle or ellipse resized upstream counts as a sketch edit. |
| 162 | A | **Frames:** Rotate Member starts from the side facing the profile's own x, and End Plate lights the end that was picked. |
| 164 | A | **Move/Copy:** A turn about more than one axis is saved at full precision. |
| 187 | A | **Tests:** The unit-entry recipes work their rule out live and hold no recorded readings. |
| 188 | A | **Tests:** UI tests clear the font changes a frame leaves, and no longer depend on timing. |

### Main has the same, wholly or in part

These need no new decision, but the connecting code has to keep them.

| Topic | Group | Proposed line |
|---|---|---|
| 26 | C | **Tolerances:** Model limits: a move past the largest coordinate is refused, and a box side of exactly 0.00001 mm is a box. |
| 36 | C | **Chamfers:** A Vertex Chamfer as long as its edge cuts to the far vertex. |
| 44 | C | **Rounds:** A round or chamfer that reaches a closed cavity opens into it. |
| 73 | C | **Threads:** Threads, coils and helical holes are scx's screw surfaces; a thread saved before cone tips keeps the end it had. |
| 94 | B | **Surfaces:** Boundary Surface and Patch run on scx's fill, with a whole rim taken where a seam cuts it. |
| 111 | C | **Saved designs:** A body kept as saved is there once when its feature builds again. |
| 112 | C | **Saved designs:** A body the saved design lacks is left out on opening, and a linked assembly opens without records that can't be read. |
| 117 | C | **Patterns:** Copies of a body carry its rounds and are blended again with a later round; what is still refused is said. |
| 123 | C | **STEP import:** A part given in several shapes comes in as the best one that can be read. |
| 126 | B | **STEP import and export:** Part numbers, revisions, product names, units and layers are read and written as main does. |
| 129 | C | **Export:** A closed surface is exported to STEP and IGES as a surface, and Remove History keeps it one. |

### The rest

| Topic | Group | Proposed line |
|---|---|---|
| 7 | B | **Kernel layer:** Every kernel call has a work limit and stops when the user cancels; a search that ran out says so. |
| 9 | B | **Kernel layer:** Faces and edges are named from the history scx reports of each operation. |
| 14 | B | **Display:** The GPU renderer takes scx's surfaces of revolution, and faces that reach a pole. |
| 15 | B | **Web app:** The browser build has its own path for sampled displays. |
| 23 | B | **Checks:** What counts as sound follows main's rules on scx's check: closed sheets, touching corners, faces that fold. |
| 39 | C | **Rounds:** A variable round may have radius 0 at both ends of its edge. |
| 48 | C | **Rounds:** Corners where rounds of different sizes meet are the exact surfaces, or are refused. |
| 49 | C | **Rounds:** A round is one face where only a seam crosses its neighbour. |
| 50 | C | **Rounds:** An edge that a slot parts gets one round or chamfer that runs through behind the slot. |
| 51 | C | **Rounds:** A round or chamfer that runs into a cylinder wall tangent to its end plane ends square there, with a cap. |
| 52 | C | **Rounds:** A round or chamfer that cuts through an edge nobody picked says where. |
| 56 | C | **Rounds:** Where a loose edge of an imported part stops a round, the message names that edge. |
| 57 | C | **Rounds:** A blend carried on over an opening or a wall is refused, not closed over. |
| 58 | B | **Rounds:** G2 corners and patches are held to the allowed curvature, also where scx matched the patch. |
| 59 | B | **Rounds:** The tangent chain passes on a stopped test, notes when it was decided on a sample, and ends at a setback patch. |
| 66 | B | **Lofts:** A loft or a Boolean says where its one solid touches itself at a point. |
| 68 | C | **Sweeps:** A sweep round a bend tighter than its profile cuts round it, or is refused naming the fold. |
| 72 | B | **Extrude:** To Next, To Object and turned revolves end on the nearest exact face. |
| 77 | C | **Offset, draft:** A wall fitted less closely than usual says how accurate it is. |
| 78 | C | **Thicken:** Thicken fills the corner between two sheets that don't quite touch, or says where it stays open. |
| 82 | C | **Holes:** A hole clears all start-face material inside its footprint, even past a slot. |
| 85 | C | **Offset, draft:** The wall under a dome cut off flat runs on to the outside of the body. |
| 108 | C | **Scripts:** A pasted or scripted step keeps its names as recorded, and pasting takes a body only whole. |
| 113 | C | **Saved designs:** A part an older version showed at the wrong size opens at its right size and says so. |
| 116 | B | **Saved designs:** Bringing an older design up to date builds each feature once. |
| 125 | C | **STEP import:** Every body of a STEP surface model comes in, with the model's layer. |
| 133 | C | **DXF:** 3D DXF import reads arcs through scx, and an arc from an angle to itself is left out by name. |
| 136 | B | **Other formats:** Exact bodies go to and from Rhino, USD, Creo and CADIR through scx's neutral model. |
| 137 | B | **Other formats:** The exchange snapshot's record is the body as scx's neutral model. |
| 142 | C | **Drawings:** A hatch dot finer than the model's resolution is still drawn. |
| 143 | B | **Drawings:** Exact drawing views, their boundaries and overhangs come from scx's hidden-line data. |
| 150 | C | **Measuring:** Classify Points has one zone for "on", and a point where the face has no normal is still answered. |
| 151 | B | **Measuring:** A body's size is its exact span, not a box grown by its accuracy. |
| 152 | B | **Measuring:** Thickness analysis samples inside flat faces, so a thin rim is seen. |
| 155 | C | **Sketches:** Sketch Intersect cuts each face exactly; only a face the kernel refuses comes from the display mesh. |
| 156 | B | **Sketches:** Curves and splines in sketches are read and compared exactly, whatever form the kernel gives them. |
| 163 | B | **Patterns:** Patterns, moved copies and mirrored gears keep their own body, box and motion. |
| 165 | B | **Booleans:** Booleans and body splits run on scx: sheets keep their faces, curved tools are extended, and a refusal at a pole or a thin touch is said plainly. |
| 191 | C | **Docs:** The guides say what is not there on scx yet: ribs along a picked direction need a depth, and PMI is not read from STEP. |
| 195 | N | **Prototype only:** Measuring tools: display times in the command line's bench command and probes in the kernel test program. |

## 3. Figures

**Topics:** 196: 31 in group A, 47 in group B, 95 in group C, 19 in group D, 4 in group N.

**Commits:** 1,246, of which 86 are housekeeping, 52 only move the prototype's own geometry baseline (topic 193) and 200 only change tests (topic 190).

**Behaviour decisions:** 208, numbered 1 to 233 with gaps. The titles of four say they were withdrawn or are gone: 34, 194, 197 and 229. The last rule of 233 is withdrawn for now.

**Format changes against main:** 19, all in `crates/doc/src/format/pending/`. No step of these names is on main at `91e42b42b24`.

- `blend-ends` (topic 167)
- `chamfer-one-plane` (topic 168)
- `draft-from-pull` (topic 196)
- `edit-and-rebuild-loft-net` (topic 169)
- `edit-face-parameter-box` (topic 170)
- `exact-piece-numbers` (topic 171)
- `fillet-corner-styles` (topic 172)
- `fillet-curved-end` (topic 173)
- `fillet-keeps-alone` (topic 174)
- `frozen-record-writer` (topic 175)
- `import-construction-left-out` (topic 176)
- `import-main-shapes-only` (topic 177)
- `loft-angle-along-end` (topic 178)
- `midsurface-saved-pair-order` (topic 179)
- `pole-edge-numbers` (topic 180)
- `ruled-surface-side` (topic 181)
- `split-face-attachment` (topic 182)
- `tied-profile-order` (topic 183)
- `tied-profiles-largest-first` (topic 183)
- `torus-side-face-name` (topic 184)

One existing step was changed as well: `v99/patch-3d-loop-arc-names.rs`. Eleven other old steps differ by a line or two.

**Changed tests:** 661 lines in `xtask/port-test-changes.txt`, by the reason they give:

| Reason | Tests |
|---|---|
| a behaviour decision | 275 |
| a behaviour decision and a change in scx | 79 |
| a change in scx | 85 |
| none named ("unknown") | 222 |

The decisions named most: 99 (51), 39 (34), 97 (25), 11 (24), 98 (18), 10 (16), 42 (14), 180 (11). A line can name several.
43 more changed tests are main's own, listed in `xtask/main-test-changes.txt`.
The branch has 336 `#[ignore]` marks on tests, main has 292.

## 4. Since `f5733d3d3f2`

The groups are those of section 1. The figures above don't count these rows.

| Area | What changed | Group | Decisions |
|---|---|---|---|
| Surfaces | A ruled strip that would run into itself is refused with the reason, where main builds it with a note (#41196). | C | 228 |
| Components | Two solids that measure the same but could not be compared exactly are not taken as the same, and it is said: Find Identical Copies, Extract to File, Replace with Link, Break Link. | C | 246 |
| Faces | A tilted face that goes below the plate its block stands on cuts in or stops there, as the step says; a saved step without the choice is built as before. | C | 248 |
| Surfaces | A closed surface taken from a solid thickens to its outside, whichever way its faces look; a saved Thicken keeps its side. | C | 249 |
| Surfaces | A Match saved before 0.77.0 on a target turned over by Reverse Normal is rebuilt on the turned side; the opened design says so and keeps the saved body. | C | 253 |
| Messages | A body printed for debugging shows its name, counts and measured volume, not its geometry. | A | – |
| Files | The bodies an older version saved in a design are read once while it opens, not twice. | A | – |
| Bodies | A piece that only the rebuild has is shown and named beside a body kept as saved. | C | 247 |
| Names | A number inside a face's name gives way to the saved point, as an edge's own number does. | C | 254 |
| Faces | A spline wall goes on past its end by its own curve when it is moved, not straight, and an end moved in cuts off a crest of the wall beside it. | C | 255 |
| Drawings | The hole callout's look at four sides round the rim (topic 83) goes in favour of main's at the next merge, once #44454 is in main. | A | – |
| Fillet, Chamfer | `off_the_ends`, a pick at the end of its edge, goes in favour of main's (from the exact edge) at the next merge, once #44456 is in main. | A | – |
| Faces | Delete Face never takes a chamfer, round or wall along that keeps a closed rim; the refusal names the face. | C | 245 |
| Saved designs | A saved step's number is scx's results epoch plus the digest of our own modelling sources. Open for main, whose numbers per kind of step are raised by hand: with the digest every saved step is rebuilt after each release that touches a modelling crate. Not part of any pull request until bherbruck has decided. | C | 245 |
| Opening a design | A saved body and its rebuild are the same also where a rim ends up to twice the reach (2e-5 mm) away, for no longer than one reach. | C | 234 |
| Names | Pieces of one step with the same first face name are named by all their faces, and the design keeps that order. | C, D | 236 |
| Surfaces | An older revolved sheet turned a whole turn, and an older loft between closed outlines, face the way solidcore faced them. | C | 237 |
| Chamfer | A chamfer keeps its distance round a leaning rounded corner; solidcore's doesn't. No change in the code. | C | 239 |
| Names | A sketch on a face told by a count stays in the plane it was saved in, where exactly one face fits. | C | 240 |
| Names | A closed edge is found where the seams of the faces beside it end. | C | 241 |
| Names | Three more kinds of saved picks are found where exactly one thing fits. | C | 242 |
| Opening a design | The message that a body came out differently gives the volumes only where they are quickly had; else it says that they weren't compared. | C | 251 |
| Fillet | An inside round longer than both legs of its corner is refused, with the radius that fits. | C | 256 |
| Edit Face | An edit saved on solidcore raises the corner it was made at, told by its place. | C | 260 |
| Names | A side merged from several sketch lines is looked for under the name it was saved with. | C | 261 |
| Fillet, Chamfer | A saved Run On end that the blend can't follow stops there, and says so; the setting stays saved. | C | 263 |
| Messages | A refusal that names a piece of a path, or a strip too narrow to build, says which one, where, and what to do. | C | 264 |
| Exchange snapshot | An edge where more than two faces meet names all of them, in a new field `also`. | C | 265 |
| Fillet | A round at a wall's foot that a hole in the wall's top round reaches is built, with the hole open (scx 0.5.0). | C | 266 |
| Fillet | Both edges of a low step in one fillet: the foot's round keeps its place on a floor narrower than the round, and it is said (scx 0.5.0). | C | 267 |
| Design files | Shapes a newer version saved in a form this one can't read are said once and stay in the file until the design's steps are changed. | C | 268 |
| Forms | A Form Surface says how near its rim it is known to be, and is refused where that is really looser than the tolerance asked. | C | 269 |
| Forms | Pull moves Form points onto a body on scx: where they land, the proof that the Form keeps its offset and the raises are scx's (`scx-forms`, `scx-forms-clearance`). Main's command and its answers are unchanged. By bherbruck. | B | – |
