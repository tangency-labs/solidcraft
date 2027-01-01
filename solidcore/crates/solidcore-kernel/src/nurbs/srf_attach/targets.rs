//! The cross-derivative targets `T_0..T_k` of one attached side: one strip piece per curve of
//! the chain, with one value at every vertex where two pieces meet and at the side's ends.
//!
//! Not upstream.
//!
//! **G1 and G2 across a curve.** A strip `S(u, t)` with `S(u, 0) = E(u)` meets the neighbour
//! field `N(s, u)` of [`super::field`] G1 along `E` exactly when its cross derivative lies in the
//! neighbour's tangent plane and leaves it, and G2 when moreover some reparametrisation of the
//! neighbour agrees with it to second order (`DeRose` 1990; Peters, "Geometric continuity",
//! *Handbook of CAGD*, 2002, §3; Hermann, Lukács and Wolter, "Geometric continuity of rational
//! surfaces", 1999, for the homogeneous form). Writing that reparametrisation `σ(u, t)`,
//! `μ(u, t)` with `σ(u, 0) = u`, `μ(u, 0) = 0`, `σ_t = β`, `μ_t = -α`, and a homogeneous
//! factor `λ(u, t)` with `λ(u, 0) = 1`, `λ_t = ρ`, the chain rule gives
//!
//! ```text
//! T^h_1 = -α N^h_u + β E^h' + ρ E^h
//! T^h_2 = α^2 N^h_uu - 2 α β N^h_us + β^2 E^h'' + γ E^h' + δ N^h_u + κ E^h
//! ```
//!
//! with `α > 0` (the strip leaves the neighbour) and `γ`,
//! `δ`, `κ` free (`σ_tt`, `μ_tt` and the `λ` terms: they change only the parametrisation, so any
//! choice keeps G2). In Euclidean terms `T_1 = -α N_u + β E'`: `ρ` sets only
//! the weight's derivative across.
//!
//! **Per piece.** Each piece's field is moved onto the side's parameter by an affine change of
//! parameter (a knot remap: the curve does not change; reversed first when the piece runs
//! against the side), and `N^h_us` is multiplied by the map's slope. Each piece's rows are then
//! scaled by one constant so the weights agree where pieces meet (homogeneous scaling changes
//! no point). `α, β, ρ` and `γ, δ, κ` are planned as cubic Hermite functions of `u` on
//! the piece with zero end slopes, except where the pull keeps its length (The length between the lines,
//! below) and at a corner of two attached sides, where `β` and `ρ`
//! take the corner's slopes and `γ, δ, κ` are quintic with its slopes and second derivatives
//! ([`super::corner`]). `α` as such a function has zero slopes (at a corner too), so it is monotone between its end
//! values and `α > 0` holds exactly when its four Bernstein coefficients `(α_0, α_0, α_1, α_1)` are positive, which is checked. Where the
//! rows would change their slope at a joint of the edge, [`super::slopes`] then adds to the functions.
//!
//! **One cross vector per vertex**. At every vertex `v` (the side's ends included)
//! the free row's vector `D_free` is projected onto each adjacent piece's tangent plane and
//! reflected across the curve there if it points into the neighbour. If nothing of it leaves
//! across the curve, the leave direction `E' × n` is taken (as Patch does). Where two pieces
//! meet, the vector must leave across both curves: if it does not, the bisector of the leaving
//! cone (the sum of the two unit leave directions, in the piece's plane) is taken. At a kink of a
//! filled sheet's loop ([`Vertex::bisect`]: a split point or a passed reflex vertex) the loop's G0
//! bisector `b` is projected instead of the free row, whatever the free row's
//! direction: where the two pieces share one tangent plane `T_P` holding both tangents, `b` lies
//! in it, so both pieces take `b` itself and the region corners there are half the angle; at a
//! smooth split point the projection is the leave direction in `T_P`; where the planes differ (a
//! crease) the two projections differ, their mean has the component
//! `(|P_l b| + |P_r b|) |D| / 2 > 0` along `b` (each projection rescaled to the free row's length
//! `|D|`, and neither reflected: `b` leaves both neighbours), so it never collapses, and the
//! residuals fade G1 (G2) to G0 at `v`. Its length is the free row's. That gives each piece its own `α(v) > 0` and its own
//! candidate `T^h_1(v) = (w D, 0)` (the weight's derivative across 0 at vertices).
//!
//! **One value at a vertex, with no tolerance branch.** The common value `C_j(v)` is the mean of
//! the two pieces' candidates at an inner vertex and the piece's own at a free end of the side.
//! A corner where the adjacent side is attached too is not a vertex here: [`side_plan`] leaves
//! it, and [`super::corner::corner_solve`] gives its values from both sides at once. Each
//! piece writes
//! `C_j(v)` against its own basis `{N^h_u, E^h', E^h}`: in Euclidean terms
//! `V = (C_xyz - C_w E) / w = a N_u + b E' + V_n` with `V_n` along the normal, so (solving in
//! the plane by cross products) `a = ((E' × V) · n) / |n|^2`, `b = ((V × N_u) · n) / |n|^2`, and
//! the weight coordinate gives the `E^h` coefficient `c = (C_w - a N_u,w - b E'_w) / w`. The
//! part in the span is taken up exactly by the Hermite end values; what is left, the residual
//! `r_j(v)`, is added faded: `ψ(u) r_j(v)`, `ψ` the quintic step from 1 at `v` to 0 one fade
//! length away, flat to second order at both ends (Bernstein coefficients `(1, 1, 1, 0, 0, 0)`,
//! so `T_j` stays C2: every fade is C2), and 0 beyond. Where the two
//! pieces agree (one face, one tangent plane) the residual is rounding and so is its fade;
//! across a crease, or at a corner the neighbours do not share, G1 (G2) holds exactly outside
//! the fade and only G0 at `v` itself, where no surface can hold more. Both
//! pieces' rows then carry the same value at `v`: each row's end control point is set to
//! `C_j(v)` (a clamped spline's end value), a change the size of rounding, so the strip faces
//! on both sides share their column bit for bit.
//!
//! `α` is not taken from `C_1(v)`: it keeps the piece's own `α(v) > 0`, and the difference
//! along `N^h_u` joins the faded residual. Taking it from `C_1(v)` would let a crease's mean, or
//! a corner jet that leaves the neighbour by zero (allowed: only a jet pointing into the
//! neighbour is refused, as a wrap), give `α ≤ 0` and fold the strip along the whole piece.
//!
//! **Breaks that are not vertices.** A sheet also breaks a side where its faces end for its own
//! reasons (a corner face's far end, a chart join), inside one curve of the chain. There two
//! stretches are one curve with one field cut in two ([`SidePlan::through`]: the same field,
//! contiguous in its parameter, one order, no joint of the field, no cut, no kink), and the cut
//! must change no target. The stretches stay as they are (every piece end where the side put it,
//! bit for bit: the strips, the corners, Fill and Replace read them); what changes is their
//! values there. A *run* is the stretches between two vertices joined only at such breaks
//! ([`runs`]). Over a run, `α, β, ρ, γ, δ, κ` are one cubic Hermite function each, from the
//! run's end values ([`run_values`]); each break takes their values and slopes (`α'` included)
//! and the common values `T_1`, `T_2` they give there, so a stretch inside the run has the run's
//! own functions (a cubic's Hermite on a sub-interval with its own values and slopes is that
//! cubic). The residuals of the run's end vertices are faded over their fade lengths through the
//! run ([`run_fades`]), each stretch taking its part, and each break pins both stretches to the
//! run's value plus the fades' value there, so they share their column. A corner keeps its
//! stretch, the corner face, as before: the run's end there takes the corner stretch's own values
//! as at a free end (before the corner is solved, so nothing flows back), and the corner
//! stretch's far end the run's value and slope, so it meets the run `C1`; the run's fades end at
//! the corner at the latest, flat to second order, so the corner's jets are unchanged. Cut at the
//! break as a vertex, every function went from its value at the vertex to its value at the break
//! with zero slopes inside the space between them: a difference `d` over a sliver `h` bends the
//! row by about `d / h²` (as where a corner face's far end lies a few thousandths of a span past a
//! chain vertex where the neighbour's curvature jumps, the G2 rows bent to a radius of
//! 0.003 mm). A side with no such break is worked as before, bit for bit.
//!
//! Not covered: two *vertices* a hair apart (two of the neighbour's own vertices 0.02 mm apart).
//! There the targets genuinely change between them, and the rows bend in the gap.
//!
//! **Whether a fade happened.** A residual is rounding exactly when its size is within the
//! rounding bound of its computation (Higham, *Accuracy and Stability of Numerical Algorithms*,
//! 2002, §3.1, as [`super::field`] bounds its coefficients): `γ_n` times the sizes of the terms
//! it is the difference of, the decomposition's coefficients taken at their conditioned size
//! `|E'| |V| |n| / |n|^2` (and `|V| |N_u| |n| / |n|^2`), so a curve nearly along the cross
//! direction widens the bound as it widens the rounding. [`side_targets`] reports whether a
//! residual above that bound was faded at a vertex inside the side ([`SideTargets::faded`]):
//! the order then holds only outside the fade. The side's ends are not counted: a free end has
//! no residual, and a corner reports what holds there itself ([`SideTargets::corners`]).
//!
//! ***Wraps.** At a corner, the adjacent side's edge pointing into the neighbour means the sheet
//! would wrap around a convex corner: [`super::corner::corner_solve`] refuses it with
//! [`WRAP_START`] or [`WRAP_END`] (the corner at the T side's start or end), which the caller
//! tells apart by equality and turns into a message naming the corner.
//!
//! **Plan, corners, rows.** [`side_plan`] works a side up to its vertex values; the corners of
//! two attached sides are then solved from both sides' plans; [`side_rows`] builds every row.
//! [`side_targets`] is plan and rows for a side with no corner.
//!
//! **No lean at a joint of the curve** (a stretch cut: where a piece's curve, or its field, is
//! only `C0` or `C1` in its own parameter inside the piece, a rational arc's join or a Bézier
//! chain's joint). There `β = γ = 0`, with zero slopes as every Hermite end: the free row's
//! component along the curve is dropped before solving, so `α` and `ρ` (`δ`, `κ`) carry the
//! vector. (A side that follows its free row carries a lean through instead: A corner's lean runs on
//! through the cuts, and A free end leans with the free row, below.) Then near the cut `T_1 = -α N^h_u + ρ E^h` and
//! `T_2 = α^2 N^h_uu + δ N^h_u + κ E^h` hold no derivative of the curve along it, and the strip's
//! `S_s = E' + t (-α' N_u - α N_us + ρ' E + ρ E') + ...` has, at the cut, `α' = ρ' = 0` and only
//! `E'` (along the curve, whose direction is continuous at a G1 joint) and `N_us`: the tangent
//! plane `span(S_s, S_t)` is continuous across the joint when `E^h`, `N^h_u` and `N^h_uu` are on
//! both sides one field `μ (Ẽ, Ñ_u, Ñ_uu)(σ(s))`, `C1` in a parameter `σ` that is continuous
//! with `σ' > 0`, times one continuous factor `μ > 0` (then `S_s = σ' S̃_σ`). This holds for a
//! polynomial `C1` joint of an iso line or a ruled field (`σ = s`, `μ = 1`), and for an iso line
//! of a face whose net has the same joint. With the lean kept, `β E^h'` and `β^2 E^h''` jump
//! with the curve's derivatives and the strip creases there, more the deeper into it. Where the
//! field itself jumps at a cut (`N_u`'s direction: the neighbour face creases across the curve
//! there), the two stretches' values differ, the residual is real and is faded as at a vertex,
//! and [`SideTargets::faded`] says so. Where only the factors differ (the analytic fields' `N_u`
//! scale with `w^2 σ'` or not at all, while `E^h` scales with `μ`), the plane is continuous at
//! the curve and its jump grows as `t^2` times the jump of the factors' derivatives. A plane's and a
//! sphere's `N_us` holds `E''` and jumps with the curve's curvature. [`super::slopes`] takes up both
//! jumps when the rows are built: it gives the functions the slopes at the joint, 0 as planned here,
//! that make the rows' slopes one. The strip's
//! rows `0..=k` carry `μ` (the curve's weight); the rows behind them carry it too, because
//! [`super::strip::exact_side`] multiplies the whole face by the curve's weight first (its
//! module notes), so a rational joint (`μ'` jumps) leaves no crease of its own.
//!
//! **No lean at a smooth vertex.** The same holds where two pieces of the chain meet with one
//! tangent direction (their curves' tangents within the kernel's angle floor, `ANG_TOL_RAD`, and
//! no kink's bisector given): a line running on into an arc, a curve cut in two. The curve is G1
//! there but its second derivative jumps (and the pieces' parameter speeds may, at a vertex that keeps
//! its place by arc length: [`super::chain`], Where the smooth vertices fall), so with the lean
//! kept `β E^h'` would make `T_1` change slope at the vertex by `β ΔE^h''`, and `β^2 E^h''` jump
//! `T_2`, which the strip's rows behind its own, a C2 cage, cannot follow. So such a vertex is
//! solved as a joint: `β = γ = 0` with zero slopes. Its value is still each piece's own, and a
//! residual between the two pieces' fields (two faces with different tangent planes) is faded as at
//! any vertex. The lean is a choice of parametrization (G1 holds either way); every side takes the
//! same rule, so a thin band changes no target. Beside a free end the rows lean, smooth vertex or not, and
//! `γ`, `δ` and `κ` take up what jumps ([`super::lean`]). What a field made from `E'` still jumps by there,
//! [`super::slopes`] takes up as at a joint.
//!
//! **The pull at a smooth vertex: a turn about the edge.** What the free row `D` keeps there is its
//! part square to the curve, turned about the curve's tangent into the neighbour's tangent plane.
//! A turn about `E'` changes neither the component along `E'` (then dropped, the lean) nor the
//! length of the part square to it, `|E' × D| / |E'|`. With the lean 0 the pull is `-α N_u`, whose
//! part square to the curve is `α |E' × N_u| / |E'| = α |n| / |E'|`, so
//!
//! ```text
//! α = |E' × D| / |n|,   n = E' × N_u.
//! ```
//!
//! No constant and no branch: `α` is continuous in `D`, the same for both pieces of one tangent
//! line up to their own `N_u`, and for a free row already in the plane it is `D`'s own `N_u`
//! coefficient. It must not be the coefficient of `D`'s *projection* on the plane: that also loses
//! the part along the normal, so a sheet standing at an angle `φ` to the neighbour kept only `cos φ`
//! of its pull there and all of it at every other vertex. A filled stadium window in a cylinder,
//! whose start crosses the opening nearly square to the wall, had a pull of 0.35 there against 8.9
//! at its split points, and the sheet doubled back on itself 0.04 mm from the rim; a sheet standing
//! square to the neighbour had none, and its seam was not G1 at all. The cases with no turn to
//! read off:
//! - `D` square to the neighbour's plane: the turn is a right angle either way round, and the way
//!   is the one that leaves (`α > 0`), as at every vertex; its length is all of `D`.
//! - `D` pointing back over the neighbour: turned the longer way, onto the leaving side, at its own
//!   length (elsewhere such a row is reflected across the curve).
//! - `D` along the curve, to rounding: nothing is square to it, so there is no pull. Refused
//!   ([`ROW_ALONG`]), which the caller turns into a message naming the side.
//!
//! **The pull between vertices** ([`SidePlan::follow`]; every attached sheet asks for it, a fill's and
//! a replacement's too). `α` between two vertices is otherwise the cubic Hermite function of their
//! values, so the pull reads the free row at the vertices alone. Along a long side the row's own
//! length changes between them (a slot 300 long and 30 wide: 12 at a split point and 2 to 5 along
//! the side), and a pull several times the row it replaces throws the strip past the rows behind.
//! Following the row, the side has
//!
//! ```text
//! α(u) = |E'(u) × D(u)| / |n(u)|
//! ```
//!
//! at every line of the grid the side is planned on (a thin band's lines are not among them), the turn
//! above at every place. A line where the row runs along the edge is not read: the row has no part
//! square to the edge to turn there, so it says nothing of the pull, which runs between the places
//! on its two sides as if the line were not there. (A cut that ends a reach keeps the value it was
//! planned with there; a smooth vertex, which has no other value, is refused, above.) Between the
//! places the pull itself, the length `p = α s` with `s = |n| / |E'|`, is a cubic spline with its knots
//! at those lines, each inner coefficient the values' broken line at its Greville abscissa
//! (Schoenberg's approximation: positive, and never outside the values it joins, the coefficients
//! being convex combinations of them). It passes through the vertices' values. Where two edges meet
//! smoothly the pull has one slope on both sides ([`between`]), so it need not flatten beside each
//! vertex: flattened, it made up its change over the sliver between a vertex and a line close by, and
//! the strip bent sharply there. At a corner and at a free end the slope stays 0.
//!
//! *The length between the lines.* `α = p / s`, and beside a plane or a sphere `s` holds the edge's
//! speed along the side. A chain with one speed at its smooth vertices ([`super::chain`]) runs
//! through a whole edge in a cell or two where the edge's handles are uneven, and its speed changes
//! many times over inside that cell. With `α` run from line to line instead of the length, a row was up
//! to 3.3 times as long there as the free row asks, and the sheet folded behind it. So `α` is a cubic
//! spline through `p / s` at the ends and the lines, `C2` as `T_1` and `T_2` must be, and each of its
//! cells is halved until the row's length is within [`OFF`] of `p` all through it
//! ([`alpha_through`]). The part is relative, so a part and its scaled copy are halved alike. Where `s`
//! is constant (a straight wall's edge) `α` is `p` over it and no cell is halved. The new knots are the
//! rows', so the strip's faces hold them and the saved cage does not. Its slope at an end is the one
//! that gives the row the pull's slope `p'` there,
//!
//! ```text
//! α' = (p' - α s') / s,
//! ```
//!
//! `s'` from the field's own derivatives ([`across_slope`]). With `s'` left out, `T_1` changed its slope
//! at a smooth vertex by the jump of `s'`, and the strip creased there. A cell is halved down to
//! [`SETTLE`]² of a cage span at the least, which ends the halving where `s` runs to 0 (the edge along
//! `N_u`).
//!
//! *The length beside a corner.* A corner of two attached sides sets its own `α`, the other edge's, once
//! it is solved, so its reach ([`Reach`]) has its own function from there to the far end. As the cubic
//! Hermite function of `α` it left the length to chance: where `s` grows threefold over the corner face
//! (a neighbour that widens there) `α` falls as much, the two bulge against each other, and the row stood
//! 60 out between ends of 42 and 34. The sheet bulged there, and at G2 its net doubled back on itself. So
//! the length runs there too ([`Reach::keep_length`]): the pull is the cubic with the
//! Bernstein coefficients `(p_c, p_c, p_f - h p_f' / 3, p_f)`, from the corner's with no slope to the far
//! end's with its slope, none of them below 0, so it stays between them; and `α` is the spline through
//! `p / s`, its cells halved as between the lines, with `α' = -α s' / s` at the corner. Where the Hermite
//! function is within [`OFF`] of `p / s` all through the reach it is kept, bit for bit, and up to twice
//! that off the two are blended, so a dragged sheet does not jump where the spline comes in.
//! Where the reach passes a cut, `s` changes its slope there, and `α` must change its own by `-α Δs' / s`
//! so that the length does not. So each stretch has its own spline, leaving the cut with the slope
//! `α' = (p' - α s') / s` of its own side. As one `C2` spline over the whole reach it left the change out;
//! [`carried`] put it back at the cut and it ran out over all of the next stretch. Where `s`
//! falls fast on a short stretch beside the corner and slowly beyond it, that took `α` below 0, and the
//! sheet was refused. What a lean adds to the slope at a cut still runs out over the next stretch.
//! `β` and the functions of `T_2` are still run from end to end there. At a slanted corner at G2 on an edge
//! whose speed changes many times over inside the corner face, the sheet may still fold.
//!
//! *Cuts.* A curve only `C1` (a rim a boolean fitted, its pieces a fraction of a cell long) is cut at
//! its joints at G2, and each cut was a vertex of flat slope with a free row blended from the
//! piece's two ends: a staircase that bent the strip, the finer the curve's pieces the tighter, so a
//! part and its scaled copy differed. Following the row, `α` runs on through a cut where both sides
//! read one field to rounding ([`SidePlan::one_field`]); at any other cut (a rational arc's joint,
//! where the field's scale jumps) the free row is read there.
//!
//! One field is one `N_u` and one tangent *direction*. The curve's speed along the side is no part
//! of it: with `E'` made `c E'` (`c > 0`), `n = E' × N_u` is made `c n`, so
//! `α = |E' × D| / |n|` is the same number, and with no lean at a cut nothing else of `T_1` and
//! `T_2` there holds `E'`. A joint lies where the speed is continuous ([`super::chain`], Where the
//! joints fall), but the speed still jumps a little where a joint was put on a line of the grid (Places
//! that are one there). How many joints lie beside a line follows from how finely the curve was fitted
//! to an absolute tolerance, so from the part's size: with the speeds compared, such joints ended the
//! reach in one size of a part and not in another.
//!
//! The row read at a cut is turned about the edge, `|E' × D| / |n|`, as at every line. Taken at its
//! whole length `|D|` instead, a row leaning along the edge at an angle `φ` from the square pulled
//! `1 / cos φ` times as hard at the cut as at the lines and vertices about it, and the change was
//! made up over the way to the next of them, which may be as little as [`SETTLE`] of a cell.
//!
//! *What a vertex brings runs on through the cuts too.* At a vertex two fields meet that agree only
//! as well as they were read (a sampled field beside an exact one), so `δ` there is not 0 and `T_1`
//! and `T_2` may have residuals. Taken to 0 at the next cut, they changed over the curve's first
//! piece, and a change `d` over a length `h` bends the row by about `d / h²`: the finer the curve's
//! pieces, so the larger the part, the tighter. A stadium window's fill bent to a radius of 12, and
//! its copy eight times as large to 0.2 of the same measure, beside the vertices of the rim. So a
//! cut where both sides read one field, at G2 `N_uu` too, is passed by the run it lies in
//! ([`SidePlan::joined`]) as a break that is not a vertex is: `δ`, `ρ` and `κ` are one cubic Hermite
//! function each over the run, and its end vertices' residuals are faded over their own fade
//! lengths, one cage span, whatever pieces lie there. `ρ` and `κ` move no point of `T_1` and `T_2`,
//! but the strip behind them: where a rational neighbour (a tube's own net) meets a sampled one,
//! `T_2` has a weight at the vertex, and `κ` taken to 0 over the first piece bent the strip's inside
//! and left its edge as it was. A plan that does not follow its row
//! ([`side_targets`] alone) keeps every cut as a vertex.
//!
//! *A corner's lean runs on through the cuts* where the side follows its free row. At a real corner of the rim
//! `T_1` leans along the edge: it is the other side's edge there, or the bisector at a kink. Taken to 0
//! at the first cut, `β` and `γ`, and at a corner of two attached sides all six functions and the
//! corner's fades, changed over the curve's first piece, a thirtieth of a side or less: a window's fill
//! folded at some spans and sizes and not at others, as the pieces fell. So a corner's values run out
//! over the whole corner face ([`Reach`]), and the lean at a kink at the last cut within its fade
//! length (the first cut, where none is).
//! What keeps the targets smooth at a cut on the way is not that the lean is 0. The curve and its
//! direction are continuous there and only `E''` jumps, and with it `N_us` where the neighbour's field
//! is made from `E'`. The curve lies in the neighbour, so `E'' · n = II(E', E')` does not jump, nor
//! does `N_us · n`: the jump of `-α N_us + β E''` lies in the tangent plane, `p N_u + q E'`. So `T_1`
//! has one slope on both sides when beyond the cut
//!
//! ```text
//! Δα' = p,   Δβ' = -q
//! ```
//!
//! and `T_2` one value when `γ` and `δ` take up the jump of `-2 α β N_us + β² E''` in the same way
//! ([`carried`]). `T_1` lies in the neighbour's plane on both sides whatever these are, so G1 is
//! untouched. A traced curve lies in the neighbour only to its tolerance, so `T_2` keeps a part along
//! `n` of that size (a ten-thousandth of it where measured), faded over the next stretch and told by
//! [`SideTargets::faded`] where it is above rounding. The jumps are read from the field's own
//! derivatives and not from the built rows': such a row may hold two knots a rounding apart at its
//! end, where its derivative is noise.
//!
//! *A free end leans with the free row.* At a side's free end no other edge asks for a lean. The end is
//! worked as a joint is, square to the edge ([`SidePlan::square_end`]), and the free row's own lean is
//! then added all along the side ([`super::lean`]), cut or not, so the sheet's own side runs on the way
//! its cage does. A lean at the end alone has to run out on the way to rows that stand square: within a
//! fade length it bent the strip, and over a whole edge that turns near its end the second row ran back
//! along the first and the sheet folded. With no lean at all the sheet's side left square and swung back
//! into its slant over its first cells, a dent anyone sees.
//!
//! **A turn towards the sheet.** Where the edge turns towards the sheet with radius `R`, in the
//! neighbour's plane, rows that leave square to it run together: `q` from the edge they lie `1 - q / R`
//! as far apart as on it, and beyond `R` they have crossed and the sheet is folded. The free row knows
//! nothing of `R`: beside a fillet it is several times as long. The sheet follows `T_1` alone over its
//! first rows: over a third of its first span at G1, whose second row `T_1` sets, and two thirds at G2,
//! whose third row `T_2` sets with it. So a pull `p` stands `q = k / 3 · depth · p` out at order `k`,
//! and `q` is kept within the room at the place ([`SidePlan::keep_within`]):
//!
//! - The room is `(1 - KEPT) R`, so the rows keep [`KEPT`] of the edge's own spacing: nothing is asked of
//!   the rows but that they do not come near crossing. With half kept, rows of a long slot in a tube that
//!   had not crossed were shortened to where the fill folded beside them. The room is endless where the
//!   edge is straight or turns away.
//! - The room a way `s` along the edge from there is at most `s` more, so a long row beside a turn
//!   comes down to it over its own length and not at a step.
//! - `1 / R` is the mean turn over a twentieth or so of the row's length (`SLIGHT / (1 - KEPT)`), so a turn of
//!   less than [`SLIGHT`] in all shortens nothing, however tight. Read at a point, `R` made a sheet jump
//!   by a twentieth of the edge when an arc of half a degree appeared at the edge's end. Such an arc
//!   may still fold the sheet over a thirtieth of the row's length.
//! - Rows that lean ([`super::lean`]) run together by the turn of their own direction, the edge's turn
//!   less the change of the lean's angle `ψ`, and lie `cos ψ` as far apart as the edge's points. So the
//!   turn is taken of the rows, and the room is `cos² ψ` of it: once for that spacing, once because the
//!   row is longer than its part square to the edge, which is what the pull measures.
//! - A row well within its room is not changed by a bit; from [`EASE`] under it on it is eased in
//!   ([`eased`]), so nothing jumps as an edge is dragged.
//!
//! A fill's and a replacement's rows are not shortened ([`SidePlan::keep_lengths`]). Such a sheet is laid
//! out inside its rim before it is attached, and its cage is fitted to these rows. Shortened at a corner
//! smaller than a span, they moved the cage's points beside it by more than the rows gained: of 96 fills of
//! rounded pockets the check then passed three more and four fewer.
//!
//! Where two reaches meet, their rows stand out by different lengths (`k` may differ, and the pull where
//! the two faces make an edge), so both keep the same part of them. A meeting held that way takes room
//! from the rest of its reach, so the parts of all the meetings are found together ([`settle`]).
//!
//! At a vertex the values are those of the sheet's parameter run slower: `T_1` times `m`, `T_2` times
//! `m²`, so G1 and G2 hold as they did. Every length is a part of another, so a scaled copy is the
//! same. A corner of two attached sides keeps its values, which are the two edges' own, and so does its
//! stretch: a turn there is not seen.
//!
//! **A row's knot on a line.** A smooth knot of a piece's curve or field reaches the side by the
//! piece's affine map, so where it is a line of the grid in exact arithmetic it comes out a rounding
//! beside it. A fade ends on the line itself ([`fade_ends`]), and the sum of the two then held both
//! values: more copies together than its degree allows once the strip's degree is reached, which the
//! face check reads as one knot of too high multiplicity (a rim curve of equal pieces beside a side
//! of as many spans: 1 with 7 copies and 1.0000000000000009 with 8 at degree 9, and the sheet could
//! not be stitched). So such a knot is put on the line as the rows are read
//! ([`Rows::onto_lines`]), within the counted rounding of the map: [`KNOT_REACH`] of the values it
//! joins, the curve's own ends taken at the map's slope. The curve moves by that rounding only.
//!
//! **A free row that points back.** The free row says where the sheet goes from the side. Where it
//! lies on the neighbour's side of the edge, `(R - E) · (E' × n) < 0` past its rounding with `R` the
//! row's own point at the place, the sheet's points lie over the faces it is attached to, while G1
//! makes it leave them the other way: it must turn by more than a right angle within its first
//! cells, and where the row lies flat on the neighbour it doubles back on itself. The rows still hold
//! G1 and G2 (the row is reflected or turned onto the leaving side), so nothing is refused;
//! [`SidePlan::turned_back`] counts the grid's lines where it is so, and the caller says it. A sign,
//! with no size in it: a scaled copy reads the same. It is one cause of a fold, not a proof that there
//! is none: a row beyond the edge by less than the pull can fold in a spot too.
//!
//! **The bookkeeping knots.** Each derivative row `T_1`, `T_2` is formed piecewise, so it holds
//! the stretches' cuts and the products' knots at full multiplicity where it may be smoother.
//! Each is passed through [`without_smooth_joints`] with the rounding bound of its computation
//! (`γ_n` over the sum of its terms' sizes, `n` counted from its degree, knots and product
//! levels), so a joint it does not need goes and the curve moves by rounding only. `T_0`, the
//! curve itself, keeps its knots. A row of a rational side (weights not all 0) is a 4D
//! polynomial whose fourth coordinate is not a weight, which that routine reads as one: it is
//! kept as it is (its joints are the curve's own, which the strip keeps anyway).
//!
//! **One point where pieces meet.** The pieces' `T_0` end points at a vertex are their curves'
//! ends, which differ by the vertex tolerance at most. [`meet_at_vertices`] sets both to their
//! homogeneous mean, so the strip faces on both sides share their column in every row.
//!
//! ***Per-edge orders** ([`side_plan_orders`]). The
//! pieces of a side may differ in order. Each piece is then worked at its own (its rows, its
//! stretches, its end values); a vertex where the two pieces agree is worked as above, and one
//! where the order drops from `k_h` to `k_l` by `solve_meeting`: the rows up to `k_l` take one
//! value there from both pieces, the higher piece's rows above `k_l` its own, as at a free end.
//! Those rows are eased to the lower strip's built derivatives when the faces are made
//! ([`super::strip::exact_side_orders`]). [`SidePlan::orders`] keeps them; a corner is solved at
//! the order of its stretch's piece ([`super::corner`]). With every order the side's, every step is
//! [`side_plan`]'s, call for call.
//!
//! **Faces of a thin band** ([`regrouped`]). A side
//! with a thin band is planned on the saved cage's breaks, as without one: its fades take one
//! saved cage span, its corners the saved cage's corner faces, so every target is the one the
//! side would have without the band. The band's lines move only the corner faces' far ends, to
//! the band's first span across. The targets are then regrouped onto the banded faces: cut where
//! a band's corner face ends inside a stretch, and joined where a saved corner face's end is no
//! face's end any more (both are breaks that are not vertices, so the rows are one curve across
//! them, `C1` at least, and the cut changes no target). So a corner face of the band is exactly its
//! own face, and the corner's fades and slopes keep the saved corner face's length, running on
//! through the band's columns into the strip beside it: the change from the corner reaches no
//! further than it does without the band, and is never squeezed into the band's first span (where
//! a jump `d` over a sliver `h` would bend the rows by about `d / h²`, the near-miss above). The
//! corner block's argument is unchanged: it reads the corner's mixed derivatives only.
//!
//! **Products.** `α N^h_u` and the like are [`CurveFunction::multiply_crv_4d`]; `α^2`, `αβ`,
//! `β^2` [`CurveFunction::multiply_func`]; sums raise the terms to one degree and refine them to
//! the union of their knots (Piegl and Tiller, *The NURBS Book*, §5.2-§5.5). Every step is
//! exact up to rounding.
//!
//! Deviations: none (no upstream counterpart). Every loop runs over the pieces and the vertices
//! of the input, polling the cancel token.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use std::cell::RefCell;
use std::ops::Range;

use crate::error::{Result, SolidError};
use crate::geom::tol::ANG_TOL_RAD;
use crate::kernel::CancelToken;
use crate::math::{det, Vec3};
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_fit::p1::interp_knots_and_derivs;
use crate::nurbs::funcs_basic::CurveFunction;
use crate::nurbs::geom::Interval;
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::{gamma, CPoint, NOW};

use super::chain::SETTLE;
use super::corner::{CornerEnd, CornerHold};
use super::field::{
    combo, deriv, dir4, ffmul, fmul, join, knots_of_multiplicity, lin4, map_pts, ops, scaled, xyz,
};
use super::lean::{self, lean_of, Lean, RowOrders};
use super::slopes::{one_slope, Between, Slopes, Stretch};
use super::strip::{onto_knots, KNOT_REACH};
use super::{CrossField, FieldKind, PieceTargets, MAX_ORDER};
use crate::nurbs::crv_reduce::without_smooth_joints;

const OP: &str = "nurbs::srf_attach::targets";

/// The rounded operations behind the wrap test's triple product: `E'`, `V` and `n` each carry at
/// most 8 roundings, the triple product 8 more.
pub(super) const D3_OPS: usize = 32;
/// The rounded operations behind a `T_1` residual: the frame's quantities 8, the candidate
/// direction 16 (the projection, the split, the rescale and the mean), the decomposition 16, the
/// span and the difference 8 more.
pub(super) const RESIDUAL1_OPS: usize = 48;
/// The same for a `T_2` residual: the base's products and sums and the mean add 16.
pub(super) const RESIDUAL2_OPS: usize = 64;
/// The rounded operations behind `E' × D` at a smooth vertex: `E'` carries 8, `D` 4, a component
/// of the product 3.
const ACROSS_OPS: usize = 16;

/// The refusal of a wrap at the side's start: the sheet would wrap around the outside of the convex
/// corner there. The caller compares a refusal's reason with it and names the corner.
pub const WRAP_START: &str = "the sheet would wrap around the outside of the convex corner at the \
     start of the side: attach one of the two sides with Touch (G0), or fill the corner";
/// The refusal of a wrap at the side's end ([`WRAP_START`]).
pub const WRAP_END: &str = "the sheet would wrap around the outside of the convex corner at the \
     end of the side: attach one of the two sides with Touch (G0), or fill the corner";
/// The refusal of a free row that runs along the edge where its turn about the edge is read (module
/// notes, The pull at a smooth vertex). The caller compares a refusal's reason with it and names the
/// side.
pub const ROW_ALONG: &str =
    "the sheet's points beside the side run along the edge at a place, so the \
     sheet has no direction away from it there";

/// The part of the wanted `α` a cell of its spline may be off before it is halved ([`alpha_through`]):
/// the row's length is off by as much.
const OFF: f64 = 0.05;

/// In how many parts a cell of `α` ([`alpha_through`]), and a knot span of the edge where its turn is
/// read ([`SidePlan::rooms`]), is cut to be read.
pub(super) const CELL_READS: usize = 8;

/// The part of the edge's own spacing the rows keep on the inside of its turn (module notes, A turn
/// towards the sheet).
pub(super) const KEPT: f64 = 1.0 / 3.0;

/// From how much under its limit a row is eased towards it, as a part of the limit ([`eased`]).
const EASE: f64 = 0.25;

/// The turn of the edge, in radians, that shortens no row however tight it is (module notes, A turn
/// towards the sheet).
pub(super) const SLIGHT: f64 = 1.0 / 32.0;

pub(super) fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// What the row of a reach leans at a place, in its frame, for each step square to the edge.
type LeanAt<'a> = &'a dyn Fn(usize, f64, &Frame) -> Result<f64>;

fn poll(cancel: Option<&CancelToken>) -> Result<()> {
    match cancel {
        Some(t) => t.check(OP),
        None => Ok(()),
    }
}

/// One curve of the chain, as the side uses it.
#[derive(Clone, Copy, Debug)]
pub struct Piece<'a> {
    /// The neighbour's field along the curve, to the side's order at least.
    pub field: &'a CrossField,
    /// The part of the curve the piece covers, in the curve's own parameter.
    pub range: [f64; 2],
    /// Whether the curve runs against the side's parameter.
    pub reversed: bool,
    /// The piece's interval of the side's parameter `u`; consecutive pieces share their ends
    /// exactly.
    pub side_range: [f64; 2],
    /// Where the joints of the field that lie on the piece ([`joints`]) meet the side, each as
    /// `[s, u]`, the curve's parameter and the side's ([`super::chain`], Places that are one);
    /// joints beyond the piece are not read. A joint not listed lies where the affine map of
    /// `range` onto `side_range` puts it; a place listed that is no joint of the field, a knot where
    /// only the curve's speed jumps or a smooth one put on a line of the grid, is worked as one, the
    /// map from the curve to the side changing there.
    pub joints: &'a [[f64; 2]],
}

/// The data at one vertex of the chain (its ends included).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    /// The free row's vector at the vertex (G1: the first inner row's point minus the edge's;
    /// G2: the second inner row's): its direction is projected and its length kept.
    pub d_free: Vec3,
    /// How far along `u` an order that cannot hold at the vertex fades back in (one cage span).
    pub fade: f64,
    /// At a kink of a filled sheet's loop (a split point or a passed reflex vertex), the loop's G0
    /// bisector there: the unit bisector of the interior
    /// angle in the plane of the two tangents ([`super::loops::kink_bisector`]). Each piece's cross
    /// direction is then this bisector projected into its own tangent plane, whatever the free
    /// row's direction (module notes, One cross vector per vertex); its length is still the free
    /// row's. `None` everywhere else, which is the free row's rule.
    pub bisect: Option<Vec3>,
}

/// One attached side: its pieces in chain order, its order and its vertex data.
#[derive(Clone, Copy, Debug)]
pub struct SideInput<'a> {
    /// The pieces, in the side's direction.
    pub pieces: &'a [Piece<'a>],
    /// The order: 0 (G0), 1 (G1) or 2 (G2).
    pub order: usize,
    /// One per vertex: `pieces.len() + 1`, the side's start first.
    pub vertices: &'a [Vertex],
    /// Whether the side's start and end are corners where the adjacent side is attached too:
    /// their values come from [`super::corner::corner_solve`], not from the free row.
    pub corners: [bool; 2],
    /// The lines of the sheet's grid along the side, in its parameter and increasing: a fade ends
    /// on one where it ends beside one.
    pub lines: &'a [f64],
}

/// The [`Side`] that reads a curve at a knot in the span before it (`before`) or in the one after it.
/// The names say where the knot lies in that span: [`Side::Right`] picks the span that ends at it.
pub(super) fn reading(before: bool) -> Side {
    if before {
        Side::Right
    } else {
        Side::Left
    }
}

// ---- one piece's rows on the side's parameter -------------------------------------------

/// A piece's field on the side's parameter, scaled.
#[derive(Clone, Debug)]
pub(super) struct Rows {
    pub(super) e: Curve,
    pub(super) e1: Curve,
    pub(super) e2: Option<Curve>,
    pub(super) nu: Option<Curve>,
    pub(super) nuu: Option<Curve>,
    pub(super) nus: Option<Curve>,
    pub(super) kind: FieldKind,
}

impl Rows {
    fn of(piece: &Piece<'_>, order: usize) -> Result<Self> {
        let [s0, s1] = piece.range;
        let [u0, u1] = piece.side_range;
        if !(s0 < s1 && u0 < u1 && (u1 - u0).is_finite() && (s1 - s0).is_finite()) {
            return Err(invalid("an empty or unbounded piece"));
        }
        let prep = |c: &Curve| -> Result<Curve> {
            let c = c.extract_seg(s0, s1)?;
            let mut c = if piece.reversed { c.reversed()? } else { c };
            c.reparam_to_interval(Interval::new(u0, u1))?;
            Ok(c)
        };
        let f = piece.field;
        let need = |c: Option<&Curve>| -> Result<Curve> {
            prep(c.ok_or_else(|| invalid("an order above G0 needs the neighbour's field"))?)
        };
        let e = prep(&f.e)?;
        let e1 = deriv(&e)?;
        let sign = if piece.reversed { -1.0 } else { 1.0 };
        let slope = sign * (s1 - s0) / (u1 - u0);
        let (nu, e2, nuu, nus) = match order {
            0 => (None, None, None, None),
            1 => {
                // what a lean carried through a cut reads ([`carried`]): taken on the whole field, as
                // a row's own derivative may be noise at its end
                let along = f.n_u.as_ref().map(deriv).transpose()?;
                (
                    Some(need(f.n_u.as_ref())?),
                    None,
                    None,
                    Some(scaled(&need(along.as_ref())?, slope)?),
                )
            }
            _ => (
                Some(need(f.n_u.as_ref())?),
                Some(deriv(&e1)?),
                Some(need(f.n_uu.as_ref())?),
                Some(scaled(&need(f.n_us.as_ref())?, slope)?),
            ),
        };
        Ok(Self {
            e,
            e1,
            e2,
            nu,
            nuu,
            nus,
            kind: f.kind,
        })
    }

    fn scaled(self, k: f64) -> Result<Self> {
        let s = |c: Option<Curve>| c.map(|c| scaled(&c, k)).transpose();
        Ok(Self {
            e: scaled(&self.e, k)?,
            e1: scaled(&self.e1, k)?,
            e2: s(self.e2)?,
            nu: s(self.nu)?,
            nuu: s(self.nuu)?,
            nus: s(self.nus)?,
            kind: self.kind,
        })
    }

    /// The rows with the curve's end control point at the start (`at_end = false`) or the end
    /// set to `p` (a corner point both sides take), its derivatives taken again.
    pub(super) fn pinned(&self, at_end: bool, p: CPoint) -> Result<Self> {
        let mut e = self.e.clone();
        let pts = e.cpts_mut();
        let slot = if at_end {
            pts.last_mut()
        } else {
            pts.first_mut()
        };
        match slot {
            Some(x) => *x = p,
            None => return Err(invalid("an empty control polygon")),
        }
        let e1 = deriv(&e)?;
        let e2 = match &self.e2 {
            Some(_) => Some(deriv(&e1)?),
            None => None,
        };
        Ok(Self {
            e,
            e1,
            e2,
            ..self.clone()
        })
    }

    /// The rows' values at `u` inside the piece, from its left (`before`) or its right.
    pub(super) fn at(&self, u: f64, before: bool) -> Result<End> {
        let pick = |c: Option<&Curve>| -> Result<CPoint> {
            let Some(c) = c else {
                return Ok(CPoint::ZERO);
            };
            let (lo, hi) = c.param_bounds();
            if before && u > lo {
                return last_or_first(&c.extract_seg(lo, u)?, true);
            }
            if u >= hi {
                return last_or_first(c, true);
            }
            last_or_first(&c.extract_seg(u, hi)?, false)
        };
        Ok(End {
            e: pick(Some(&self.e))?,
            e1: pick(Some(&self.e1))?,
            e2: pick(self.e2.as_ref())?,
            nu: pick(self.nu.as_ref())?,
            nuu: pick(self.nuu.as_ref())?,
            nus: pick(self.nus.as_ref())?,
        })
    }

    /// The rows' values at the start (`at_end = false`) or the end: their end control points
    /// (every row is clamped).
    pub(super) fn end(&self, at_end: bool) -> Result<End> {
        let pick = |c: Option<&Curve>| -> Result<CPoint> {
            let Some(c) = c else {
                return Ok(CPoint::ZERO);
            };
            let p = if at_end {
                c.cpts().last()
            } else {
                c.cpts().first()
            };
            p.copied()
                .ok_or_else(|| invalid("an empty control polygon"))
        };
        Ok(End {
            e: pick(Some(&self.e))?,
            e1: pick(Some(&self.e1))?,
            e2: pick(self.e2.as_ref())?,
            nu: pick(self.nu.as_ref())?,
            nuu: pick(self.nuu.as_ref())?,
            nus: pick(self.nus.as_ref())?,
        })
    }

    /// [`Rows::end`] with the curve's second derivative at any order.
    pub(super) fn end_and_second(&self, at_end: bool) -> Result<End> {
        Ok(End {
            e2: last_or_first(&deriv(&self.e1)?, at_end)?,
            ..self.end(at_end)?
        })
    }

    /// The rows' own derivatives along the side, each in the place of the row it is of.
    pub(super) fn slopes(&self) -> Result<Self> {
        let d = |c: &Option<Curve>| c.as_ref().map(deriv).transpose();
        Ok(Self {
            e: self.e1.clone(),
            e1: deriv(&self.e1)?,
            e2: d(&self.e2)?,
            nu: d(&self.nu)?,
            nuu: d(&self.nuu)?,
            nus: d(&self.nus)?,
            kind: self.kind,
        })
    }

    /// The rows of `piece` with each inner knot that is one of the side's `lines` in exact arithmetic
    /// put on it (module notes, A row's knot on a line).
    fn onto_lines(mut self, piece: &Piece<'_>, lines: &[f64]) -> Self {
        let ([s0, s1], [u0, u1]) = (piece.range, piece.side_range);
        let slope = (u1 - u0) / (s1 - s0);
        let reach = KNOT_REACH * (u0.abs() + u1.abs() + slope * (s0.abs() + s1.abs()));
        for c in [&mut self.e, &mut self.e1].into_iter().chain(
            [&mut self.e2, &mut self.nu, &mut self.nuu, &mut self.nus]
                .into_iter()
                .flatten(),
        ) {
            onto_knots(c, lines, reach);
        }
        self
    }

    /// The interval the rows are on.
    pub(super) fn bounds(&self) -> (f64, f64) {
        self.e.param_bounds()
    }

    /// The curve and the neighbour's rows.
    pub(super) fn curves(&self) -> impl Iterator<Item = &Curve> + '_ {
        [&self.nu, &self.nuu, &self.nus]
            .into_iter()
            .flatten()
            .chain(std::iter::once(&self.e))
    }

    /// The rows' own knots, their ends included (repeated values with them).
    fn knots(&self) -> impl Iterator<Item = f64> + '_ {
        self.curves().flat_map(|c| c.knots().iter().copied())
    }
}

/// A piece's rows at one of its ends.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct End {
    pub(super) e: CPoint,
    pub(super) e1: CPoint,
    pub(super) e2: CPoint,
    pub(super) nu: CPoint,
    pub(super) nuu: CPoint,
    pub(super) nus: CPoint,
}

/// The Euclidean frame of a piece's end: the point, the tangent `E'`, the neighbour's `N_u`
/// and the normal `n = E' × N_u`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    pub(super) w: f64,
    pub(super) p: Vec3,
    pub(super) t: Vec3,
    pub(super) nu: Vec3,
    pub(super) n: Vec3,
    pub(super) nn: f64,
}

impl Frame {
    pub(super) fn of(end: &End) -> Result<Self> {
        let w = end.e.w;
        if !(w > 0.0 && w.is_finite()) {
            return Err(invalid("a weight that is not positive at a vertex"));
        }
        let p = xyz(end.e) / w;
        let t = (xyz(end.e1) - p * end.e1.w) / w;
        let nu = (xyz(end.nu) - p * end.nu.w) / w;
        let n = t.cross(nu);
        let nn = n.length_squared();
        if !(nn > 0.0 && nn.is_finite()) {
            return Err(invalid(
                "the curve and the neighbour's cross direction are parallel at a vertex",
            ));
        }
        Ok(Self { w, p, t, nu, n, nn })
    }

    /// The Euclidean vector a homogeneous derivative `c` stands for at the point.
    pub(super) fn euclid(&self, c: CPoint) -> Vec3 {
        (xyz(c) - self.p * c.w) / self.w
    }

    /// `(a, b)` with `v = a N_u + b E' + (a part along n)`.
    pub(super) fn split(&self, v: Vec3) -> (f64, f64) {
        (
            self.t.cross(v).dot(self.n) / self.nn,
            v.cross(self.nu).dot(self.n) / self.nn,
        )
    }

    /// The leave direction `E' × n`: `d · (E' × n) > 0` exactly when `d` leaves the neighbour.
    pub(super) fn leave(&self) -> Vec3 {
        self.t.cross(self.n)
    }

    /// `(a, b, c)` with `c4 = a N^h_u + b E^h' + c E^h + (w V_n, 0)`.
    pub(super) fn decompose(&self, end: &End, c4: CPoint) -> (f64, f64, f64) {
        let (a, b) = self.split(self.euclid(c4));
        let c = (c4.w - a * end.nu.w - b * end.e1.w) / self.w;
        (a, b, c)
    }

    /// The rounding bound of the residual `c4 - span(end, a, b, c)` after `ops` rounded
    /// operations: `γ_ops` times the sizes of its terms, each coefficient at its own size plus
    /// its conditioned size (module notes).
    pub(super) fn residual_bound(
        &self,
        end: &End,
        c4: CPoint,
        coefficients: [f64; 3],
        ops: usize,
    ) -> f64 {
        let v = self.euclid(c4);
        let [a, b, c] = coefficients;
        let a_m = a.abs() + l1(self.t) * l1(v) * l1(self.n) / self.nn;
        let b_m = b.abs() + l1(v) * l1(self.nu) * l1(self.n) / self.nn;
        let c_m = c.abs() + (c4.w.abs() + a_m * end.nu.w.abs() + b_m * end.e1.w.abs()) / self.w;
        gamma(ops) * (l4(c4) + a_m * l4(end.nu) + b_m * l4(end.e1) + c_m * l4(end.e))
    }

    /// `d` (a direction in the tangent plane that leaves) without its component along the
    /// curve: its `N_u` part, or the leave direction where it has none.
    fn without_lean(&self, d: Vec3) -> Vec3 {
        let (a, _) = self.split(d);
        if a == 0.0 {
            self.leave()
        } else {
            self.nu * a
        }
    }

    /// The free row `d` turned about the curve into the tangent plane, on the leaving side, without
    /// its component along the curve: `-α N_u`, `α = |E' × d| / |n|` (module notes, The pull at a
    /// smooth vertex). `None` where `d` runs along the curve, to rounding.
    fn turned(&self, d: Vec3) -> Option<Vec3> {
        let across = self.t.cross(d).length();
        (across > gamma(ACROSS_OPS) * l1(self.t) * l1(d))
            .then(|| self.nu * -(across / self.nn.sqrt()))
    }

    /// `D_free` projected onto the tangent plane, reflected across the curve if it points into
    /// the neighbour, the leave direction if nothing of it leaves.
    pub(super) fn own_direction(&self, d: Vec3) -> Vec3 {
        let nh = self.n / self.nn.sqrt();
        let dp = d - nh * d.dot(nh);
        let (a, b) = self.split(dp);
        let a = if a > 0.0 { -a } else { a };
        if a == 0.0 {
            self.leave()
        } else {
            self.nu * a + self.t * b
        }
    }
}

fn unit(v: Vec3) -> Result<Vec3> {
    v.length_and_unit()
        .map(|(_, u)| u)
        .ok_or_else(|| invalid("a zero leave direction at a vertex"))
}

/// `d` if it leaves across the other piece's curve too, else the bisector of the cone of
/// directions in this piece's plane that leave across both.
fn into_cone(own: &Frame, other: &Frame, d: Vec3) -> Result<Vec3> {
    if d.dot(other.leave()) > 0.0 {
        return Ok(d);
    }
    bisector(own, other)
}

/// The bisector of the cone of directions in `own`'s plane that leave across both pieces' curves:
/// the sum of `own`'s unit leave direction and the other's projected into `own`'s plane.
fn bisector(own: &Frame, other: &Frame) -> Result<Vec3> {
    let lo = unit(own.leave())?;
    let lt = unit(other.leave())?;
    let nh = unit(own.n)?;
    let b = lo + (lt - nh * lt.dot(nh));
    if !(b.length_squared() > 0.0) {
        return Err(invalid("a chain that turns back on itself at a vertex"));
    }
    Ok(b)
}

/// The end values of one piece at one vertex.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct EndValues {
    pub(super) alpha: f64,
    pub(super) beta: f64,
    pub(super) rho: f64,
    /// The faded residual of `T_1`.
    pub(super) r1: CPoint,
    /// The common value of `T_1`.
    pub(super) c1: CPoint,
    pub(super) gamma: f64,
    pub(super) delta: f64,
    pub(super) kappa: f64,
    pub(super) r2: CPoint,
    pub(super) c2: CPoint,
    /// Whether a residual above its rounding bound is faded from this end.
    pub(super) faded: bool,
    /// At a corner end: the slopes `β', ρ', γ', δ', κ'` in the parameter measured from this
    /// end into the piece (`α'` is [`EndValues::alpha_slope`]); 0 at every other end.
    pub(super) slopes: [f64; 5],
    /// At a corner end: `γ''` and `κ''` (`δ'' = 0` by construction); at a break that is not a
    /// vertex, the run's (module notes, Breaks that are not vertices); 0 elsewhere.
    pub(super) seconds: [f64; 2],
    /// At a break that is not a vertex: `α'` of the run there, measured from this end into the
    /// piece, as `slopes`. At an end where the pull keeps its length: the slope that goes with it
    /// ([`SidePlan::follow`], [`Reach::keep_length`]). 0 elsewhere.
    pub(super) alpha_slope: f64,
    /// At a cut inside a corner's reach: `δ''` there ([`Reach`]); 0 elsewhere (`δ'' = 0` at a corner
    /// by construction).
    pub(super) delta_second: f64,
    /// At a cut a lean runs on through ([`carried`]): what `T_2` has there beside this stretch's span,
    /// faded over the stretch. Set there only, with `α'` other than the pull's.
    pub(super) left: Option<CPoint>,
    /// At a corner end: the corner fades, `corner[m][l]` the vector row `m` fades by with the
    /// basis `φ_l` over the whole piece (module notes of [`super::corner`]); `None` at every
    /// other end, which fades its `r1`, `r2` over its fade length and pins `c1`, `c2`.
    pub(super) corner: Option<[[CPoint; 3]; 3]>,
}

impl EndValues {
    /// The values with the sheet's parameter across the edge run `m` times as fast: `T_1` is `m` times
    /// as long and `T_2` `m²` times, whatever each is made of. For an end that is no corner.
    pub(super) fn shorten(&mut self, m: f64) {
        let square = m * m;
        for x in [&mut self.alpha, &mut self.beta, &mut self.rho] {
            *x *= m;
        }
        for x in [&mut self.gamma, &mut self.delta, &mut self.kappa] {
            *x *= square;
        }
        for (x, k) in [
            (&mut self.r1, m),
            (&mut self.c1, m),
            (&mut self.r2, square),
            (&mut self.c2, square),
        ] {
            *x = lin4(k, *x, 0.0, CPoint::ZERO);
        }
    }
}

/// `T^h_2`'s part fixed by `α` and `β` at an end.
pub(super) fn base2(end: &End, alpha: f64, beta: f64) -> CPoint {
    let a = lin4(alpha * alpha, end.nuu, -2.0 * alpha * beta, end.nus);
    lin4(1.0, a, beta * beta, end.e2)
}

/// `a N^h_u + b E^h' + c E^h` at an end.
pub(super) fn span(end: &End, a: f64, b: f64, c: f64) -> CPoint {
    lin4(1.0, lin4(a, end.nu, b, end.e1), c, end.e)
}

/// The 1-norm.
pub(super) fn l1(v: Vec3) -> f64 {
    v.x.abs() + v.y.abs() + v.z.abs()
}

/// The 1-norm of all four coordinates.
pub(super) fn l4(c: CPoint) -> f64 {
    c.x.abs() + c.y.abs() + c.z.abs() + c.w.abs()
}

/// The end values of the pieces before (`ends[0]`) and after (`ends[1]`) one vertex that is not
/// a corner of two attached sides (those are [`super::corner::corner_solve`]'s). At a stretch
/// cut (`cut`) the lean is 0: `β = γ = 0`, the free row's component along the curve dropped, and at
/// a smooth vertex too, its free row turned about the curve (module notes).
pub(super) fn solve_vertex(
    ends: [Option<&End>; 2],
    vertex: &Vertex,
    order: usize,
    cut: bool,
) -> Result<[Option<EndValues>; 2]> {
    let mut out = [None, None];
    if order == 0 {
        for (o, e) in out.iter_mut().zip(ends) {
            *o = e.map(|_| EndValues::default());
        }
        return Ok(out);
    }
    let len = vertex.d_free.length();
    if !(len > 0.0 && len.is_finite()) {
        return Err(invalid("the free row meets the edge at a vertex"));
    }
    let frames = [
        ends[0].map(Frame::of).transpose()?,
        ends[1].map(Frame::of).transpose()?,
    ];
    // a vertex the chain runs on through smoothly takes no lean, as a joint inside a curve
    // (module notes, No lean at a smooth vertex), and its free row is turned about the curve
    let turn = !cut && vertex.bisect.is_none() && smooth(&frames);
    let cut = cut || turn;
    // each piece's own direction, into the cone of both where two meet
    let mut dirs = [None, None];
    for (d, f) in dirs.iter_mut().zip(&frames) {
        let Some(f) = f else { continue };
        *d = Some(if turn {
            f.turned(vertex.d_free).ok_or_else(|| invalid(ROW_ALONG))?
        } else {
            let own = f.own_direction(vertex.bisect.unwrap_or(vertex.d_free));
            if cut {
                f.without_lean(own)
            } else {
                own
            }
        });
    }
    // at a cut both sides are one face: the direction leaves across both as it is; at a kink of
    // a filled sheet's loop each piece keeps the G0 bisector's projection
    if let (false, None, [Some(fl), Some(fr)], [Some(dl), Some(dr)]) =
        (cut, vertex.bisect, &frames, dirs)
    {
        dirs = [Some(into_cone(fl, fr, dl)?), Some(into_cone(fr, fl, dr)?)];
    }
    // the candidates `(w D, 0)`: a turned free row at its own length, any other at the free row's
    let mut own = [None, None];
    for ((o, d), f) in own.iter_mut().zip(dirs).zip(&frames) {
        if let (Some(d), Some(f)) = (d, f) {
            let dl = d.length();
            if !(dl > 0.0 && dl.is_finite()) {
                return Err(invalid("no direction leaves the edge at a vertex"));
            }
            let d = if turn { d } else { d * (len / dl) };
            *o = Some((d, dir4(d * f.w)));
        }
    }
    let c1 = match own {
        [Some((_, l)), Some((_, r))] => lin4(0.5, l, 0.5, r),
        [Some((_, x)), None] | [None, Some((_, x))] => x,
        [None, None] => return Err(invalid("a vertex with no piece")),
    };
    let mut first = [None, None];
    for (((o, e), f), d) in first.iter_mut().zip(ends).zip(&frames).zip(own) {
        let (Some(e), Some(f), Some((d, _))) = (e, f, d) else {
            continue;
        };
        let alpha = -f.split(d).0;
        if !(alpha > 0.0 && alpha.is_finite()) {
            return Err(invalid(
                "the cross derivative does not leave the neighbour at a vertex",
            ));
        }
        let (_, b, rho) = f.decompose(e, c1);
        let beta = if cut { 0.0 } else { b };
        let r1 = lin4(1.0, c1, -1.0, span(e, -alpha, beta, rho));
        let faded = l4(r1) > f.residual_bound(e, c1, [-alpha, beta, rho], RESIDUAL1_OPS);
        *o = Some((alpha, beta, rho, r1, faded));
    }
    if order < 2 {
        for (o, x) in out.iter_mut().zip(first) {
            *o = x.map(|(alpha, beta, rho, r1, faded)| EndValues {
                alpha,
                beta,
                rho,
                r1,
                c1,
                faded,
                ..EndValues::default()
            });
        }
        return Ok(out);
    }
    let mut bases = [None, None];
    for ((b, e), x) in bases.iter_mut().zip(ends).zip(first) {
        if let (Some(e), Some((alpha, beta, _, _, _))) = (e, x) {
            *b = Some(base2(e, alpha, beta));
        }
    }
    let c2 = match bases {
        [Some(l), Some(r)] => lin4(0.5, l, 0.5, r),
        [Some(x), None] | [None, Some(x)] => x,
        [None, None] => return Err(invalid("a vertex with no piece")),
    };
    // the mean carries both bases' rounding
    let spread: f64 = bases.iter().flatten().map(|b| l4(*b)).sum();
    for ((((o, e), f), x), b) in out.iter_mut().zip(ends).zip(&frames).zip(first).zip(bases) {
        let (Some(e), Some(f), Some((alpha, beta, rho, r1, faded1)), Some(b)) = (e, f, x, b) else {
            continue;
        };
        let delta4 = lin4(1.0, c2, -1.0, b);
        let (a, g, k) = f.decompose(e, delta4);
        let g = if cut { 0.0 } else { g };
        let r2 = lin4(1.0, delta4, -1.0, span(e, a, g, k));
        // the base's own terms and the common value carry rounding into `delta4` too
        let base = alpha * alpha * l4(e.nuu)
            + 2.0 * (alpha * beta).abs() * l4(e.nus)
            + beta * beta * l4(e.e2);
        let bound2 = f.residual_bound(e, delta4, [a, g, k], RESIDUAL2_OPS)
            + gamma(RESIDUAL2_OPS) * (l4(c2) + base + spread);
        *o = Some(EndValues {
            alpha,
            beta,
            rho,
            r1,
            c1,
            gamma: g,
            delta: a,
            kappa: k,
            r2,
            c2,
            faded: faded1 || l4(r2) > bound2,
            ..EndValues::default()
        });
    }
    Ok(out)
}

/// Whether two pieces meet at a vertex with one tangent direction: their curves' tangents there
/// [`parallel`]. One piece (a side's end) is no such vertex.
fn smooth(frames: &[Option<Frame>; 2]) -> bool {
    let [Some(l), Some(r)] = frames else {
        return false;
    };
    parallel(l.t, r.t)
}

/// Whether two directions are one within the kernel's angle floor ([`ANG_TOL_RAD`]), the angle
/// measured stably as `atan2(|a × b|, a · b)`.
pub(super) fn parallel(a: Vec3, b: Vec3) -> bool {
    let angle = det::atan2(a.cross(b).length(), a.dot(b));
    angle.is_finite() && angle <= ANG_TOL_RAD
}

/// The end values at a vertex whose two pieces may differ in order (per-edge orders): `orders` are
/// the pieces' before and after it. Where they agree,
/// or only one piece is there, this is [`solve_vertex`] at that order, today's call. Where the
/// order drops from `k_h` to `k_l`, the rows up to `k_l` take their common value from both pieces
/// ([`solve_vertex`] at `k_l`), and the higher piece's rows above `k_l` its own value, as at a free
/// end: at `k_l = 0` its whole end as a free end; at `k_l = 1` its row 2 the part `α` and `β` fix
/// (`γ = δ = κ = 0`, no residual). Those rows are eased to the lower strip's built derivatives when
/// the faces are made ([`super::strip::exact_side_orders`]), so their value here only seeds the
/// cage's fit. The free row's vector at such a vertex is the higher piece's.
pub(super) fn solve_meeting(
    ends: [Option<&End>; 2],
    vertex: &Vertex,
    orders: [usize; 2],
    cut: bool,
) -> Result<[Option<EndValues>; 2]> {
    let [ob, oa] = orders;
    let (eb, ea) = match ends {
        [Some(b), Some(a)] if ob != oa => (b, a),
        [None, Some(_)] => return solve_vertex(ends, vertex, oa, cut),
        _ => return solve_vertex(ends, vertex, ob, cut),
    };
    let (kl, high_before) = if ob > oa { (oa, true) } else { (ob, false) };
    let kh = ob.max(oa);
    let [vb, va] = solve_vertex(ends, vertex, kl, cut)?;
    let high_end = if high_before { eb } else { ea };
    let own = if kl == 0 {
        let alone = if high_before {
            [Some(eb), None]
        } else {
            [None, Some(ea)]
        };
        let [b, a] = solve_vertex(alone, vertex, kh, cut)?;
        if high_before {
            b
        } else {
            a
        }
    } else {
        let common = if high_before { vb } else { va };
        common.map(|v| EndValues {
            c2: base2(high_end, v.alpha, v.beta),
            ..v
        })
    };
    Ok(if high_before { [own, va] } else { [vb, own] })
}

// ---- the piece's splines ----------------------------------------------------------------

/// The Bézier function of degree `coefs.len() - 1` on `[lo, hi]` with these Bernstein
/// coefficients.
fn bernstein(lo: f64, hi: f64, coefs: Vec<f64>) -> Result<CurveFunction> {
    let p = coefs
        .len()
        .checked_sub(1)
        .ok_or_else(|| invalid("an empty Bernstein polynomial"))?;
    let mut knots = vec![lo; p + 1];
    knots.extend(std::iter::repeat_n(hi, p + 1));
    CurveFunction::new(coefs, p, knots)
}

/// The cubic Hermite function from `v0` at `lo` to `v1` at `hi`, its slopes `s0` and `s1`
/// measured from each end into the piece (`d/du` at `lo`, `-d/du` at `hi`): Bernstein
/// coefficients `(v0, v0 + h s0 / 3, v1 + h s1 / 3, v1)`, `h = hi - lo`. With zero slopes it is
/// `(v0, v0, v1, v1)`, monotone between its end values.
fn hermite3(lo: f64, hi: f64, [v0, s0]: [f64; 2], [v1, s1]: [f64; 2]) -> Result<CurveFunction> {
    let h = hi - lo;
    bernstein(lo, hi, vec![v0, v0 + h * s0 / 3.0, v1 + h * s1 / 3.0, v1])
}

/// The quintic Hermite function with value, slope and second derivative `[v, s, c]` at each
/// end, slopes measured from each end into the piece: Bernstein coefficients
/// `(v0, v0 + h s0/5, v0 + 2h s0/5 + h^2 c0/20, v1 + 2h s1/5 + h^2 c1/20, v1 + h s1/5, v1)`
/// (the clamped end formulas of a quintic Bézier: `B' = 5 (b_1 - b_0) / h`,
/// `B'' = 20 (b_2 - 2 b_1 + b_0) / h^2`).
fn hermite5(lo: f64, hi: f64, a: [f64; 3], b: [f64; 3]) -> Result<CurveFunction> {
    bernstein(lo, hi, quintic_coefficients(hi - lo, a, b).to_vec())
}

/// [`hermite5`]'s Bernstein coefficients over a length `h`.
fn quintic_coefficients(h: f64, [v0, s0, c0]: [f64; 3], [v1, s1, c1]: [f64; 3]) -> [f64; 6] {
    [
        v0,
        v0 + h * s0 / 5.0,
        v0 + 2.0 * h * s0 / 5.0 + h * h * c0 / 20.0,
        v1 + 2.0 * h * s1 / 5.0 + h * h * c1 / 20.0,
        v1 + h * s1 / 5.0,
        v1,
    ]
}

/// `ψ r`: the quintic step from 1 at the start (`at_start`) or the end of `[lo, hi]` to 0 at
/// `uf`, the fade's far end ([`fade_ends`]), flat to second order at both ends of the fade
/// (Bernstein coefficients `(1, 1, 1, 0, 0, 0)`, mirrored at the end, on the knots
/// `[lo^6, u_f^3, hi^6]`, or on `[lo^6, hi^6]` where the fade covers the piece), so the row stays
/// `C2`, times the constant `r`.
fn faded(lo: f64, hi: f64, uf: f64, at_start: bool, r: CPoint) -> Result<Curve> {
    let rep = |x: f64, n: usize| std::iter::repeat_n(x, n);
    let (coefs, knots): (Vec<f64>, Vec<f64>) = match (at_start, uf > lo && uf < hi) {
        (true, true) => (
            vec![1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            rep(lo, 6).chain(rep(uf, 3)).chain(rep(hi, 6)).collect(),
        ),
        (true, false) => (
            vec![1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
            rep(lo, 6).chain(rep(hi, 6)).collect(),
        ),
        (false, true) => (
            vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            rep(lo, 6).chain(rep(uf, 3)).chain(rep(hi, 6)).collect(),
        ),
        (false, false) => (
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            rep(lo, 6).chain(rep(hi, 6)).collect(),
        ),
    };
    let pts = coefs.iter().map(|&k| lin4(k, r, 0.0, r)).collect();
    Curve::new(pts, 5, knots)
}

/// `Σ_l φ_l r_l`: the corner fade of one row over the whole piece `[lo, hi]` from its start
/// (`at_start`) or its end, `φ_l` the quintic Hermite basis with `φ_l^(i) = δ_il` (`i <= 2`) at
/// the corner, derivatives measured from the corner into the piece, and flat to second order at
/// the far end: Bernstein coefficients `(r_0, r_0 + h r_1/5, r_0 + 2h r_1/5 + h^2 r_2/20, 0, 0,
/// 0)`, mirrored at the end ([`super::corner`]'s module notes).
pub(super) fn corner_fade(lo: f64, hi: f64, at_start: bool, r: [CPoint; 3]) -> Result<Curve> {
    let h = hi - lo;
    let [r0, r1, r2] = r;
    let b1 = lin4(1.0, r0, h / 5.0, r1);
    let b2 = lin4(1.0, lin4(1.0, r0, 2.0 * h / 5.0, r1), h * h / 20.0, r2);
    let z = CPoint::ZERO;
    let mut pts = vec![r0, b1, b2, z, z, z];
    if !at_start {
        pts.reverse();
    }
    let mut knots = vec![lo; 6];
    knots.extend(std::iter::repeat_n(hi, 6));
    Curve::new(pts, 5, knots)
}

/// `c` with its first control point set to `a` (unless `None`) and its last to `b`.
fn pinned(mut c: Curve, a: Option<CPoint>, b: Option<CPoint>) -> Result<Curve> {
    let pts = c.cpts_mut();
    if pts.is_empty() {
        return Err(invalid("an empty control polygon"));
    }
    if let (Some(f), Some(a)) = (pts.first_mut(), a) {
        *f = a;
    }
    if let (Some(l), Some(b)) = (pts.last_mut(), b) {
        *l = b;
    }
    Ok(c)
}

/// The largest absolute coordinate, the weight included, over the control points of `c`.
pub(super) fn mag(c: &Curve) -> f64 {
    c.cpts().iter().fold(0.0, |m, p| {
        m.max(p.x.abs())
            .max(p.y.abs())
            .max(p.z.abs())
            .max(p.w.abs())
    })
}

/// The largest absolute value of `f`.
fn fmax(f: &CurveFunction) -> f64 {
    f.values().iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// The rounding bound of a row of `levels` nested products and a sum on `row`'s degree and
/// knots, whose terms are at most `magnitude` in sum ([`super::field`]'s count).
fn row_bound(row: &Curve, levels: usize, magnitude: f64) -> f64 {
    gamma(ops(row.degree(), row.knots().len(), levels)) * magnitude
}

/// The far ends of the two vertex fades of `[lo, hi]`, one fade length in from each end. A fade may
/// end anywhere, so its end is a place on the side that is one with what lies beside it
/// ([`super::chain`], Places that are one): it is the nearest of `places` within [`SETTLE`] of the
/// fade's length, and the two ends are one value, the start's, where they lie that near each other.
/// `places` are the side's own ([`SidePlan::places`]): the grid's lines, the ends of the stretches
/// and the knots of their rows. An end left beside one of them would give the row two knots a
/// sliver apart, and where the rows are joined at that place the record reads the two as one knot
/// of more copies than the degree allows.
fn fade_ends(lo: f64, hi: f64, [f0, f1]: [f64; 2], places: &[f64]) -> [f64; 2] {
    let onto = |x: f64, fade: f64| {
        places
            .iter()
            .copied()
            .filter(|&k| (k - x).abs() <= SETTLE * fade)
            .min_by(|p, q| (p - x).abs().total_cmp(&(q - x).abs()))
            .unwrap_or(x)
    };
    let (a, b) = (onto(lo + f0, f0), onto(hi - f1, f1));
    if (a - b).abs() <= SETTLE * f0.min(f1) {
        [a, a]
    } else {
        [a, b]
    }
}

/// The Bernstein coefficients of the fade's quintic step `ψ` on its own `[0, 1]` ([`faded`]).
const STEP: [f64; 6] = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0];

/// The blossom of [`STEP`] at `args` (de Casteljau's algorithm with one argument per level,
/// Farin, *Curves and Surfaces for CAGD*, §3.4): `ψ(s)` at five equal arguments, and the
/// Bernstein coefficient `k` of `ψ` over `[a, b]` at `a` five minus `k` times and `b` `k` times.
/// A level at an argument of exactly 1 only shifts the coefficients, so a blossom with three or
/// more arguments 1 is exactly 0, as `ψ` is flat to second order there.
fn step_blossom(args: [f64; 5]) -> f64 {
    let mut c = STEP;
    for (level, &x) in args.iter().enumerate() {
        for j in 0..(5 - level) {
            let (Some(&p), Some(&q)) = (c.get(j), c.get(j + 1)) else {
                continue;
            };
            if let Some(slot) = c.get_mut(j) {
                *slot = (1.0 - x) * p + x * q;
            }
        }
    }
    c[0]
}

/// One fade of a run ([`run_fades`]): the residuals `r[0]` (`T_1`) and `r[1]` (`T_2`) of the
/// vertex at `v`, one of the run's ends, faded by `ψ` from 1 at `v` to 0 at `uf` inside the run,
/// and 0 beyond `uf` (`uf < v` at the run's end).
#[derive(Clone, Copy, Debug)]
struct RunFade {
    v: f64,
    uf: f64,
    r: [CPoint; 2],
}

impl RunFade {
    /// `x` in the step's own parameter: 0 at `v`, 1 at `uf`.
    fn s(&self, x: f64) -> f64 {
        (x - self.v) / (self.uf - self.v)
    }

    /// `ψ(x)`: 1 at `v`, 0 at and beyond `uf`.
    fn psi(&self, x: f64) -> f64 {
        let s = self.s(x);
        if s >= 1.0 {
            0.0
        } else {
            step_blossom([s; 5])
        }
    }

    /// `ψ r[m]` over the stretch `[lo, hi]` of the run: the step's part over its overlap with
    /// `[v, uf]` (its Bernstein coefficients by blossoming, convex combinations of the step's, so
    /// the part is at most `|r[m]|`), joined `C2` to the zero beyond `uf` by a knot of multiplicity
    /// 3, as [`faded`] joins them; `None` where the stretch lies beyond `uf`. On a stretch that
    /// starts at `v` this is [`faded`]'s curve.
    fn part(&self, lo: f64, hi: f64, m: usize) -> Result<Option<Curve>> {
        let r = self.r.get(m).copied().unwrap_or(CPoint::ZERO);
        let (a, b) = (self.v.min(self.uf), self.v.max(self.uf));
        let (x0, x1) = (lo.max(a), hi.min(b));
        if !(x1 > x0) {
            return Ok(None);
        }
        let (s0, s1) = (self.s(x0), self.s(x1));
        let d: Vec<f64> = (0..6)
            .map(|k| {
                let mut args = [s0; 5];
                for slot in args.iter_mut().take(k) {
                    *slot = s1;
                }
                step_blossom(args)
            })
            .collect();
        let rep = |x: f64, n: usize| std::iter::repeat_n(x, n);
        let zero = [0.0; 3];
        let (coefs, knots): (Vec<f64>, Vec<f64>) = if x0 == lo && x1 == hi {
            (d, rep(lo, 6).chain(rep(hi, 6)).collect())
        } else if x0 == lo {
            // the step ends at `uf = x1` inside the stretch: its last three coefficients are 0
            (
                d.iter().take(3).copied().chain(zero).chain(zero).collect(),
                rep(lo, 6).chain(rep(x1, 3)).chain(rep(hi, 6)).collect(),
            )
        } else if x1 == hi {
            // the step starts from 0 at `uf = x0` inside the stretch: its first three are 0
            (
                zero.into_iter()
                    .chain(zero)
                    .chain(d.iter().skip(3).copied())
                    .collect(),
                rep(lo, 6).chain(rep(x0, 3)).chain(rep(hi, 6)).collect(),
            )
        } else {
            return Err(invalid("a fade that ends twice inside one stretch"));
        };
        let pts = coefs.iter().map(|&k| lin4(k, r, 0.0, r)).collect();
        Curve::new(pts, 5, knots).map(Some)
    }
}

/// The fades of the run of stretches `first..=last` of `plan` (the vertices strictly between
/// them are breaks that are not vertices): each end vertex's residuals faded over its own fade
/// length into the run, as far as the run's other end ([`fade_ends`] on the run), as
/// [`piece_rows`] fades a stretch's. A corner end has none here: its fades are over its own
/// stretch ([`end_fade`]).
fn run_fades(plan: &SidePlan, first: usize, last: usize) -> Result<Vec<RunFade>> {
    let missing = || invalid("a stretch without its rows");
    let lo = plan.rows.get(first).ok_or_else(missing)?.bounds().0;
    let hi = plan.rows.get(last).ok_or_else(missing)?.bounds().1;
    let f0 = plan.fades.get(first).ok_or_else(missing)?[0];
    let f1 = plan.fades.get(last).ok_or_else(missing)?[1];
    let [g0, g1] = fade_ends(lo, hi, [f0, f1], &plan.places);
    let mut out = Vec::new();
    if !(first == 0 && plan.corners[0]) {
        let e = plan.starts.get(first).ok_or_else(missing)?;
        out.push(RunFade {
            v: lo,
            uf: g0.min(hi),
            r: [e.r1, e.r2],
        });
    }
    if !(last + 1 == plan.rows.len() && plan.corners[1]) {
        let e = plan.ends.get(last).ok_or_else(missing)?;
        out.push(RunFade {
            v: hi,
            uf: g1.max(lo),
            r: [e.r1, e.r2],
        });
    }
    Ok(out)
}

/// The value, first and second derivative at `x` of the cubic Hermite function on `[lo, hi]`
/// with values `v0`, `v1` and slopes `s0`, `s1` measured from each end into the piece
/// ([`hermite3`]'s, by its Bernstein coefficients).
fn hermite3_at(lo: f64, hi: f64, [v0, s0]: [f64; 2], [v1, s1]: [f64; 2], x: f64) -> [f64; 3] {
    let h = hi - lo;
    let b = [v0, v0 + h * s0 / 3.0, v1 + h * s1 / 3.0, v1];
    let t = (x - lo) / h;
    let u = 1.0 - t;
    let value =
        u * u * u * b[0] + 3.0 * u * u * t * b[1] + 3.0 * u * t * t * b[2] + t * t * t * b[3];
    let d = [b[1] - b[0], b[2] - b[1], b[3] - b[2]];
    let slope = 3.0 / h * (u * u * d[0] + 2.0 * u * t * d[1] + t * t * d[2]);
    let second = 6.0 / (h * h) * (u * (d[1] - d[0]) + t * (d[2] - d[1]));
    [value, slope, second]
}

/// One end's fade of row `m` (1 or 2): its corner fade over the whole piece, or its vertex
/// fade to `uf` ([`fade_ends`]), and the fade's size.
fn end_fade(
    lo: f64,
    hi: f64,
    uf: f64,
    at_start: bool,
    e: &EndValues,
    m: usize,
) -> Result<(Curve, f64)> {
    if let Some(c) = &e.corner {
        let r = c.get(m).copied().unwrap_or([CPoint::ZERO; 3]);
        let h = hi - lo;
        let size = l4(r[0]) + 2.0 * h / 5.0 * l4(r[1]) + h * h / 20.0 * l4(r[2]);
        Ok((corner_fade(lo, hi, at_start, r)?, size))
    } else {
        let r = if m == 1 { e.r1 } else { e.r2 };
        Ok((faded(lo, hi, uf, at_start, r)?, l4(r)))
    }
}

/// The functions a stretch's rows are made with: `α, β, ρ` of `T_1`, and at G2 `γ, δ, κ` of `T_2`.
#[derive(Clone, Debug)]
pub(super) struct Functions {
    pub(super) first: [CurveFunction; 3],
    pub(super) second: Option<[CurveFunction; 3]>,
}

impl Functions {
    /// The functions on `[lo, hi]` from the end values at its start (`s`) and end (`t`). `α` is
    /// `pull` where the side follows its free row, else a cubic Hermite function; `β` and `ρ` are
    /// cubic with the ends' slopes, and `γ`, `δ`, `κ` quintic with the ends' slopes and second
    /// derivatives on a piece with a corner end or one a lean runs on through ([`carried`]), cubic
    /// elsewhere.
    pub(super) fn of(
        (lo, hi): (f64, f64),
        s: &EndValues,
        t: &EndValues,
        pull: Option<CurveFunction>,
        order: usize,
    ) -> Result<Self> {
        let alpha = match pull {
            Some(a) => a,
            None => hermite3(lo, hi, [s.alpha, s.alpha_slope], [t.alpha, t.alpha_slope])?,
        };
        let beta = hermite3(lo, hi, [s.beta, s.slopes[0]], [t.beta, t.slopes[0]])?;
        let rho = hermite3(lo, hi, [s.rho, s.slopes[1]], [t.rho, t.slopes[1]])?;
        let quintic = [s, t]
            .iter()
            .any(|e| e.corner.is_some() || e.left.is_some());
        let free = |x: [f64; 3], y: [f64; 3]| -> Result<CurveFunction> {
            if quintic {
                hermite5(lo, hi, x, y)
            } else {
                hermite3(lo, hi, [x[0], x[1]], [y[0], y[1]])
            }
        };
        let second = if order < 2 {
            None
        } else {
            Some([
                free(
                    [s.gamma, s.slopes[2], s.seconds[0]],
                    [t.gamma, t.slopes[2], t.seconds[0]],
                )?,
                free(
                    [s.delta, s.slopes[3], s.delta_second],
                    [t.delta, t.slopes[3], t.delta_second],
                )?,
                free(
                    [s.kappa, s.slopes[4], s.seconds[1]],
                    [t.kappa, t.slopes[4], t.seconds[1]],
                )?,
            ])
        };
        Ok(Self {
            first: [alpha, beta, rho],
            second,
        })
    }

    /// The functions' values, `γ, δ, κ` 0 where there are none.
    fn each(&self, value: impl Fn(&CurveFunction) -> Result<f64>) -> Result<Slopes> {
        let mut out = [0.0; 6];
        let all = self.first.iter().chain(self.second.iter().flatten());
        for (slot, f) in out.iter_mut().zip(all) {
            *slot = value(f)?;
        }
        Ok(out)
    }

    /// The values at the start or the end (`at_end`).
    pub(super) fn at_end(&self, at_end: bool) -> Result<Slopes> {
        self.each(|f| {
            let v = if at_end {
                f.values().last()
            } else {
                f.values().first()
            };
            v.copied().ok_or_else(|| invalid("an empty function"))
        })
    }

    /// The values and the slopes at `u` inside.
    pub(super) fn at(&self, u: f64) -> Result<(Slopes, Slopes)> {
        let d = |k: usize| {
            self.each(|f| {
                let d = f.derivs(u, Side::Right, 1)?;
                d.get(k)
                    .copied()
                    .ok_or_else(|| invalid("a function with no slope"))
            })
        };
        Ok((d(0)?, d(1)?))
    }
}

/// What is added to the row `T_m` (1 or 2) of a stretch beside its functions' part, each with its
/// size: its ends' fades, `extra` (the part over the stretch of the fades of the run it lies in,
/// [`run_fades`], or of a corner's reach), and what a lean carried through a cut left in `T_2`.
/// `places` are the side's ([`SidePlan::places`]), which the fades end on.
pub(super) fn fixed_rows(
    (lo, hi): (f64, f64),
    [s, t]: [&EndValues; 2],
    (fades, places): ([f64; 2], &[f64]),
    extra: Option<&(Curve, f64)>,
    m: usize,
) -> Result<Vec<(Curve, f64)>> {
    let [g0, g1] = fade_ends(lo, hi, fades, places);
    let mut out = vec![
        end_fade(lo, hi, g0, true, s, m)?,
        end_fade(lo, hi, g1, false, t, m)?,
    ];
    out.extend(extra.cloned());
    if m == 2 {
        for (end, uf, at_start) in [(s, hi, true), (t, lo, false)] {
            if let Some(r) = end.left {
                out.push((faded(lo, hi, uf, at_start, r)?, l4(r)));
            }
        }
    }
    Ok(out)
}

/// The rows `T_0..=T_order` of one piece from its functions `f`, and per row the rounding bound of
/// its computation (0 for `T_0`, which is the curve). `fixed` are the parts of `T_1` and `T_2` beside
/// them ([`fixed_rows`]). `pins` are the common values the two rows take at the start and the end: a
/// vertex's; `None` at a corner, whose values are read ([`super::corner`]).
pub(super) fn piece_rows(
    rows: &Rows,
    f: &Functions,
    fixed: [&[(Curve, f64)]; 2],
    pins: [Option<[CPoint; 2]>; 2],
    order: usize,
) -> Result<(Vec<Curve>, Vec<f64>)> {
    let mut out = vec![rows.e.clone()];
    let mut bounds = vec![0.0];
    if order == 0 {
        return Ok((out, bounds));
    }
    let nu = rows
        .nu
        .as_ref()
        .ok_or_else(|| invalid("an order above G0 needs the neighbour's field"))?;
    let [alpha, beta, rho] = &f.first;
    if !alpha.values().iter().all(|v| *v > 0.0) {
        return Err(invalid("the cross derivative does not leave the neighbour"));
    }
    let [start, end] = pins;
    let pin = |p: Option<[CPoint; 2]>, m: usize| p.and_then(|p| p.get(m).copied());
    let sizes = |list: &[(Curve, f64)]| list.iter().map(|(_, size)| size).sum::<f64>();
    let (a_nu, b_e1, r_e) = (fmul(alpha, nu)?, fmul(beta, &rows.e1)?, fmul(rho, &rows.e)?);
    let mut terms = vec![(-1.0, &a_nu), (1.0, &b_e1), (1.0, &r_e)];
    terms.extend(fixed[0].iter().map(|(c, _)| (1.0, c)));
    let t1 = combo(&terms)?;
    let m1 = fmax(alpha) * mag(nu)
        + fmax(beta) * mag(&rows.e1)
        + fmax(rho) * mag(&rows.e)
        + sizes(fixed[0]);
    bounds.push(row_bound(&t1, 2, m1));
    out.push(pinned(t1, pin(start, 0), pin(end, 0))?);
    if order < 2 {
        return Ok((out, bounds));
    }
    let need = |c: Option<&Curve>| -> Result<Curve> {
        c.cloned()
            .ok_or_else(|| invalid("G2 needs the neighbour's second derivatives"))
    };
    let (nuu, nus, e2) = (
        need(rows.nuu.as_ref())?,
        need(rows.nus.as_ref())?,
        need(rows.e2.as_ref())?,
    );
    let [gamma_f, delta, kappa] = f
        .second
        .as_ref()
        .ok_or_else(|| invalid("G2 needs the functions of its second row"))?;
    let products = [
        fmul(&ffmul(alpha, alpha)?, &nuu)?,
        fmul(&ffmul(alpha, beta)?, &nus)?,
        fmul(&ffmul(beta, beta)?, &e2)?,
        fmul(gamma_f, &rows.e1)?,
        fmul(delta, nu)?,
        fmul(kappa, &rows.e)?,
    ];
    let [aa, ab, bb, ge, dn, ke] = &products;
    let mut terms = vec![
        (1.0, aa),
        (-2.0, ab),
        (1.0, bb),
        (1.0, ge),
        (1.0, dn),
        (1.0, ke),
    ];
    terms.extend(fixed[1].iter().map(|(c, _)| (1.0, c)));
    let t2 = combo(&terms)?;
    let (a, b) = (fmax(alpha), fmax(beta));
    let m2 = a * a * mag(&nuu)
        + 2.0 * a * b * mag(&nus)
        + b * b * mag(&e2)
        + fmax(gamma_f) * mag(&rows.e1)
        + fmax(delta) * mag(nu)
        + fmax(kappa) * mag(&rows.e)
        + sizes(fixed[1]);
    bounds.push(row_bound(&t2, 3, m2));
    out.push(pinned(t2, pin(start, 1), pin(end, 1))?);
    Ok((out, bounds))
}

/// A derivative row with the joints it does not need taken out, within `bound`
/// ([`without_smooth_joints`]; module notes): a row whose weights are all 0 is a vector
/// spline, read as a polynomial curve; any other is kept as it is.
fn without_bookkeeping(row: Curve, bound: f64) -> Result<Curve> {
    if !row.cpts().iter().all(|p| p.w == 0.0) {
        return Ok(row);
    }
    let poly = map_pts(&row, |p| CPoint::new(p.x, p.y, p.z, NOW))?;
    let (reduced, _moved) = without_smooth_joints(&poly, bound)?;
    map_pts(&reduced, |p| CPoint::new(p.x, p.y, p.z, 0.0))
}

// ---- the side ----------------------------------------------------------------------------

/// The targets of one side ([`side_targets`], [`side_rows`]).
#[derive(Clone, Debug)]
pub struct SideTargets {
    /// One per piece, in the side's order.
    pub pieces: Vec<PieceTargets>,
    /// Whether a residual above its rounding bound was faded at a vertex inside the side: the
    /// two neighbours disagree there (a crease, a curvature jump at G2), so the order holds only
    /// outside the fade. The side's ends are not counted (module notes).
    pub faded: bool,
    /// At the side's start and end, where the adjacent side is attached too: what holds at the
    /// corner ([`super::corner::corner_solve`]).
    pub corners: [Option<CornerHold>; 2],
}

/// `α` at one place of a side and the length across the curve it multiplies, `|n| / |E'|`.
#[derive(Clone, Copy, Debug)]
pub(super) struct PullAt {
    pub(super) u: f64,
    pub(super) alpha: f64,
    across: f64,
    /// The part of the row's length its pull is: `cos ψ` of its lean ([`super::lean`]), 1 without one.
    pub(super) cos: f64,
}

impl PullAt {
    fn new(u: f64, alpha: f64, f: &Frame) -> Self {
        Self {
            u,
            alpha,
            across: f.nn.sqrt() / f.t.length(),
            cos: 1.0,
        }
    }

    /// The pull: the length square to the curve that the sheet leaves with.
    pub(super) fn pull(&self) -> f64 {
        self.alpha * self.across
    }

    /// The length of the row the pull is a part of.
    fn length(&self) -> f64 {
        self.pull() / self.cos
    }

    /// The slope of `α` here from the pull's slope `pull` and the slope `across` of the length it
    /// multiplies.
    fn slope(&self, pull: f64, across: f64) -> f64 {
        (pull - self.alpha * across) / self.across
    }
}

/// The slope along the side of the length across the curve that `α` multiplies, `|n| / |E'|`, at the
/// start or the end (`at_end`) of `rows`, from inside.
fn across_slope(rows: &Rows, at_end: bool) -> Result<f64> {
    let e = rows.end_and_second(at_end)?;
    let f = Frame::of(&e)?;
    // the slopes of `E'` and `N_u` in space, and of `n`
    let t = (xyz(e.e2) - f.t * (2.0 * e.e1.w) - f.p * e.e2.w) / f.w;
    let nu = (xyz(e.nus) - f.t * e.nu.w - f.p * e.nus.w - f.nu * e.e1.w) / f.w;
    let n = t.cross(f.nu) + f.t.cross(nu);
    let across = f.nn.sqrt() / f.t.length();
    Ok(across * (f.n.dot(n) / f.nn - f.t.dot(t) / f.t.length_squared()))
}

/// How far a reach's rows may stand out from the edge (module notes, A turn towards the sheet), at
/// places along it.
#[derive(Clone, Debug, Default)]
struct Room {
    at: Vec<RoomAt>,
}

/// The room at one place `u`, `far` along the edge.
#[derive(Clone, Copy, Debug)]
struct RoomAt {
    u: f64,
    far: f64,
    room: f64,
}

impl Room {
    /// How long the reach is along the edge.
    fn way(&self) -> f64 {
        match (self.at.first(), self.at.last()) {
            (Some(a), Some(b)) => (b.far - a.far).abs(),
            _ => 0.0,
        }
    }

    /// The room at `u` and its slope there, on the side before `u` or after it: linear between the
    /// places read, without end where the edge turns nowhere towards the sheet.
    fn read(&self, u: f64, before: bool) -> [f64; 2] {
        let next = self
            .at
            .partition_point(|p| if before { p.u < u } else { p.u <= u })
            .min(self.at.len().saturating_sub(1))
            .max(1);
        let (Some(a), Some(b)) = (self.at.get(next - 1), self.at.get(next)) else {
            return [f64::INFINITY, 0.0];
        };
        if !(a.room.is_finite() && b.room.is_finite() && b.u > a.u) {
            return [a.room.min(b.room), 0.0];
        }
        let t = ((u - a.u) / (b.u - a.u)).clamp(0.0, 1.0);
        [
            (1.0 - t) * a.room + t * b.room,
            (b.room - a.room) / (b.u - a.u),
        ]
    }

    /// The room with `room` given at the reach's start or end (`at_end`), and from there on at most
    /// that and the way along the edge (`most`), or at least that less the way.
    fn hold_at(&mut self, at_end: bool, room: f64, most: bool) {
        let end = if at_end {
            self.at.last()
        } else {
            self.at.first()
        };
        let Some(&RoomAt { far, .. }) = end else {
            return;
        };
        for p in &mut self.at {
            let way = (p.far - far).abs();
            p.room = if most {
                p.room.min(room + way)
            } else {
                p.room.max(room - way)
            };
        }
    }
}

/// The reach that runs from one meeting of two reaches to the next: how far its rows would stand out at
/// its start and end, and how long it is.
#[derive(Clone, Copy, Debug)]
struct Way {
    pulls: [f64; 2],
    far: f64,
}

/// Lowers the `parts` of their pulls the rows keep at the meetings, in order along the side, to the
/// largest that go together: the room at one end of a reach is at most the room at its other end and the
/// way between them (module notes, A turn towards the sheet). `ways` holds for each meeting the way to the
/// next, for the last the one to the first, where a reach runs there.
///
/// A part limits another along the ways between them. A walk there and back only adds to the limit, so
/// going once along the side each way finds every limit. A closed run may be walked round and round: that
/// takes `x` to `share x + add` each time, and where `share` is below 1 it comes down to
/// `add / (1 - share)`, which is taken at once.
fn settle(parts: &mut [f64], ways: &[Option<Way>]) {
    // `[share, add]` after one more way
    let on = |[share, add]: [f64; 2], far: f64, [from, to]: [f64; 2]| {
        [share * from / to, (add * from + far) / to]
    };
    if let Some(all) = ways.iter().copied().collect::<Option<Vec<Way>>>() {
        let forward = all.iter().fold([1.0, 0.0], |x, w| on(x, w.far, w.pulls));
        let back = all.iter().rev().fold([1.0, 0.0], |x, w| {
            let [start, end] = w.pulls;
            on(x, w.far, [end, start])
        });
        for [share, add] in [forward, back] {
            if let (true, Some(part)) = (share < 1.0, parts.first_mut()) {
                *part = part.min(add / (1.0 - share));
            }
        }
    }
    let count = parts.len();
    let mut limit = |from: usize, to: usize, far: f64, pulls: [f64; 2]| {
        if let Some(&x) = parts.get(from) {
            let [share, add] = on([x, 0.0], far, pulls);
            if let Some(part) = parts.get_mut(to) {
                *part = part.min(share + add);
            }
        }
    };
    // twice, so a closed run is gone round from every meeting
    let steps = || (0..count).chain(0..count).zip(ways.iter().chain(ways));
    let after = |k: usize| if k + 1 < count { k + 1 } else { 0 };
    for (k, way) in steps() {
        if let Some(w) = way {
            limit(k, after(k), w.far, w.pulls);
        }
    }
    for (k, way) in steps().collect::<Vec<_>>().into_iter().rev() {
        if let Some(w) = way {
            let [start, end] = w.pulls;
            limit(after(k), k, w.far, [end, start]);
        }
    }
}

/// A row that would stand `out` from the edge, kept within `room`: `out` itself up to `1 - EASE` of the
/// room, the room from `1 + EASE` of it on, and a parabola with the slopes of both between. With its
/// slopes by `out` and by `room`.
pub(super) fn eased(out: f64, room: f64) -> [f64; 3] {
    let over = out - (1.0 - EASE) * room;
    if !(over > 0.0) {
        return [out, 1.0, 0.0];
    }
    let part = over / (2.0 * EASE * room);
    if part >= 1.0 {
        return [room, 0.0, 1.0];
    }
    [
        out - 0.5 * part * over,
        1.0 - part,
        part * (1.0 - EASE) + EASE * part * part,
    ]
}

/// One slope from the slopes on the two sides of a place: 0 where they differ in sign, else their
/// harmonic mean (Fritsch and Butland, "A method for constructing local monotone piecewise cubic
/// interpolants", *SIAM J. Sci. Stat. Comput.* 5, 1984), at most twice the smaller, so a cubic
/// leaving with it stays between the values it joins.
fn between(a: f64, b: f64) -> f64 {
    if a * b > 0.0 {
        2.0 * a * b / (a + b)
    } else {
        0.0
    }
}

/// The cubic spline of the rows' length, the pull where they do not lean, over a reach from its values at the reach's ends and at the grid's
/// lines inside it, increasing, with the slopes `ends` at the ends (module notes, The pull between
/// vertices): knots at the lines, each inner coefficient the values' broken line at its Greville
/// abscissa, the second and the last but one the end's value carried along its slope. With no line
/// inside it is the cubic Hermite function.
fn length_through(known: &[PullAt], ends: [f64; 2], of: fn(&PullAt) -> f64) -> Result<Curve> {
    let (Some(a), Some(b)) = (known.first(), known.last()) else {
        return Err(invalid("a pull with no values"));
    };
    let (lo, hi) = (a.u, b.u);
    let inner = known.len().saturating_sub(2);
    let knots: Vec<f64> = std::iter::repeat_n(lo, 4)
        .chain(known.iter().skip(1).take(inner).map(|k| k.u))
        .chain(std::iter::repeat_n(hi, 4))
        .collect();
    let line = |x: f64| -> f64 {
        for w in known.windows(2) {
            if let [p, q] = w {
                if x <= q.u {
                    let t = (x - p.u) / (q.u - p.u);
                    return (1.0 - t) * of(p) + t * of(q);
                }
            }
        }
        of(b)
    };
    let count = inner + 4;
    let pts = (0..count)
        .map(|i| {
            let at = knots.iter().skip(i + 1).take(3).sum::<f64>() / 3.0;
            let value = if i == 0 {
                of(a)
            } else if i == 1 {
                of(a) + ends[0] * (at - lo)
            } else if i + 1 == count {
                of(b)
            } else if i + 2 == count {
                of(b) - ends[1] * (hi - at)
            } else {
                line(at)
            };
            CPoint::new(value, 0.0, 0.0, NOW)
        })
        .collect();
    Curve::new(pts, 3, knots)
}

/// The cubic spline of `α` over a reach (module notes, The length between the lines): through the
/// values `at` (`[u, α]`, increasing) with the slopes `ends`, a cell halved where it is off the values
/// `wanted` gives by more than [`OFF`] of them, down to cells of `least`. A new knot that lies beside
/// one of `places` goes on it. `wanted` gives `None` where the side has no tangent plane to read.
fn alpha_through(
    mut at: Vec<[f64; 2]>,
    ends: [f64; 2],
    least: f64,
    places: &[f64],
    wanted: &dyn Fn(f64) -> Result<Option<f64>>,
) -> Result<Curve> {
    let number = |x: f64| Vec3::new(x, 0.0, 0.0);
    let mut c = loop {
        let us: Vec<f64> = at.iter().map(|[u, _]| *u).collect();
        let values: Vec<Vec3> = at.iter().map(|[_, a]| number(*a)).collect();
        let (Some(&lo), Some(&hi)) = (us.first(), us.last()) else {
            return Err(invalid("a pull with no values"));
        };
        let knots: Vec<f64> = [lo; 3]
            .into_iter()
            .chain(us.iter().copied())
            .chain([hi; 3])
            .collect();
        let c = interp_knots_and_derivs(
            &values,
            &us,
            &KnotVector::from_slice(&knots)?,
            3,
            number(ends[0]),
            number(ends[1]),
        )?;
        let mut more = Vec::new();
        for (w, held) in us.windows(2).zip(c.cpts().windows(4)) {
            let &[a, b] = w else { continue };
            if !(b - a >= 2.0 * least) {
                continue;
            }
            let mut off = !held.iter().all(|p| p.x > 0.0);
            for j in 1..CELL_READS {
                if off {
                    break;
                }
                let u = a + (b - a) * j as f64 / CELL_READS as f64;
                if let Some(x) = wanted(u)? {
                    off = !((pull_at(&c, u)?[0] - x).abs() <= OFF * x);
                }
            }
            if off {
                let mid = 0.5 * (a + b);
                let mid = places
                    .iter()
                    .copied()
                    .filter(|p| (p - mid).abs() <= SETTLE * (b - a))
                    .min_by(|p, q| (p - mid).abs().total_cmp(&(q - mid).abs()))
                    .unwrap_or(mid);
                if let Some(x) = wanted(mid)? {
                    more.push([mid, x]);
                }
            }
        }
        if more.is_empty() {
            break c;
        }
        at.extend(more);
        at.sort_by(|p, q| p[0].total_cmp(&q[0]));
    };
    // a cell at its least may still have a coefficient that is not positive: it takes the wanted value
    // at its Greville abscissa, which is positive
    let sites: Vec<f64> = c
        .knots()
        .windows(3)
        .skip(1)
        .map(|w| w.iter().sum::<f64>() / 3.0)
        .collect();
    for (p, u) in c.cpts_mut().iter_mut().zip(sites) {
        if !(p.x > 0.0) {
            if let Some(x) = wanted(u)? {
                p.x = x;
            }
        }
    }
    Ok(c)
}

/// The value and slope at `u` of a spline of [`length_through`] or [`alpha_through`].
fn pull_at(c: &Curve, u: f64) -> Result<[f64; 2]> {
    pull_from(c, u, Side::Right)
}

/// [`pull_at`], from the `side` of `u`.
pub(super) fn pull_from(c: &Curve, u: f64, side: Side) -> Result<[f64; 2]> {
    let d = c.derivs(u, side, 1)?;
    match d.as_slice() {
        [v, s, ..] => Ok([v.x, s.x]),
        _ => Err(invalid("a pull with no slope")),
    }
}

/// The values at the side's start or end (`at_end`), a corner not solved yet, as at a free end;
/// `None` where they cannot be had.
fn corner_as_free(plan: &SidePlan, at_end: bool) -> Result<Option<EndValues>> {
    let (index, k) = if at_end {
        (plan.rows.len().saturating_sub(1), 1)
    } else {
        (0, 0)
    };
    let e = plan
        .rows
        .get(index)
        .ok_or_else(|| invalid("a stretch without its rows"))?
        .end(at_end)?;
    let order = plan.stretch_order(index)?;
    let vertex = Vertex {
        d_free: plan.free.get(k).copied().unwrap_or(Vec3::ZERO),
        fade: 1.0,
        bisect: None,
    };
    let ends = if at_end {
        [Some(&e), None]
    } else {
        [None, Some(&e)]
    };
    Ok(solve_meeting(ends, &vertex, [order, order], false)
        .ok()
        .and_then(|[l, r]| if at_end { l } else { r }))
}

/// The value, first and second derivative at `y` of the Bézier function on `[0, h]` with the
/// Bernstein coefficients `b` (de Casteljau).
fn bezier_at(b: &[f64], h: f64, y: f64) -> [f64; 3] {
    let t = y / h;
    let step = |c: &[f64], f: &dyn Fn(f64, f64) -> f64| -> Vec<f64> {
        c.windows(2)
            .map(|w| if let [p, q] = w { f(*p, *q) } else { 0.0 })
            .collect()
    };
    let at = |c: &[f64]| -> f64 {
        let mut c = c.to_vec();
        while c.len() > 1 {
            c = step(&c, &|p, q| (1.0 - t) * p + t * q);
        }
        c.first().copied().unwrap_or(0.0)
    };
    let hodograph = |c: &[f64]| {
        let k = c.len().saturating_sub(1) as f64 / h;
        step(c, &|p, q| k * (q - p))
    };
    let d = hodograph(b);
    [at(b), at(&d), at(&hodograph(&d))]
}

/// Where a corner's values run out into its side (module notes, A lean runs on through the cuts): its
/// stretches from the corner on, joined at the cuts a run passes, as far as the first break that is
/// none (the corner face's end, a vertex). One stretch where the side has no such cut there, and on a
/// side that does not follow its free row.
#[derive(Clone, Debug)]
pub(super) struct Reach {
    at_end: bool,
    /// The stretches, the corner's own first.
    stretches: Vec<usize>,
    /// Its interval of the side's parameter.
    lo: f64,
    hi: f64,
    /// The values at its far end, measured into it.
    far: EndValues,
    /// `α` on each of its stretches where the pull keeps its length through it
    /// ([`Reach::keep_length`]); empty where `α` is its cubic Hermite function.
    alpha: Vec<Curve>,
}

/// One stretch of a corner's reach: its values at its start and end, and its part of the corner's
/// fades of `T_1` and `T_2`, with their sizes.
pub(super) struct ReachPart {
    pub(super) s: EndValues,
    pub(super) t: EndValues,
    pub(super) fades: [(Curve, f64); 2],
}

impl Reach {
    /// The reach of the corner at the start or the end (`at_end`) of `plan`.
    pub(super) fn of(plan: &SidePlan, at_end: bool) -> Result<Self> {
        let missing = || invalid("a corner stretch without its rows");
        let count = plan.rows.len();
        let flag = |list: &[bool], k: usize| list.get(k).copied().unwrap_or(false);
        // the stretches in their order from the corner, and the vertex each starts at
        let from_corner = |j: usize| if at_end { count - 1 - j } else { j };
        let vertex = |j: usize| if at_end { count - j } else { j };
        let passed = (1..count)
            .take_while(|&j| {
                let k = vertex(j);
                !plan.pulls.is_empty() && flag(&plan.cuts, k) && flag(&plan.joined, k)
            })
            .count();
        // two corners never share a stretch
        let both = passed + 1 == count && flag(&plan.corners, usize::from(!at_end));
        let len = if both { 1 } else { passed + 1 };
        let stretches: Vec<usize> = (0..len.min(count)).map(from_corner).collect();
        let (Some(&first), Some(&last)) = (stretches.first(), stretches.last()) else {
            return Err(missing());
        };
        let a = plan.rows.get(first).ok_or_else(missing)?.bounds();
        let b = plan.rows.get(last).ok_or_else(missing)?.bounds();
        let far = if at_end { &plan.starts } else { &plan.ends };
        Ok(Self {
            at_end,
            stretches,
            lo: a.0.min(b.0),
            hi: a.1.max(b.1),
            far: far.get(last).copied().ok_or_else(missing)?,
            alpha: Vec::new(),
        })
    }

    /// Runs the pull's length, and not `α`, from the corner's value in `near` to the far end's, where a
    /// cubic Hermite `α` would be off it (module notes, The length beside a corner), blended in over the
    /// next part it is off, and gives `near` the slope of `α` that goes with it. `corner` is the corner
    /// stretch's rows, as [`Reach::parts`] takes them. On a side that does not follow its free row nothing
    /// changes.
    pub(super) fn keep_length(
        &mut self,
        plan: &SidePlan,
        corner: &Rows,
        near: &mut EndValues,
    ) -> Result<()> {
        if plan.pulls.is_empty() || plan.stand == Stand::Plain {
            return Ok(());
        }
        let missing = || invalid("a stretch without its rows");
        let mut rows = vec![corner];
        for &i in self.stretches.iter().skip(1) {
            rows.push(plan.rows.get(i).ok_or_else(missing)?);
        }
        let last = *rows.last().ok_or_else(missing)?;
        let (h, at_end) = (self.length(), self.at_end);
        // the pull and the slope of the length it multiplies at an end, measured into the reach
        let end = |rows: &Rows, at_end: bool, alpha: f64| -> Result<(PullAt, f64)> {
            let (lo, hi) = rows.bounds();
            let f = Frame::of(&rows.end(at_end)?)?;
            let slope = across_slope(rows, at_end)?;
            Ok((
                PullAt::new(if at_end { hi } else { lo }, alpha, &f),
                if at_end { -slope } else { slope },
            ))
        };
        let (a, sa) = end(corner, at_end, near.alpha)?;
        let (b, sb) = end(last, !at_end, self.far.alpha)?;
        let into = self.far.alpha_slope * b.across + b.alpha * sb;
        let pull = [
            a.pull(),
            a.pull(),
            (b.pull() + h * into / 3.0).max(0.0),
            b.pull(),
        ];
        let from_corner = |u: f64| if at_end { self.hi - u } else { u - self.lo };
        let wanted = |u: f64| -> Result<Option<f64>> {
            let held = rows.iter().find(|r| {
                let (lo, hi) = r.bounds();
                lo <= u && u <= hi
            });
            let Ok(f) = Frame::of(&held.ok_or_else(missing)?.at(u, false)?) else {
                return Ok(None);
            };
            let across = PullAt::new(u, 0.0, &f).across;
            Ok(Some(bezier_at(&pull, h, from_corner(u))[0] / across))
        };
        let far = [self.far.alpha, self.far.alpha_slope];
        let plain = [near.alpha, near.alpha, far[0] + h * far[1] / 3.0, far[0]];
        // how far off the Hermite function is, in parts of what it may be
        let mut off = 0.0_f64;
        for j in 1..CELL_READS {
            let u = self.lo + h * j as f64 / CELL_READS as f64;
            if let Some(x) = wanted(u)? {
                off = off.max((bezier_at(&plain, h, from_corner(u))[0] - x).abs() / (OFF * x));
            }
        }
        if off <= 1.0 {
            return Ok(());
        }
        // the spline comes in over the next part, so a dragged sheet does not jump
        let part = (off - 1.0).min(1.0);
        let part = part * part * (3.0 - 2.0 * part);
        let slope = a.slope(0.0, sa);
        // along the side, no longer from the corner
        let sign = if at_end { -1.0 } else { 1.0 };
        // place, `α` and its slope at a cut, read on the stretch `rows`
        let at_cut = |rows: &Rows, at_end: bool| -> Result<[f64; 3]> {
            let (lo, hi) = rows.bounds();
            let u = if at_end { hi } else { lo };
            let across = PullAt::new(u, 0.0, &Frame::of(&rows.end(at_end)?)?).across;
            let [p, by, _] = bezier_at(&pull, h, from_corner(u));
            let k = PullAt {
                u,
                alpha: p / across,
                across,
                cos: 1.0,
            };
            Ok([u, k.alpha, k.slope(sign * by, across_slope(rows, at_end)?)])
        };
        let least = SETTLE * SETTLE * h;
        let mut alpha = Vec::new();
        for (j, r) in rows.iter().enumerate() {
            let (lo, hi) = r.bounds();
            let (from, to) = if at_end { (hi, lo) } else { (lo, hi) };
            let from = if j == 0 {
                [from, near.alpha, sign * slope]
            } else {
                at_cut(r, at_end)?
            };
            let to = if j + 1 == rows.len() {
                [to, far[0], -sign * far[1]]
            } else {
                at_cut(r, !at_end)?
            };
            let [[u0, a0, s0], [u1, a1, s1]] = if at_end { [to, from] } else { [from, to] };
            let at = vec![[u0, a0], [u1, a1]];
            let c = alpha_through(at, [s0, s1], least, &plan.places, &wanted)?;
            alpha.push(if part < 1.0 {
                // at weight 1, as the spline's: `pull_at` reads the sum at a cut
                let mut held: Vec<CPoint> = plain
                    .iter()
                    .map(|&x| CPoint::new(x, 0.0, 0.0, 1.0))
                    .collect();
                if at_end {
                    held.reverse();
                }
                let (a, b) = (self.lo, self.hi);
                let mut held = Curve::new(held, 3, vec![a, a, a, a, b, b, b, b])?;
                if (lo, hi) != (a, b) {
                    held = held.extract_seg(lo, hi)?;
                }
                combo(&[(part, &c), (1.0 - part, &held)])?
            } else {
                c
            });
        }
        self.alpha = alpha;
        near.alpha_slope = part * slope;
        Ok(())
    }

    /// `α` on the part `[lo, hi]` of the reach between the values `s` and `t` ([`Reach::keep_length`]):
    /// the reach's own, and the cubic Hermite function of what `s` and `t` have beside it (a lean carried
    /// through a cut turns `α'` there). `None` where it is the cubic Hermite function of `s` and `t`.
    pub(super) fn alpha_on(
        &self,
        (lo, hi): (f64, f64),
        s: &EndValues,
        t: &EndValues,
    ) -> Result<Option<CurveFunction>> {
        if self.alpha.is_empty() {
            return Ok(None);
        }
        let own = self.alpha.iter().find(|c| (lo, hi) == c.param_bounds());
        let c = own.ok_or_else(|| invalid("a stretch without its pull"))?;
        let c = if self.passes() {
            let d = deriv(c)?;
            let beside = |e: &EndValues, at_end: bool| -> Result<[f64; 2]> {
                let slope = last_or_first(&d, at_end)?.x;
                Ok([
                    e.alpha - last_or_first(c, at_end)?.x,
                    e.alpha_slope - if at_end { -slope } else { slope },
                ])
            };
            let beside = hermite3(lo, hi, beside(s, false)?, beside(t, true)?)?;
            let points = beside
                .values()
                .iter()
                .map(|&x| CPoint::new(x, 0.0, 0.0, 0.0))
                .collect();
            let beside = Curve::new(points, beside.degree(), beside.knots().to_vec())?;
            combo(&[(1.0, c), (1.0, &beside)])?
        } else {
            c.clone()
        };
        let values = c.cpts().iter().map(|p| p.x).collect();
        CurveFunction::new(values, c.degree(), c.knots().to_vec()).map(Some)
    }

    pub(super) fn length(&self) -> f64 {
        self.hi - self.lo
    }

    /// Whether stretch `i` is one of its.
    fn holds(&self, i: usize) -> bool {
        self.stretches.contains(&i)
    }

    /// Whether it passes a cut.
    pub(super) fn passes(&self) -> bool {
        self.stretches.len() > 1
    }

    /// The values at `x` inside the reach, their slopes measured away from the corner: `α, β, ρ` one
    /// cubic and `γ, δ, κ` one quintic Hermite function each over the reach, from the corner's values
    /// `near` to the far end's ([`piece_rows`]' functions, were the reach one stretch).
    fn at(&self, near: &EndValues, x: f64) -> EndValues {
        let (h, far) = (self.length(), &self.far);
        let y = if self.at_end {
            self.hi - x
        } else {
            x - self.lo
        };
        let cubic = |[v0, s0]: [f64; 2], [v1, s1]: [f64; 2]| {
            bezier_at(&[v0, v0 + h * s0 / 3.0, v1 + h * s1 / 3.0, v1], h, y)
        };
        let quintic = |a: [f64; 3], b: [f64; 3]| bezier_at(&quintic_coefficients(h, a, b), h, y);
        let [al, al1, _] = cubic([near.alpha, near.alpha_slope], [far.alpha, far.alpha_slope]);
        // measured from the corner; at a cut, on the side the corner is on
        let own = self.alpha.iter().find(|c| {
            let (lo, hi) = c.param_bounds();
            if self.at_end {
                x >= lo
            } else {
                x <= hi
            }
        });
        let own = own.and_then(|c| pull_from(c, x, reading(!self.at_end)).ok());
        let [al, al1] = own.map_or([al, al1], |[v, s]| [v, if self.at_end { -s } else { s }]);
        let [be, be1, _] = cubic([near.beta, near.slopes[0]], [far.beta, far.slopes[0]]);
        let [rh, rh1, _] = cubic([near.rho, near.slopes[1]], [far.rho, far.slopes[1]]);
        let [ga, ga1, ga2] = quintic(
            [near.gamma, near.slopes[2], near.seconds[0]],
            [far.gamma, far.slopes[2], far.seconds[0]],
        );
        let [de, de1, de2] = quintic(
            [near.delta, near.slopes[3], near.delta_second],
            [far.delta, far.slopes[3], far.delta_second],
        );
        let [ka, ka1, ka2] = quintic(
            [near.kappa, near.slopes[4], near.seconds[1]],
            [far.kappa, far.slopes[4], far.seconds[1]],
        );
        EndValues {
            alpha: al,
            alpha_slope: al1,
            beta: be,
            rho: rh,
            gamma: ga,
            delta: de,
            kappa: ka,
            slopes: [be1, rh1, ga1, de1, ka1],
            seconds: [ga2, ka2],
            delta_second: de2,
            ..EndValues::default()
        }
    }

    /// The reach's first `take` stretches with the corner's values `near`, each with its index, the
    /// corner's own first. `corner` is that stretch's rows, its curve ending on the corner point.
    pub(super) fn parts(
        &self,
        plan: &SidePlan,
        corner: &Rows,
        near: &EndValues,
        take: usize,
    ) -> Result<Vec<(usize, ReachPart)>> {
        let missing = || invalid("a stretch without its rows");
        let held = near.corner.unwrap_or([[CPoint::ZERO; 3]; 3]);
        let h = self.length();
        // the corner's fades over the whole reach
        let whole = |m: usize| -> Result<(Curve, f64)> {
            let r = held.get(m).copied().unwrap_or([CPoint::ZERO; 3]);
            let size = l4(r[0]) + 2.0 * h / 5.0 * l4(r[1]) + h * h / 20.0 * l4(r[2]);
            Ok((corner_fade(self.lo, self.hi, !self.at_end, r)?, size))
        };
        let whole = [whole(1)?, whole(2)?];
        let mut out: Vec<(usize, ReachPart)> = Vec::new();
        // the stretch before's values at the cut between
        let mut before: Option<(End, EndValues)> = None;
        for (j, &i) in self.stretches.iter().enumerate().take(take) {
            let rows = if j == 0 {
                corner
            } else {
                plan.rows.get(i).ok_or_else(missing)?
            };
            let (lo, hi) = rows.bounds();
            let (from, to) = if self.at_end { (hi, lo) } else { (lo, hi) };
            let part = |(c, size): &(Curve, f64)| -> Result<(Curve, f64)> {
                Ok((c.extract_seg(lo, hi)?, *size))
            };
            let fades = [part(&whole[0])?, part(&whole[1])?];
            // the columns at the cuts hold the fades too
            let with_fades = |mut v: EndValues, at_end: bool| -> Result<EndValues> {
                v.c1 = lin4(1.0, v.c1, 1.0, last_or_first(&fades[0].0, at_end)?);
                v.c2 = lin4(1.0, v.c2, 1.0, last_or_first(&fades[1].0, at_end)?);
                Ok(v)
            };
            let start = match &before {
                None => EndValues {
                    corner: Some([[CPoint::ZERO; 3]; 3]),
                    ..*near
                },
                Some(l) => {
                    let e = rows.end_and_second(self.at_end)?;
                    let v = carried(
                        l,
                        &e,
                        &self.at(near, from),
                        plan.stretch_order(i)?,
                        self.at_end,
                    )?;
                    with_fades(v, self.at_end)?
                }
            };
            let far = if j + 1 == self.stretches.len() {
                before = None;
                self.far
            } else {
                let e = rows.end_and_second(!self.at_end)?;
                let v = common(&e, &self.at(near, to));
                before = Some((e, v));
                let turned = EndValues {
                    alpha_slope: -v.alpha_slope,
                    slopes: v.slopes.map(|s| -s),
                    ..v
                };
                with_fades(turned, !self.at_end)?
            };
            let (s, t) = if self.at_end {
                (far, start)
            } else {
                (start, far)
            };
            out.push((i, ReachPart { s, t, fades }));
        }
        Ok(out)
    }
}

/// `v` with the values `c1` and `c2` its functions give at `e`.
fn common(e: &End, v: &EndValues) -> EndValues {
    EndValues {
        c1: span(e, -v.alpha, v.beta, v.rho),
        c2: lin4(
            1.0,
            base2(e, v.alpha, v.beta),
            1.0,
            span(e, v.delta, v.gamma, v.kappa),
        ),
        ..*v
    }
}

/// The last (`at_end`) or first control point of `c`.
fn last_or_first(c: &Curve, at_end: bool) -> Result<CPoint> {
    let p = if at_end {
        c.cpts().last()
    } else {
        c.cpts().first()
    };
    p.copied()
        .ok_or_else(|| invalid("an empty control polygon"))
}

/// The values beyond a cut that a lean runs on through (module notes, A lean runs on through the
/// cuts), so that `T_1`, its slope and `T_2` are one there: `l` the end of the stretch the lean comes
/// from with its values there, `e` the end of the stretch it runs on into (both with the curve's
/// second derivative), `v` the lean's functions there. Slopes are measured into the stretch beyond,
/// which the cut ends (`at_end`) or starts.
fn carried(
    (l, u): &(End, EndValues),
    e: &End,
    v: &EndValues,
    order: usize,
    at_end: bool,
) -> Result<EndValues> {
    let (fl, f) = (Frame::of(l)?, Frame::of(e)?);
    let sign = if at_end { -1.0 } else { 1.0 };
    let (a, beta, rho) = f.decompose(e, u.c1);
    // `T_1'` jumps by `-α N_us + β E''` alone; where the map to the side changes, the
    // curve's speed in its own parameter does too, and the slope is one along the curve
    let speed = f.t.dot(fl.t) / fl.t.length_squared();
    let bends = |e: &End, alpha: f64, beta: f64| lin4(-alpha, e.nus, beta, e.e2);
    let jump = lin4(speed, bends(l, u.alpha, u.beta), -1.0, bends(e, -a, beta));
    let (da, db, dr) = f.decompose(e, jump);
    let mut x = EndValues {
        alpha: -a,
        beta,
        rho,
        alpha_slope: v.alpha_slope - sign * da,
        slopes: [
            v.slopes[0] + sign * db,
            v.slopes[1] + sign * dr,
            v.slopes[2],
            v.slopes[3],
            v.slopes[4],
        ],
        c1: u.c1,
        seconds: v.seconds,
        delta_second: v.delta_second,
        left: Some(CPoint::ZERO),
        ..EndValues::default()
    };
    if order < 2 {
        return Ok(x);
    }
    let base = base2(e, x.alpha, x.beta);
    let delta4 = lin4(1.0, u.c2, -1.0, base);
    let (a, g, k) = f.decompose(e, delta4);
    let left = lin4(1.0, delta4, -1.0, span(e, a, g, k));
    let sizes = |e: &End, alpha: f64, beta: f64| {
        alpha * alpha * l4(e.nuu) + 2.0 * (alpha * beta).abs() * l4(e.nus) + beta * beta * l4(e.e2)
    };
    let bound = f.residual_bound(e, delta4, [a, g, k], RESIDUAL2_OPS)
        + gamma(RESIDUAL2_OPS) * (l4(u.c2) + sizes(l, u.alpha, u.beta) + sizes(e, x.alpha, x.beta));
    (x.delta, x.gamma, x.kappa) = (a, g, k);
    x.c2 = u.c2;
    x.left = Some(left);
    x.faded = l4(left) > bound;
    Ok(x)
}

/// How the rows of a side stand beside a free end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stand {
    /// They lean with the cage ([`super::lean`]).
    Leaning,
    /// Square to the edge ([`SidePlan::stand_square`]).
    Square,
    /// Square to the edge, on a plain side ([`SidePlan::stay_plain`]).
    Plain,
}

/// One side worked up to its vertex values ([`side_plan`]): its pieces cut into stretches where
/// their targets would jump, each stretch's rows on the side's parameter (scaled so the weights
/// agree where they meet) and its end values at every vertex that is not a corner. The corners'
/// values come from [`super::corner::corner_solve`], and [`side_rows`] builds the rows.
#[derive(Clone, Debug)]
pub struct SidePlan {
    /// The side's highest order.
    pub(super) order: usize,
    /// Per input piece, its order (all the side's on a side of one order).
    pub(super) orders: Vec<usize>,
    /// Per stretch: its rows, its values at its start and end, and its fade lengths there.
    pub(super) rows: Vec<Rows>,
    pub(super) starts: Vec<EndValues>,
    pub(super) ends: Vec<EndValues>,
    pub(super) fades: Vec<[f64; 2]>,
    /// The places on the side a fade ends on where it ends beside one ([`fade_ends`]): the lines
    /// of the sheet's grid, the stretches' ends and their rows' knots, increasing, each once.
    pub(super) places: Vec<f64>,
    /// The input piece each stretch belongs to.
    pub(super) owner: Vec<usize>,
    /// Per vertex (stretch `i` runs from vertex `i` to `i + 1`): whether it is a break that is not
    /// a vertex ([`breaks_through`]), which the side's runs pass (module notes).
    pub(super) through: Vec<bool>,
    /// Per input piece: its interval of the side's parameter and how its field was built.
    pub(super) originals: Vec<([f64; 2], FieldKind)>,
    /// The free row's vector at the side's start and end.
    pub(super) free: [Vec3; 2],
    /// Whether the start and end are corners solved by `corner_solve`.
    pub(super) corners: [bool; 2],
    /// Whether a real fade happened at a vertex inside the side.
    pub(super) faded: bool,
    /// Per vertex, whether the side's runs pass it: a break that is not a vertex, and where the side
    /// follows its free row a cut whose two sides are one field (module notes, Cuts).
    pub(super) joined: Vec<bool>,
    /// Per vertex, whether it is a cut inside a piece ([`stretches`]).
    pub(super) cuts: Vec<bool>,
    /// Where the side follows its free row ([`SidePlan::follow`]): each reach of stretches
    /// `first..end` with its one `α`. Empty where only the vertices are read.
    pub(super) pulls: Vec<(usize, usize, Curve)>,
    /// Per stretch, what the free row's lean beside a free end adds to its functions ([`super::lean`]).
    pub(super) leans: Vec<Option<Lean>>,
    /// Per input piece, whether its neighbour is one analytic surface ([`CrossField::analytic`]).
    pub(super) analytic: Vec<bool>,
    /// For a closed run ([`super::loops::closed_side_plan`]), `K`: the last stretch's homogeneous
    /// rows at the anchor are `K` times the first stretch's (module notes of [`super::loops`]).
    /// `None` for an open side.
    pub(super) wrap: Option<f64>,
    /// Whether rows are shortened where the edge turns towards the sheet ([`SidePlan::keep_lengths`]).
    shortens: bool,
    /// How its rows stand beside a free end.
    stand: Stand,
    /// The first knot span across the strip, in the parameter `T_1` is a derivative by
    /// ([`SidePlan::set_depth`]).
    pub(super) depth: f64,
}

impl SidePlan {
    /// Says where the first knot spans across the strips along the side start and end, in the
    /// parameter the free row's vector is a derivative by; the deepest counts (1 where none is said).
    /// How sharply a row may turn at a joint of the edge follows from it ([`super::slopes`]). A thin
    /// band's own span is thinner, and is not said: a band changes no target.
    pub fn set_depth(&mut self, spans: &[[f64; 2]]) {
        let deepest = spans.iter().fold(0.0_f64, |d, [a, b]| d.max((b - a).abs()));
        if deepest > 0.0 {
            self.depth = deepest;
        }
    }

    /// The side's order: its highest, where its pieces' differ.
    #[must_use]
    pub fn order(&self) -> usize {
        self.order
    }

    /// Per input piece, its order (per-edge orders).
    #[must_use]
    pub fn orders(&self) -> &[usize] {
        &self.orders
    }

    /// The order of stretch `i`: its input piece's.
    ///
    /// # Errors
    /// `InvalidInput` for a stretch the plan does not have.
    pub(super) fn stretch_order(&self, i: usize) -> Result<usize> {
        self.owner
            .get(i)
            .and_then(|&o| self.orders.get(o))
            .copied()
            .ok_or_else(|| invalid("a stretch without its piece's order"))
    }

    /// At how many of the places read the free row points back over the neighbour, and how many were
    /// read (module notes, A free row that points back): the lines of the grid (`lines`,
    /// increasing) inside a stretch of an order above G0, and the breaks that are no vertices.
    /// `row` gives the free row's own point at a place, not its vector from the sheet's side, which
    /// a side not fitted to its edge yet has elsewhere; one it cannot give is not counted.
    ///
    /// # Errors
    /// `InvalidInput` for a stretch without its rows, or one whose curve and cross direction are
    /// parallel at such a place.
    pub fn turned_back(
        &self,
        lines: &[f64],
        row: &mut dyn FnMut(f64) -> Option<Vec3>,
    ) -> Result<[usize; 2]> {
        let (mut back, mut read) = (0, 0);
        for (i, rows) in self.rows.iter().enumerate() {
            if self.stretch_order(i)? == 0 {
                continue;
            }
            let (lo, hi) = rows.bounds();
            let start = self.through.get(i).copied().unwrap_or(false).then_some(lo);
            let inside = lines.iter().copied().filter(|&u| lo < u && u < hi);
            for u in start.into_iter().chain(inside) {
                let Some(p) = row(u) else { continue };
                let f = Frame::of(&rows.at(u, false)?)?;
                read += 1;
                let size = l1(p) + l1(f.p);
                if (p - f.p).dot(f.leave()) < -(gamma(D3_OPS) * size * l1(f.t) * l1(f.n)) {
                    back += 1;
                }
            }
        }
        Ok([back, read])
    }

    /// The plan with its pull following the free row all along the side (module notes, The pull
    /// between vertices): `row` gives the vector of an order's free row at a place of the side, asked at
    /// `lines`, the lines of the sheet's grid (increasing), and at the cuts. The vertices keep their
    /// values, but the rows beside a free end lean with the free row ([`super::lean`]), and all are
    /// shortened where the edge turns towards the sheet more tightly than its row allows. Called before the
    /// corners are solved: a corner's stretch keeps its own `α`, which meets the rest at its far end.
    ///
    /// A row along the curve at one of those places is not read there. Refused: `row`'s errors.
    pub fn follow(
        &mut self,
        lines: &[f64],
        row: &mut dyn FnMut(f64, usize) -> Result<Vec3>,
    ) -> Result<()> {
        let count = self.rows.len();
        let missing = || invalid("a stretch without its rows");
        let row = RefCell::new(row);
        let read = |u: f64, order: usize| -> Result<Vec3> { (row.borrow_mut())(u, order) };
        let which = RowOrders::of(self)?;
        let row = |u: f64| read(u, which.at(u));
        let leaning = |u: f64| which.leaning(u, &read);
        // the reaches: stretches of an order above G0 joined at breaks and at cuts whose two sides
        // are one field
        let mut reaches = Vec::new();
        let mut first = 0;
        for k in 1..=count {
            let joined = k < count
                && (self.through.get(k).copied().unwrap_or(false)
                    || (self.cuts.get(k).copied().unwrap_or(false) && self.one_field(k)?));
            if !joined {
                if self.stretch_order(first)? > 0 {
                    reaches.push((first, k));
                }
                first = k;
            }
        }
        // the side's free ends square to the edge; their lean is added to the rows' below
        for &(first, end) in &reaches {
            let cut = ((first + 1)..end).any(|k| self.cuts.get(k).copied().unwrap_or(false));
            if self.wrap.is_some() || (self.stand != Stand::Leaning && !cut) {
                continue;
            }
            let [corner_start, corner_end] = self.corners;
            if first == 0 && !corner_start {
                self.square_end(false)?;
            }
            if end == count && !corner_end {
                self.square_end(true)?;
            }
        }
        // a cut that ends a reach is a vertex whose free row is the row's own there
        for k in 1..count {
            let ends_reach = reaches.iter().any(|&(a, _)| a == k);
            if !(self.cuts.get(k).copied().unwrap_or(false) && ends_reach) {
                continue;
            }
            let at = self.rows.get(k).ok_or_else(missing)?.bounds().0;
            let d = row(at)?;
            self.set_cut(k, |f| f.turned(d), [0.0; 2])?;
        }
        // per reach, its places: the ends and the lines inside, each with `α` and the length across
        // the curve that `α` multiplies
        let mut known: Vec<Vec<PullAt>> = Vec::new();
        for &(first, end) in &reaches {
            let last = end - 1;
            let lo = self.rows.get(first).ok_or_else(missing)?.bounds().0;
            let hi = self.rows.get(last).ok_or_else(missing)?.bounds().1;
            let own = |at_end: bool| -> Result<PullAt> {
                let (corner, k, values) = if at_end {
                    (end == count && self.corners[1], last, &self.ends)
                } else {
                    (first == 0 && self.corners[0], first, &self.starts)
                };
                let free = if corner {
                    corner_as_free(self, at_end)?
                } else {
                    None
                };
                let held = values.get(k).ok_or_else(missing)?;
                let frame = Frame::of(&self.rows.get(k).ok_or_else(missing)?.end(at_end)?)?;
                let u = if at_end { hi } else { lo };
                let alpha = free.map_or(held.alpha, |v| v.alpha);
                Ok(PullAt::new(u, alpha, &frame))
            };
            let mut places = vec![own(false)?];
            for &u in lines.iter().filter(|&&u| lo < u && u < hi) {
                let k = (first..end)
                    .find(|&k| self.rows.get(k).is_some_and(|r| u <= r.bounds().1))
                    .ok_or_else(missing)?;
                let d = row(u)?;
                // a row along the edge has no pull to read, nor has a place with no tangent plane
                let Ok(f) = Frame::of(&self.rows.get(k).ok_or_else(missing)?.at(u, false)?) else {
                    continue;
                };
                if let Some(t) = f.turned(d) {
                    places.push(PullAt::new(u, -f.split(t).0, &f));
                }
            }
            places.push(own(true)?);
            known.push(places);
        }
        // what the rows lean, for each step square to the edge
        let shares = if self.stand == Stand::Leaning {
            self.shares(&reaches)?
        } else {
            vec![lean::Share::default(); reaches.len()]
        };
        let longest = self.free.iter().map(|d| d.length()).fold(0.0, f64::max);
        let lean = |i: usize, u: f64, f: &Frame| -> Result<f64> {
            match shares.get(i).map_or([0.0; 2], |s| [s.at(u), s.own_at(u)]) {
                [0.0, 0.0] => Ok(0.0),
                parts => Ok(lean_of(f, leaning(u)?, longest, parts)),
            }
        };
        if self.stand != Stand::Plain {
            self.lean_lengths(&reaches, &mut known, &shares, &leaning, &lean)?;
        }
        // the slope of the pull where two reaches meet smoothly, one for both
        let mut slopes = vec![[0.0; 2]; reaches.len()];
        for i in 0..reaches.len() {
            let next = if i + 1 < reaches.len() { i + 1 } else { 0 };
            let (Some(&(_, end)), Some(&(first, _))) = (reaches.get(i), reaches.get(next)) else {
                continue;
            };
            let wraps = self.wrap.is_some() && end == count && first == 0;
            if end != first && !wraps {
                continue;
            }
            let (Some(before), Some(after)) = (self.rows.get(end - 1), self.rows.get(first)) else {
                continue;
            };
            let frames = [
                Some(Frame::of(&before.end(true)?)?),
                Some(Frame::of(&after.end(false)?)?),
            ];
            let (Some(a), Some(b)) = (known.get(i), known.get(next)) else {
                continue;
            };
            let ([.., p, v], [w, q, ..]) = (a.as_slice(), b.as_slice()) else {
                continue;
            };
            if !smooth(&frames) {
                continue;
            }
            let slope = between(
                (v.length() - p.length()) / (v.u - p.u),
                (q.length() - w.length()) / (q.u - w.u),
            );
            if let Some(x) = slopes.get_mut(i) {
                x[1] = slope;
            }
            if let Some(x) = slopes.get_mut(next) {
                x[0] = slope;
            }
        }
        let pulls = if self.stand == Stand::Plain {
            self.plain_pulls(&reaches, &known, &slopes)?
        } else {
            let lengths = known
                .iter()
                .zip(&slopes)
                .map(|(places, ends)| length_through(places, *ends, PullAt::length))
                .collect::<Result<Vec<_>>>()?;
            // the pull is the rows' length by `cos ψ`, and so is its slope
            let turns = self.lean_slopes(&reaches, &known, &mut slopes, &shares, &lean)?;
            let rooms =
                self.keep_within(&reaches, &lengths, &mut known, (&mut slopes, &turns), &lean)?;
            let mut pulls = Vec::new();
            for (i, ((((&(first, end), places), ends), length), room)) in reaches
                .iter()
                .zip(&known)
                .zip(&slopes)
                .zip(&lengths)
                .zip(&rooms)
                .enumerate()
            {
                let lean = |u: f64, f: &Frame| lean(i, u, f);
                let c = self.alpha_over(first..end, places, *ends, (length, room), &lean)?;
                let (lo, hi) = c.param_bounds();
                if let Some(e) = self.starts.get_mut(first) {
                    e.alpha_slope = pull_at(&c, lo)?[1];
                }
                if let Some(e) = self.ends.get_mut(end - 1) {
                    e.alpha_slope = -pull_at(&c, hi)?[1];
                }
                pulls.push((first, end, c));
            }
            // a knot put beside one of `α`'s goes on it
            self.places
                .extend(pulls.iter().flat_map(|(_, _, c)| c.knots()));
            self.places.sort_by(f64::total_cmp);
            self.places.dedup();
            pulls
        };
        // the cuts inside a reach take its value and slope, as vertices; those of one field to the
        // side's order are then passed by their run (`run_values`)
        for (first, end, c) in &pulls {
            for k in (first + 1)..*end {
                if !self.cuts.get(k).copied().unwrap_or(false) {
                    continue;
                }
                if self.fields_agree(k)? >= self.stretch_order(k)? {
                    if let Some(slot) = self.joined.get_mut(k) {
                        *slot = true;
                    }
                }
                let at = self.rows.get(k).ok_or_else(missing)?.bounds().0;
                let [value, slope] = pull_at(c, at)?;
                self.set_cut(k, |f| Some(f.nu * -value), [slope, slope])?;
            }
        }
        self.pulls = pulls;
        if self.stand == Stand::Plain {
            return run_values(self);
        }
        self.place_fade_ends()?;
        run_values(self)?;
        for (i, share) in shares.iter().enumerate() {
            if !share.none() {
                self.lean_over(i, &|u, f| lean(i, u, f))?;
            }
        }
        self.lean_values()
    }

    /// The pull of each reach on a plain side ([`SidePlan::stay_plain`]): `α` itself runs straight from
    /// line to line, and `slopes`, the slope of the pull at the reaches' ends, are its by the length across.
    fn plain_pulls(
        &mut self,
        reaches: &[(usize, usize)],
        known: &[Vec<PullAt>],
        slopes: &[[f64; 2]],
    ) -> Result<Vec<(usize, usize, Curve)>> {
        let mut pulls = Vec::new();
        for ((&(first, end), places), ends) in reaches.iter().zip(known).zip(slopes) {
            let (Some(a), Some(b)) = (places.first(), places.last()) else {
                return Err(invalid("a pull with no values"));
            };
            let ends = [ends[0] / a.across, ends[1] / b.across];
            if let Some(e) = self.starts.get_mut(first) {
                e.alpha_slope = ends[0];
            }
            if let Some(e) = end.checked_sub(1).and_then(|k| self.ends.get_mut(k)) {
                e.alpha_slope = -ends[1];
            }
            pulls.push((first, end, length_through(places, ends, |p| p.alpha)?));
        }
        Ok(pulls)
    }

    /// Puts the far ends of the fades among the side's places, so a knot a lean puts beside one goes on it. A
    /// fade may end beside none of them: one from a joint at `4.5 + ε` ends at `5.5 + ε`, and with a lean's
    /// knot at 5.5 a row held both, two knots where its products take one.
    fn place_fade_ends(&mut self) -> Result<()> {
        let missing = || invalid("a stretch without its rows");
        // a run's fades are its end vertices' ([`run_fades`]), not its stretches'
        let runs = runs(self);
        let alone = (0..self.rows.len())
            .filter(|i| !runs.iter().any(|(a, b)| a <= i && i < b))
            .map(|i| (i, i + 1));
        let spans: Vec<_> = alone.chain(runs.iter().copied()).collect();
        for (first, end) in spans {
            let last = end.checked_sub(1).ok_or_else(missing)?;
            let lo = self.rows.get(first).ok_or_else(missing)?.bounds().0;
            let hi = self.rows.get(last).ok_or_else(missing)?.bounds().1;
            let f0 = self.fades.get(first).ok_or_else(missing)?[0];
            let f1 = self.fades.get(last).ok_or_else(missing)?[1];
            let ends = fade_ends(lo, hi, [f0, f1], &self.places);
            let inside = ends.into_iter().filter(|u| lo < *u && *u < hi);
            self.places.extend(inside);
        }
        self.places.sort_by(f64::total_cmp);
        self.places.dedup();
        Ok(())
    }

    /// Leaves the rows as long as the free row has them where the edge turns towards the sheet, for a
    /// sheet laid out before its attachment (module notes, A turn towards the sheet). Called before
    /// [`SidePlan::follow`].
    pub fn keep_lengths(&mut self) {
        self.shortens = false;
    }

    /// Leaves the rows square to the edge beside a free end, but at the end itself where the side has a cut.
    /// Called before [`SidePlan::follow`].
    pub fn stand_square(&mut self) {
        self.stand = Stand::Square;
    }

    /// Leaves the side plain: its rows square ([`SidePlan::stand_square`]), `α` straight from line to line,
    /// nothing shortened, and the slopes at its joints as they come ([`super::slopes`] is not asked). Called
    /// before [`SidePlan::follow`].
    pub fn stay_plain(&mut self) {
        self.stand = Stand::Plain;
    }

    /// Whether a row of the plan leans along the edge.
    #[must_use]
    pub fn leans(&self) -> bool {
        self.leans.iter().any(Option::is_some)
    }

    /// How far a pull of 1 takes a row of stretch `i` from the edge: the sheet follows `T_1` alone over
    /// as many thirds of its first span as its order (module notes, A turn towards the sheet).
    pub(super) fn stands_out(&self, i: usize) -> Result<f64> {
        Ok(self.stretch_order(i)? as f64 / 3.0 * self.depth)
    }

    /// The ends of the `reaches`, their pulls `known` and slopes there, brought within the room the
    /// edge's turn leaves (module notes, A turn towards the sheet), and that room along each reach.
    /// `lengths` are the reaches' rows' lengths before, `turns` what the lean's own change adds to the slopes
    /// on each side of a meeting, `lean` what a row of a reach leans at a place.
    fn keep_within(
        &mut self,
        reaches: &[(usize, usize)],
        lengths: &[Curve],
        known: &mut [Vec<PullAt>],
        (slopes, turns): (&mut [[f64; 2]], &[[f64; 2]]),
        lean: LeanAt<'_>,
    ) -> Result<Vec<Room>> {
        let mut rooms = self.rooms(reaches, lengths, lean)?;
        let count = self.rows.len();
        let out = |plan: &Self, known: &[Vec<PullAt>], i: usize, at_end: bool| -> Result<PullAt> {
            let k = known
                .get(i)
                .and_then(|k| if at_end { k.last() } else { k.first() })
                .ok_or_else(|| invalid("a pull with no values"))?;
            let first = reaches.get(i).map_or(0, |r| r.0);
            Ok(PullAt {
                alpha: k.alpha * plan.stands_out(first)?,
                ..*k
            })
        };
        // a corner's values are the two edges' own: the room there is what they take
        for (i, &(first, end)) in reaches.iter().enumerate() {
            for (at_end, corner) in [
                (false, first == 0 && self.corners[0]),
                (true, end == count && self.corners[1]),
            ] {
                if let (true, Some(room)) = (corner, rooms.get_mut(i)) {
                    let taken = out(self, known, i, at_end)?.pull() / (1.0 - EASE);
                    room.hold_at(at_end, taken, false);
                }
            }
        }
        // where two reaches meet both are shortened alike, as the one with less room for its row, or as
        // a meeting beside it leaves room for
        let mut meetings = Vec::new();
        for i in 0..reaches.len() {
            let next = if i + 1 < reaches.len() { i + 1 } else { 0 };
            let (Some(&(_, end)), Some(&(first, _))) = (reaches.get(i), reaches.get(next)) else {
                continue;
            };
            if end == first || (self.wrap.is_some() && end == count && first == 0) {
                meetings.push((i, next));
            }
        }
        // per meeting its two sides, the reach, its end there, the pull and the part of it there is
        // room for; and the way to the next meeting where one reach runs there
        let mut sides = Vec::new();
        let mut ways = Vec::new();
        for (k, &(i, next)) in meetings.iter().enumerate() {
            let side = |i: usize, at_end: bool| -> Result<(usize, bool, f64, f64)> {
                let p = out(self, known, i, at_end)?;
                let room = rooms
                    .get(i)
                    .map_or(f64::INFINITY, |r| r.read(p.u, at_end)[0]);
                Ok((i, at_end, p.pull(), room / p.pull()))
            };
            sides.push([side(i, true)?, side(next, false)?]);
            let after = meetings.get(k + 1).or_else(|| meetings.first());
            ways.push(match (after, rooms.get(next)) {
                (Some(&(to, _)), Some(room)) if to == next => Some(Way {
                    pulls: [side(next, false)?.2, side(next, true)?.2],
                    far: room.way(),
                }),
                _ => None,
            });
        }
        let mut parts: Vec<f64> = sides.iter().map(|[l, r]| l.3.min(r.3)).collect();
        settle(&mut parts, &ways);
        for (&part, &(i, at_end, pull, own)) in parts
            .iter()
            .zip(&sides)
            .flat_map(|(part, both)| both.iter().map(move |side| (part, side)))
        {
            if let (true, Some(room)) = (part < own, rooms.get_mut(i)) {
                room.hold_at(at_end, part * pull, true);
            }
        }
        let mut shorter = vec![[false; 2]; reaches.len()];
        let mut turns = turns.to_vec();
        for (i, &(first, end)) in reaches.iter().enumerate() {
            let per = self.stands_out(first)?;
            for (j, at_end) in [false, true].into_iter().enumerate() {
                let was = out(self, known, i, at_end)?;
                let Some([room, along]) = rooms.get(i).map(|r| r.read(was.u, at_end)) else {
                    continue;
                };
                let [now, by_out, by_room] = eased(was.pull(), room);
                if now == was.pull() {
                    continue;
                }
                let m = now / was.pull();
                if let Some(x) = slopes.get_mut(i).and_then(|s| s.get_mut(j)) {
                    *x = *x * by_out + along * by_room / per;
                }
                if let Some(x) = turns.get_mut(i).and_then(|s| s.get_mut(j)) {
                    *x *= by_out;
                }
                if let Some(x) = shorter.get_mut(i).and_then(|s| s.get_mut(j)) {
                    *x = true;
                }
                let place =
                    known.get_mut(i).and_then(
                        |k| {
                            if at_end {
                                k.last_mut()
                            } else {
                                k.first_mut()
                            }
                        },
                    );
                if let Some(p) = place {
                    p.alpha *= m;
                }
                let values = if at_end {
                    self.ends.get_mut(end - 1)
                } else {
                    self.starts.get_mut(first)
                };
                if let Some(v) = values {
                    v.shorten(m);
                }
            }
        }
        // one slope for both where they meet, as before
        for &(i, next) in &meetings {
            let changed =
                |i: usize, j: usize| shorter.get(i).is_some_and(|s| s.get(j) == Some(&true));
            if !(changed(i, 1) || changed(next, 0)) {
                continue;
            }
            let (Some(&[_, l]), Some(&[r, _])) = (slopes.get(i), slopes.get(next)) else {
                continue;
            };
            let slope = between(l, r);
            if let Some(x) = slopes.get_mut(i) {
                x[1] = slope;
            }
            if let Some(x) = slopes.get_mut(next) {
                x[0] = slope;
            }
        }
        for (x, turn) in slopes.iter_mut().zip(&turns) {
            for (x, turn) in x.iter_mut().zip(turn) {
                *x += turn;
            }
        }
        Ok(rooms)
    }

    /// The room along each of the `reaches` (module notes, A turn towards the sheet), from the turn of
    /// the edge in the neighbour's tangent plane, read [`CELL_READS`] times in every knot span of the
    /// curve and over the whole side: a reach's room may end at a turn in the next. `lengths` are the
    /// reaches' rows' lengths, `lean` what a row of a reach leans at a place.
    fn rooms(
        &self,
        reaches: &[(usize, usize)],
        lengths: &[Curve],
        lean: LeanAt<'_>,
    ) -> Result<Vec<Room>> {
        /// A place read: its reach, its parameter, how far along the edge, the turn of the rows up to
        /// it, and what the row there leans.
        struct Place {
            reach: Option<usize>,
            u: f64,
            far: f64,
            turned: f64,
            lean: f64,
        }
        let mut places: Vec<Place> = Vec::new();
        let mut last: Option<(Vec3, f64)> = None;
        let (mut far, mut turned) = (0.0, 0.0);
        for (i, r) in self.rows.iter().enumerate() {
            let reach = reaches.iter().position(|&(a, b)| a <= i && i < b);
            for w in r.e.knots().windows(2) {
                let &[a, b] = w else { continue };
                if !(b > a) {
                    continue;
                }
                for j in 0..=CELL_READS {
                    let end = j == CELL_READS;
                    let u = if end {
                        b
                    } else {
                        a + (b - a) * j as f64 / CELL_READS as f64
                    };
                    let Ok(f) = Frame::of(&r.at(u, end)?) else {
                        continue;
                    };
                    let d = r.e.derivs(u, reading(end), 2)?;
                    let (Some(bend), Some((_, leave))) = (d.get(2), f.leave().length_and_unit())
                    else {
                        continue;
                    };
                    let turn = bend.dot(leave) / f.t.length_squared();
                    if let Some((p, before)) = last {
                        let step = (f.p - p).length();
                        far += step;
                        turned += 0.5 * (before + turn) * step;
                    }
                    last = Some((f.p, turn));
                    let lean = reach.map_or(Ok(0.0), |i| lean(i, u, &f))?;
                    places.push(Place {
                        reach,
                        u,
                        far,
                        turned: turned - det::atan2(lean, 1.0),
                        lean,
                    });
                }
            }
        }
        let closed = self.wrap.is_some();
        // the turn up to `x` along the edge
        let up_to = |x: f64| -> f64 {
            let (x, round) = if closed && x < 0.0 {
                (x + far, -turned)
            } else if closed && x > far {
                (x - far, turned)
            } else {
                (x, 0.0)
            };
            let k = places.partition_point(|p| p.far < x).max(1);
            match (places.get(k - 1), places.get(k)) {
                (Some(a), Some(b)) if b.far > a.far => {
                    let t = ((x - a.far) / (b.far - a.far)).clamp(0.0, 1.0);
                    round + (1.0 - t) * a.turned + t * b.turned
                }
                (Some(a), _) => round + a.turned,
                _ => round,
            }
        };
        let mut rooms = Vec::new();
        for p in &places {
            let mut room = f64::INFINITY;
            let reach = p.reach.filter(|_| self.shortens);
            if let Some((i, length)) = reach.and_then(|i| Some((i, lengths.get(i)?))) {
                let first = reaches.get(i).map_or(0, |r| r.0);
                let cos = 1.0 / (1.0 + p.lean * p.lean).sqrt();
                let out = pull_at(length, p.u)?[0] * cos * self.stands_out(first)?;
                let wide = (SLIGHT / (1.0 - KEPT) * out).min(far);
                let from = if closed {
                    p.far - 0.5 * wide
                } else {
                    (p.far - 0.5 * wide).min(far - wide).max(0.0)
                };
                let turn = up_to(from + wide) - up_to(from);
                if turn > 0.0 {
                    room = (1.0 - KEPT) * wide / turn / (1.0 + p.lean * p.lean);
                }
            }
            rooms.push(room);
        }
        // the least over the side of a place's room and the way to it, both ways along
        for _ in 0..if closed { 2 } else { 1 } {
            let round = |k: Option<(&f64, &Place)>, by: f64| {
                k.filter(|_| closed)
                    .map_or((f64::INFINITY, 0.0), |(r, p)| (*r, p.far + by))
            };
            let mut held = round(rooms.last().zip(places.last()), -far);
            for (r, p) in rooms.iter_mut().zip(&places) {
                *r = r.min(held.0 + (p.far - held.1));
                held = (*r, p.far);
            }
            let mut held = round(rooms.first().zip(places.first()), far);
            for (r, p) in rooms.iter_mut().zip(&places).rev() {
                *r = r.min(held.0 + (held.1 - p.far));
                held = (*r, p.far);
            }
        }
        let mut out = vec![Room::default(); reaches.len()];
        for (&room, p) in rooms.iter().zip(&places) {
            if let Some(o) = p.reach.and_then(|i| out.get_mut(i)) {
                o.at.push(RoomAt {
                    u: p.u,
                    far: p.far,
                    room,
                });
            }
        }
        Ok(out)
    }

    /// `α` over the reach of the stretches `reach`, from what is `known` at its ends and at the lines
    /// inside, the pull's slopes `ends` at its ends, and between them the rows' `length` by `cos ψ` of
    /// their `lean` within their `room` (module notes, The length between the lines).
    fn alpha_over(
        &self,
        reach: Range<usize>,
        known: &[PullAt],
        ends: [f64; 2],
        (length, room): (&Curve, &Room),
        lean: &dyn Fn(f64, &Frame) -> Result<f64>,
    ) -> Result<Curve> {
        let missing = || invalid("a stretch without its rows");
        let rows = self.rows.get(reach.clone()).ok_or_else(missing)?;
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
            return Err(missing());
        };
        let ([a, inner @ .., b], [pa, pb]) = (known, ends) else {
            return Err(invalid("a pull with no values"));
        };
        let per = self.stands_out(reach.start)?;
        let wanted = |u: f64| -> Result<Option<f64>> {
            let r = rows
                .iter()
                .find(|r| u <= r.bounds().1)
                .ok_or_else(missing)?;
            let Ok(f) = Frame::of(&r.at(u, false)?) else {
                return Ok(None);
            };
            let lean = lean(u, &f)?;
            let pull = pull_at(length, u)?[0] / (1.0 + lean * lean).sqrt();
            let [out, by_out, _] = eased(pull * per, room.read(u, false)[0]);
            let pull = if by_out < 1.0 { out / per } else { pull };
            Ok(Some(pull / PullAt::new(u, 0.0, &f).across))
        };
        let mut at = vec![[a.u, a.alpha]];
        for k in inner {
            if let Some(x) = wanted(k.u)? {
                at.push([k.u, x]);
            }
        }
        at.push([b.u, b.alpha]);
        let slopes = [
            a.slope(pa, across_slope(first, false)?),
            b.slope(pb, across_slope(last, true)?),
        ];
        let span = self
            .fades
            .get(reach)
            .unwrap_or(&[])
            .iter()
            .flatten()
            .copied()
            .fold(f64::INFINITY, f64::min);
        alpha_through(at, slopes, SETTLE * SETTLE * span, &self.places, &wanted)
    }

    /// Whether the two stretches meeting at vertex `k` read one field there: one cross derivative
    /// and one tangent direction, whatever the curve's speed on each side (module notes, Cuts), to
    /// the rounding of a derivative taken from the curve's coefficients; so one `α` runs through the
    /// cut.
    fn one_field(&self, k: usize) -> Result<bool> {
        Ok(self.fields_agree(k)? > 0)
    }

    /// The order to which the two stretches meeting at vertex `k` read one field there: 1 for one
    /// field as [`SidePlan::one_field`] has it, 2 where their `N_uu` agree too, else 0.
    fn fields_agree(&self, k: usize) -> Result<usize> {
        let (Some(l), Some(r)) = (
            k.checked_sub(1).and_then(|i| self.rows.get(i)),
            self.rows.get(k),
        ) else {
            return Ok(0);
        };
        let (Some(nl), Some(nr)) = (&l.nu, &r.nu) else {
            return Ok(0);
        };
        let (a, b) = (l.end(true)?, r.end(false)?);
        let (fa, fb) = (Frame::of(&a)?, Frame::of(&b)?);
        // the size of the terms behind a tangent over the tangent's own: each derivative
        // coefficient is a difference of two of the curve's times its degree over the span it lies
        // on, and a rational curve's tangent takes the point times the weight's derivative off
        let part = |c: &Rows, end: &End, f: &Frame| {
            let step =
                c.e1.knots()
                    .windows(2)
                    .map(|w| if let [a, b] = w { b - a } else { 0.0 })
                    .filter(|h| *h > 0.0)
                    .fold(f64::INFINITY, f64::min);
            let lift = c.e.degree() as f64 / step;
            (l4(end.e1) + l1(f.p) * end.e1.w.abs() + lift * l4(end.e)) / (f.w * l1(f.t))
        };
        let ops = ops(
            nl.degree().max(nr.degree()),
            nl.knots().len().max(nr.knots().len()),
            2,
        );
        let bound = gamma(ops) * (1.0 + part(l, &a, &fa) + part(r, &b, &fb));
        let near =
            |x: CPoint, y: CPoint, bound: f64| l4(lin4(1.0, x, -1.0, y)) <= bound * (l4(x) + l4(y));
        let one_way = fa.t.dot(fb.t) > 0.0 && l1(fa.t.cross(fb.t)) <= bound * l1(fa.t) * l1(fb.t);
        if !(one_way && near(a.nu, b.nu, bound)) {
            return Ok(0);
        }
        // `N_uu` holds the tangent twice where `N_u` holds it once (a sphere's field)
        let second = l.nuu.is_some() && r.nuu.is_some() && near(a.nuu, b.nuu, 2.0 * bound);
        Ok(if second { 2 } else { 1 })
    }

    /// The values at the cut `k` solved again with the free row `d` gives for each side's frame,
    /// `α` with the slope `slope` along the side.
    fn set_cut(
        &mut self,
        k: usize,
        d: impl Fn(&Frame) -> Option<Vec3>,
        slope: [f64; 2],
    ) -> Result<()> {
        let missing = || invalid("a stretch without its rows");
        let before = k.checked_sub(1).ok_or_else(missing)?;
        let l = self.rows.get(before).ok_or_else(missing)?.end(true)?;
        let r = self.rows.get(k).ok_or_else(missing)?.end(false)?;
        let Some(d_free) = d(&Frame::of(&r)?) else {
            return Ok(());
        };
        let vertex = Vertex {
            d_free,
            fade: 1.0,
            bisect: None,
        };
        let orders = [self.stretch_order(before)?, self.stretch_order(k)?];
        let [a, b] = solve_meeting([Some(&l), Some(&r)], &vertex, orders, true)?;
        if let (Some(slot), Some(mut a)) = (self.ends.get_mut(before), a) {
            a.alpha_slope = -slope[0];
            *slot = a;
        }
        if let (Some(slot), Some(mut b)) = (self.starts.get_mut(k), b) {
            b.alpha_slope = slope[1];
            *slot = b;
        }
        Ok(())
    }

    /// The values at the side's start or end (`at_end`), a free end, solved again with no lean, its
    /// free row turned about the edge as at a joint and a line (module notes, A free end leans with the
    /// free row). A row along the edge has nothing to turn: the leave direction at its length, as
    /// at every free end.
    fn square_end(&mut self, at_end: bool) -> Result<()> {
        let missing = || invalid("a stretch without its rows");
        let k = if at_end {
            self.rows.len().checked_sub(1).ok_or_else(missing)?
        } else {
            0
        };
        let e = self.rows.get(k).ok_or_else(missing)?.end(at_end)?;
        let order = self.stretch_order(k)?;
        let [start, finish] = self.free;
        let d = if at_end { finish } else { start };
        let vertex = Vertex {
            d_free: Frame::of(&e)?.turned(d).unwrap_or(d),
            fade: 1.0,
            bisect: None,
        };
        let ends = if at_end {
            [Some(&e), None]
        } else {
            [None, Some(&e)]
        };
        let [before, after] = solve_meeting(ends, &vertex, [order; 2], true)?;
        let (slot, values) = if at_end {
            (self.ends.get_mut(k), before)
        } else {
            (self.starts.get_mut(k), after)
        };
        if let (Some(slot), Some(values)) = (slot, values) {
            *slot = values;
        }
        Ok(())
    }

    /// The part of stretch `i`'s `α` in the reach it lies in ([`SidePlan::follow`]).
    fn pull_of(&self, i: usize) -> Result<Option<CurveFunction>> {
        let Some((_, _, c)) = self.pulls.iter().find(|(a, b, _)| *a <= i && i < *b) else {
            return Ok(None);
        };
        let (lo, hi) = self
            .rows
            .get(i)
            .ok_or_else(|| invalid("a stretch without its rows"))?
            .bounds();
        let c = if (lo, hi) == c.param_bounds() {
            c.clone()
        } else {
            c.extract_seg(lo, hi)?
        };
        let values = c.cpts().iter().map(|p| p.x).collect();
        CurveFunction::new(values, c.degree(), c.knots().to_vec()).map(Some)
    }

    /// For a closed run, the constant `K` its last piece's homogeneous rows at the anchor are of
    /// its first piece's ([`super::loops`]); `None` for an open side.
    #[must_use]
    pub fn wrap(&self) -> Option<f64> {
        self.wrap
    }
}

/// [`side_plan`] and [`side_rows`] of a side with no corner: its targets: per piece, its
/// interval of `u` and the rows `T_0..=T_k`, homogeneous with explicit weights (`T_0` the curve;
/// the derivative rows of a non-rational curve have weight 0), one value at every vertex for the
/// rows above `T_0` ([`meet_at_vertices`] makes `T_0` one point too), and whether a real fade
/// happened inside the side. A piece whose targets would jump inside it (where its curve is
/// only C0 in homogeneous form, or `C^(k-1)`, or its field jumps) is worked in stretches between
/// those knots, each cut met as a vertex with no lean along the curve (`β = γ = 0`), and its
/// rows joined again: they are continuous there. Each derivative row then loses the joints it
/// does not need, within its rounding (module notes).
///
/// Refused: a side whose `corners` asks for a corner (that is [`side_plan`],
/// [`super::corner::corner_solve`] and [`side_rows`]), and the refusals of those two.
pub fn side_targets(side: &SideInput<'_>, cancel: Option<&CancelToken>) -> Result<SideTargets> {
    if side.corners.iter().any(|&c| c) {
        return Err(invalid("a side with a corner needs the corner solved"));
    }
    let plan = side_plan(side, cancel)?;
    side_rows(&plan, [None, None], cancel)
}

/// One side up to its vertex values: its stretches, their rows and their values at every vertex
/// except the corners `side.corners` names.
///
/// Refused: no piece, a vertex count other than the pieces' plus one, pieces that do not meet
/// on `u`, an order above 2, a fade length that is not positive, a field without the rows the
/// order needs, a weight that is not positive at a vertex, a curve along the neighbour's cross
/// direction at a vertex, a free row on the edge, and a chain that turns back on itself.
pub fn side_plan(side: &SideInput<'_>, cancel: Option<&CancelToken>) -> Result<SidePlan> {
    plan_with(side, None, cancel)
}

/// [`side_plan`] with an order per piece:
/// `orders[i]` is piece `i`'s, `side.order` their highest. Each piece's rows are worked at its
/// own order (its field read to it, its stretches cut where its own targets would jump), every
/// vertex where the two pieces agree as [`side_plan`] works it, and a vertex where the order drops
/// by `solve_meeting`'s rule. With every order the side's, this is [`side_plan`].
///
/// Refused: [`side_plan`]'s refusals, an order count other than the pieces', an order above 2, and
/// a side's order other than its pieces' highest.
pub fn side_plan_orders(
    side: &SideInput<'_>,
    orders: &[usize],
    cancel: Option<&CancelToken>,
) -> Result<SidePlan> {
    plan_with(side, Some(orders), cancel)
}

/// [`side_plan`] and [`side_plan_orders`]: `orders` per piece, or every piece at `side.order`.
fn plan_with(
    side: &SideInput<'_>,
    orders: Option<&[usize]>,
    cancel: Option<&CancelToken>,
) -> Result<SidePlan> {
    let order = side.order;
    if order > MAX_ORDER {
        return Err(invalid("an order above G2"));
    }
    let orders: Vec<usize> = if let Some(list) = orders {
        if list.len() != side.pieces.len() {
            return Err(invalid("one order per piece is needed"));
        }
        if list.iter().any(|&k| k > MAX_ORDER) {
            return Err(invalid("an order above G2"));
        }
        if list.iter().copied().max() != Some(order) {
            return Err(invalid("a side's order other than its pieces' highest"));
        }
        list.to_vec()
    } else {
        vec![order; side.pieces.len()]
    };
    if side.pieces.is_empty() {
        return Err(invalid("a side with no piece"));
    }
    if side.vertices.len() != side.pieces.len() + 1 {
        return Err(invalid("one vertex per piece end is needed"));
    }
    if side
        .vertices
        .iter()
        .any(|v| !(v.fade > 0.0 && v.fade.is_finite()))
    {
        return Err(invalid("a fade length that is not positive"));
    }
    for pair in side.pieces.windows(2) {
        let (Some(a), Some(b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        if a.side_range[1] != b.side_range[0] {
            return Err(invalid("pieces that do not meet on the side's parameter"));
        }
    }
    let (pieces, vertices, owner, cuts) = stretches(side, &orders)?;
    let count = pieces.len();
    let order_of = |i: usize| -> Result<usize> {
        owner
            .get(i)
            .and_then(|&o| orders.get(o))
            .copied()
            .ok_or_else(|| invalid("a stretch without its piece's order"))
    };
    // the rows, scaled so the weights agree where pieces meet
    let mut rows: Vec<Rows> = Vec::new();
    let mut last_w: Option<f64> = None;
    for (i, piece) in pieces.iter().enumerate() {
        poll(cancel)?;
        let r = Rows::of(piece, order_of(i)?)?.onto_lines(piece, side.lines);
        let w0 = r.end(false)?.e.w;
        let k = match last_w {
            None => 1.0,
            Some(w) => w / w0,
        };
        if !(k > 0.0 && k.is_finite()) {
            return Err(invalid("a weight that is not positive at a vertex"));
        }
        let r = r.scaled(k)?;
        last_w = Some(r.end(true)?.e.w);
        rows.push(r);
    }
    // the end values at every vertex but the corners: `starts[i]` and `ends[i]` are stretch i's
    let mut starts = vec![EndValues::default(); count];
    let mut ends = vec![EndValues::default(); count];
    let mut faded = false;
    for (k, vertex) in vertices.iter().enumerate() {
        poll(cancel)?;
        if (k == 0 && side.corners[0]) || (k == count && side.corners[1]) {
            continue;
        }
        let before = k.checked_sub(1).and_then(|i| rows.get(i));
        let after = rows.get(k);
        let e0 = before.map(|r| r.end(true)).transpose()?;
        let e1 = after.map(|r| r.end(false)).transpose()?;
        let cut = cuts.get(k).copied().unwrap_or(false);
        // the orders of the stretches before and after (one, at the side's ends)
        let ob = order_of(k.saturating_sub(1))?;
        let oa = if k < count { order_of(k)? } else { ob };
        let [l, r] = solve_meeting([e0.as_ref(), e1.as_ref()], vertex, [ob, oa], cut)?;
        if k > 0 && k < count {
            faded |= [l, r].iter().flatten().any(|x| x.faded);
        }
        if let (Some(slot), Some(l)) = (k.checked_sub(1).and_then(|i| ends.get_mut(i)), l) {
            *slot = l;
        }
        if let (Some(slot), Some(r)) = (starts.get_mut(k), r) {
            *slot = r;
        }
    }
    let through = breaks_through(&pieces, &vertices, &cuts, &orders, &owner)?;
    let fades = (0..count)
        .map(|i| {
            [
                vertices.get(i).map_or(0.0, |v| v.fade),
                vertices.get(i + 1).map_or(0.0, |v| v.fade),
            ]
        })
        .collect();
    let mut places: Vec<f64> = side
        .lines
        .iter()
        .copied()
        .chain(rows.iter().flat_map(Rows::knots))
        .collect();
    places.sort_by(f64::total_cmp);
    places.dedup();
    let free = [
        side.vertices.first().map_or(Vec3::ZERO, |v| v.d_free),
        side.vertices.last().map_or(Vec3::ZERO, |v| v.d_free),
    ];
    let mut plan = SidePlan {
        order,
        orders,
        rows,
        starts,
        ends,
        fades,
        places,
        owner,
        originals: side
            .pieces
            .iter()
            .map(|p| (p.side_range, p.field.kind))
            .collect(),
        free,
        corners: side.corners,
        faded,
        cuts,
        pulls: Vec::new(),
        leans: vec![None; count],
        analytic: side.pieces.iter().map(|p| p.field.analytic).collect(),
        joined: through.clone(),
        through,
        wrap: None,
        shortens: true,
        stand: Stand::Leaning,
        depth: 1.0,
    };
    run_values(&mut plan)?;
    Ok(plan)
}

/// Per vertex of the stretches `pieces` (with `vertices`, `cuts` and `owner` as [`stretches`] gives
/// them, `orders` per input piece), whether it is a break that is not a vertex: two stretches of
/// one curve and one field at one order, the first ending where the second starts in the field's
/// parameter, with no joint of the field there ([`joints`]: a break on a joint, where ops puts a
/// piece's end exactly, is a vertex like a cut), no cut and no kink of a filled loop. The sheet
/// breaks its side there for its own reasons (a corner face's far end, a chart join), not the
/// targets'. The side's ends are never through.
fn breaks_through(
    pieces: &[Piece<'_>],
    vertices: &[Vertex],
    cuts: &[bool],
    orders: &[usize],
    owner: &[usize],
) -> Result<Vec<bool>> {
    let count = pieces.len();
    let order_of = |i: usize| -> Result<usize> {
        owner
            .get(i)
            .and_then(|&o| orders.get(o))
            .copied()
            .ok_or_else(|| invalid("a stretch without its piece's order"))
    };
    let mut out = vec![false; count + 1];
    for k in 1..count {
        let (Some(a), Some(b), Some(v)) = (pieces.get(k - 1), pieces.get(k), vertices.get(k))
        else {
            continue;
        };
        if cuts.get(k).copied().unwrap_or(true) || v.bisect.is_some() {
            continue;
        }
        let order = order_of(k - 1)?;
        if order != order_of(k)? || !std::ptr::eq(a.field, b.field) || a.reversed != b.reversed {
            continue;
        }
        let (at, from) = if a.reversed {
            (a.range[0], b.range[1])
        } else {
            (a.range[1], b.range[0])
        };
        if at != from
            || joints(a.field, order).contains(&at)
            || a.joints.iter().any(|[s, _]| *s == at)
        {
            continue;
        }
        if let Some(slot) = out.get_mut(k) {
            *slot = true;
        }
    }
    Ok(out)
}

/// The runs of `plan` (stretches joined at breaks that are not vertices), each as its first
/// stretch and one past its last, those of more than one stretch only.
fn runs(plan: &SidePlan) -> Vec<(usize, usize)> {
    let count = plan.rows.len();
    let through = |k: usize| plan.joined.get(k).copied().unwrap_or(false);
    let mut out = Vec::new();
    let mut first = 0;
    for k in 1..=count {
        if k == count || !through(k) {
            if k - first > 1 {
                out.push((first, k));
            }
            first = k;
        }
    }
    out
}

/// `β` and `γ` at `x`, each its value and first two derivatives: the cubic Hermite functions
/// between the places of `held` (increasing) on the two sides of `x`, or 0 at a cut held there.
fn held_at(held: &[(f64, EndValues)], x: f64) -> [[f64; 3]; 2] {
    for w in held.windows(2) {
        let [(lo, a), (hi, b)] = w else { continue };
        if *lo < x && x < *hi {
            let f =
                |v0: f64, s0: f64, v1: f64, s1: f64| hermite3_at(*lo, *hi, [v0, s0], [v1, s1], x);
            return [
                f(a.beta, a.slopes[0], b.beta, b.slopes[0]),
                f(a.gamma, a.slopes[2], b.gamma, b.slopes[2]),
            ];
        }
    }
    [[0.0; 3]; 2]
}

/// The values at every break that is not a vertex of `plan` from its run's functions (module
/// notes, Breaks that are not vertices): `α, β, ρ, γ, δ, κ` the cubic Hermite functions over the
/// run from the values at its two ends (a vertex's, or at a corner the corner stretch's own as at
/// a free end, before the corner is solved), with their slopes there (measured into each
/// stretch) and `γ''`, `κ''`; the common values `T_1`, `T_2` those functions give there, the mean
/// of the two stretches' (one curve, so they differ by rounding); no residual. A stretch inside a
/// run then has the run's own functions (a cubic's Hermite on a sub-interval with its values and
/// slopes is the cubic), and a corner stretch meets the run `C1` at its far end. Called again
/// when a closed run's anchor takes its values ([`super::loops`]), and when the side follows its
/// free row, whose runs pass cuts too: there `β` and `γ` run from cut to cut (module notes, Cuts).
///
/// Refused: a stretch without its rows.
pub(super) fn run_values(plan: &mut SidePlan) -> Result<()> {
    let count = plan.rows.len();
    let missing = || invalid("a stretch without its rows");
    for (first, end) in runs(plan) {
        let last = end - 1;
        // where a corner's own values cannot be had, the run keeps its breaks' own values
        let a = if first == 0 && plan.corners[0] {
            corner_as_free(plan, false)?
        } else {
            plan.starts.get(first).copied()
        };
        let b = if end == count && plan.corners[1] {
            corner_as_free(plan, true)?
        } else {
            plan.ends.get(last).copied()
        };
        let (Some(a), Some(b)) = (a, b) else {
            continue;
        };
        let lo = plan.rows.get(first).ok_or_else(missing)?.bounds().0;
        let hi = plan.rows.get(last).ok_or_else(missing)?.bounds().1;
        let f =
            |x: f64, v0: f64, s0: f64, v1: f64, s1: f64| hermite3_at(lo, hi, [v0, s0], [v1, s1], x);
        // where `β` and `γ` are held: the run's ends, and between them the cuts their leans run out
        // at, where they are 0 (module notes, A lean runs on through the cuts)
        let mut cuts = Vec::new();
        for k in (first + 1)..end {
            if plan.cuts.get(k).copied().unwrap_or(false) {
                cuts.push(plan.rows.get(k).ok_or_else(missing)?.bounds().0);
            }
        }
        let fades = |k: usize| plan.fades.get(k).copied().unwrap_or([0.0; 2]);
        let mid = 0.5 * (lo + hi);
        // a corner's own lean has its reach ([`Reach`]): the first cut ends what is left here
        let from_start = if first == 0 && plan.corners[0] {
            lo
        } else {
            (lo + fades(first)[0]).min(mid)
        };
        let from_end = if end == count && plan.corners[1] {
            hi
        } else {
            (hi - fades(last)[1]).max(mid)
        };
        let out_a = cuts
            .iter()
            .copied()
            .rfind(|&x| x <= from_start)
            .or_else(|| cuts.first().copied());
        let out_b = cuts
            .iter()
            .copied()
            .find(|&x| x >= from_end)
            .or_else(|| cuts.last().copied());
        let mut held: Vec<(f64, EndValues)> = vec![(lo, a)];
        if let (Some(x), Some(y)) = (out_a, out_b) {
            held.push((x, EndValues::default()));
            if y > x {
                held.push((y, EndValues::default()));
            }
        }
        held.push((hi, b));
        for k in (first + 1)..end {
            let left = plan.rows.get(k - 1).ok_or_else(missing)?.end(true)?;
            let right = plan.rows.get(k).ok_or_else(missing)?.end(false)?;
            let x = plan.rows.get(k).ok_or_else(missing)?.bounds().0;
            // where the side follows its free row, its own `α`
            let pull = plan.pulls.iter().find(|(from, to, _)| *from < k && k < *to);
            let al = if let Some((_, _, c)) = pull {
                pull_at(c, x)?
            } else {
                let [v, s, _] = f(x, a.alpha, a.alpha_slope, b.alpha, b.alpha_slope);
                [v, s]
            };
            let de = f(x, a.delta, a.slopes[3], b.delta, b.slopes[3]);
            let rh = f(x, a.rho, a.slopes[1], b.rho, b.slopes[1]);
            let ka = f(x, a.kappa, a.slopes[4], b.kappa, b.slopes[4]);
            let [be, ga] = held_at(&held, x);
            let t1 = |e: &End| span(e, -al[0], be[0], rh[0]);
            let t2 = |e: &End| {
                lin4(
                    1.0,
                    base2(e, al[0], be[0]),
                    1.0,
                    span(e, de[0], ga[0], ka[0]),
                )
            };
            let cut = plan.cuts.get(k).copied().unwrap_or(false);
            let values = |sign: f64| EndValues {
                alpha: al[0],
                beta: be[0],
                rho: rh[0],
                c1: lin4(0.5, t1(&left), 0.5, t1(&right)),
                gamma: ga[0],
                delta: de[0],
                kappa: ka[0],
                c2: lin4(0.5, t2(&left), 0.5, t2(&right)),
                slopes: [be[1], rh[1], ga[1], de[1], ka[1]].map(|d| sign * d),
                seconds: [ga[2], ka[2]],
                delta_second: if cut { de[2] } else { 0.0 },
                alpha_slope: sign * al[1],
                ..EndValues::default()
            };
            let (mut before, mut after) = (values(-1.0), values(1.0));
            // a cut that a lean runs on through, from the run's start or its end
            let leans = [be, ga].iter().flatten().any(|&v| v != 0.0);
            if leans && cut {
                let order = plan.stretch_order(k)?;
                let left = plan.rows.get(k - 1).ok_or_else(missing)?;
                let right = plan.rows.get(k).ok_or_else(missing)?;
                let (l, r) = (left.end_and_second(true)?, right.end_and_second(false)?);
                if out_a.is_some_and(|out| x < out) {
                    before = common(&l, &before);
                    after = carried(&(l, before), &r, &after, order, false)?;
                } else {
                    after = common(&r, &after);
                    before = carried(&(r, after), &l, &before, order, true)?;
                }
                plan.faded |= before.faded || after.faded;
            }
            if let Some(slot) = plan.ends.get_mut(k - 1) {
                *slot = before;
            }
            if let Some(slot) = plan.starts.get_mut(k) {
                *slot = after;
            }
        }
    }
    Ok(())
}

/// The rows of a planned side, its corners' values from `corners` (one per corner the plan
/// names, in its start-and-end order): per piece its targets, as [`side_targets`] gives them,
/// the corner stretch's curve ending on the corner point both sides take.
///
/// Refused: a corner given that the plan does not name or one it names not given, a side whose
/// two corners share one stretch; the refusals of the rows' construction.
pub fn side_rows(
    plan: &SidePlan,
    corners: [Option<&CornerEnd>; 2],
    cancel: Option<&CancelToken>,
) -> Result<SideTargets> {
    rows_of(plan, corners, true, cancel)
}

/// [`side_rows`] with the functions' slopes at the joints left as they are: what a cage laid out before
/// the attachment is fitted to ([`super::slopes`], What a cage is fitted to).
///
/// Refused: as [`side_rows`].
pub fn side_rows_unturned(
    plan: &SidePlan,
    corners: [Option<&CornerEnd>; 2],
    cancel: Option<&CancelToken>,
) -> Result<SideTargets> {
    rows_of(plan, corners, false, cancel)
}

/// [`side_rows`], with one slope at every joint where `turned`.
fn rows_of(
    plan: &SidePlan,
    corners: [Option<&CornerEnd>; 2],
    turned: bool,
    cancel: Option<&CancelToken>,
) -> Result<SideTargets> {
    if plan.corners[0] != corners[0].is_some() || plan.corners[1] != corners[1].is_some() {
        return Err(invalid(
            "a corner's values without its corner, or a corner without them",
        ));
    }
    let count = plan.rows.len();
    let last = count
        .checked_sub(1)
        .ok_or_else(|| invalid("a side with no piece"))?;
    if last == 0 && corners[0].is_some() && corners[1].is_some() {
        return Err(invalid("a side whose two corners share one stretch"));
    }
    let through = |k: usize| plan.joined.get(k).copied().unwrap_or(false);
    let runs = runs(plan);
    // each corner's values over its reach
    let mut reached: Vec<(usize, ReachPart)> = Vec::new();
    let mut reaches: Vec<Reach> = Vec::new();
    for (c, at_end) in corners.iter().zip([false, true]) {
        let Some(c) = c else { continue };
        let mut reach = Reach::of(plan, at_end)?;
        let i = if at_end { last } else { 0 };
        if plan.stretch_order(i)? > 0 {
            let r = plan
                .rows
                .get(i)
                .ok_or_else(|| invalid("a stretch without its rows"))?
                .pinned(at_end, c.point)?;
            reach.keep_length(plan, &r, &mut c.values.clone())?;
            if reach.passes() {
                reached.extend(reach.parts(plan, &r, &c.values, count)?);
            }
        }
        reaches.push(reach);
    }
    let faded = plan.faded || reached.iter().any(|(_, p)| p.s.faded || p.t.faded);
    let mut stretches = Vec::new();
    let mut sized = Vec::new();
    for i in 0..count {
        poll(cancel)?;
        let (Some(r), Some(s), Some(t), Some(f)) = (
            plan.rows.get(i),
            plan.starts.get(i),
            plan.ends.get(i),
            plan.fades.get(i),
        ) else {
            return Err(invalid("a stretch without its rows"));
        };
        let (mut r, mut s, mut t) = (r.clone(), *s, *t);
        let part = reached.iter().find(|(k, _)| *k == i).map(|(_, p)| p);
        if let Some(p) = part {
            (s, t) = (p.s, p.t);
        }
        // in a run, its end vertices' residuals are faded over the run, through its breaks
        // (`run_fades`), not over the stretch; at each break both stretches take the run's
        // value plus the fades' value there, so they keep one column
        let mut extra: [Option<(Curve, f64)>; 2] = [None, None];
        if let Some(&(first, end)) = runs.iter().find(|(a, b)| *a <= i && i < *b) {
            let fades = run_fades(plan, first, end - 1)?;
            let (lo, hi) = r.bounds();
            for (e, x, inside, run_end) in [
                (&mut s, lo, through(i), i == first),
                (&mut t, hi, through(i + 1), i + 1 == end),
            ] {
                if inside {
                    for fade in &fades {
                        let k = fade.psi(x);
                        e.c1 = lin4(1.0, e.c1, k, fade.r[0]);
                        e.c2 = lin4(1.0, e.c2, k, fade.r[1]);
                    }
                }
                if inside || run_end {
                    e.r1 = CPoint::ZERO;
                    e.r2 = CPoint::ZERO;
                }
            }
            for (m, slot) in extra.iter_mut().enumerate() {
                let mut sum: Option<Curve> = None;
                let mut size = 0.0;
                for fade in &fades {
                    if let Some(c) = fade.part(lo, hi, m)? {
                        size += l4(fade.r.get(m).copied().unwrap_or(CPoint::ZERO));
                        sum = Some(match sum {
                            None => c,
                            Some(prev) => combo(&[(1.0, &prev), (1.0, &c)])?,
                        });
                    }
                }
                *slot = sum.map(|c| (c, size));
            }
        }
        if let (0, Some(c)) = (i, corners[0]) {
            r = r.pinned(false, c.point)?;
            if part.is_none() {
                s = c.values;
            }
        }
        if let (true, Some(c)) = (i == last, corners[1]) {
            r = r.pinned(true, c.point)?;
            if part.is_none() {
                t = c.values;
            }
        }
        let order = plan.stretch_order(i)?;
        let corner = (i == 0 && corners[0].is_some()) || (i == last && corners[1].is_some());
        // a lean that runs on through a cut has its own `α'` there
        let own = corner || part.is_some() || s.left.is_some() || t.left.is_some();
        let pull = match reaches.iter().find(|r| r.holds(i)) {
            Some(reach) => reach.alpha_on(r.bounds(), &s, &t)?,
            None if own => None,
            None => plan.pull_of(i)?,
        };
        if let Some(p) = part {
            for (slot, (c, size)) in extra.iter_mut().zip(&p.fades) {
                *slot = Some(match slot.take() {
                    None => (c.clone(), *size),
                    Some((run, more)) => (combo(&[(1.0, c), (1.0, &run)])?, size + more),
                });
            }
        }
        // a corner's reach runs its functions out itself
        let lean = plan.leans.get(i).and_then(Option::as_ref);
        let lean = lean.filter(|_| !reaches.iter().any(|r| r.holds(i)));
        let ends = [&s, &t];
        let mut fixed = [Vec::new(), Vec::new()];
        for (m, (slot, extra)) in fixed.iter_mut().zip(&extra).enumerate().take(order) {
            *slot = fixed_rows(r.bounds(), ends, (*f, &plan.places), extra.as_ref(), m + 1)?;
        }
        stretches.push(Stretch {
            f: lean::functions(r.bounds(), [&s, &t], pull, lean, order)?,
            fixed: fixed
                .each_ref()
                .map(|list| list.iter().map(|(c, _)| c.clone()).collect()),
            rows: r,
            start: s,
            end: t,
            fades: *f,
            order,
        });
        sized.push(fixed);
    }
    // one slope along the side at every joint ([`super::slopes`])
    let between: Vec<Between> = (1..=count)
        .map(|k| {
            if k < count && plan.through.get(k).copied().unwrap_or(false) {
                Between::Face
            } else {
                Between::Joint
            }
        })
        .collect();
    let passed = if turned && plan.stand != Stand::Plain {
        one_slope(
            &mut stretches,
            &between,
            plan.wrap.is_some(),
            plan.corners,
            &plan.places,
            plan.depth,
        )?
    } else {
        Vec::new()
    };
    let mut parts = Vec::new();
    let mut bounds = Vec::new();
    for (i, (s, fixed)) in stretches.iter().zip(&sized).enumerate() {
        poll(cancel)?;
        let pin = |e: &EndValues| e.corner.is_none().then_some([e.c1, e.c2]);
        let at = |k: Option<usize>| k.and_then(|k| passed.get(k).copied().flatten());
        let pins = [
            at(i.checked_sub(1)).or_else(|| pin(&s.start)),
            at(Some(i)).or_else(|| pin(&s.end)),
        ];
        let [f1, f2] = fixed;
        let (made, b) = piece_rows(&s.rows, &s.f, [f1, f2], pins, s.order)?;
        parts.push(made);
        bounds.push(b);
    }
    let mut out = Vec::new();
    for (i, &(range, kind)) in plan.originals.iter().enumerate() {
        poll(cancel)?;
        let mine: Vec<(&Vec<Curve>, &Vec<f64>)> = parts
            .iter()
            .zip(&bounds)
            .zip(&plan.owner)
            .filter(|(_, &o)| o == i)
            .map(|(t, _)| t)
            .collect();
        let mut rows = Vec::new();
        let own = plan
            .orders
            .get(i)
            .copied()
            .ok_or_else(|| invalid("a piece without its order"))?;
        for j in 0..=own {
            let row = mine
                .iter()
                .map(|(t, _)| t.get(j).cloned())
                .collect::<Option<Vec<Curve>>>()
                .ok_or_else(|| invalid("a stretch without its rows"))?;
            let joined = join(row, false)?;
            if j == 0 {
                rows.push(joined);
            } else {
                // the largest of the stretches' bounds, and the joins' own (one convex
                // combination per raised degree)
                let bound = mine
                    .iter()
                    .filter_map(|(_, b)| b.get(j).copied())
                    .fold(0.0, f64::max);
                let bound = bound + gamma(joined.degree() + 1) * mag(&joined);
                rows.push(without_bookkeeping(joined, bound)?);
            }
        }
        out.push(PieceTargets { range, rows, kind });
    }
    Ok(SideTargets {
        pieces: out,
        faded,
        corners: [corners[0].map(|c| c.hold), corners[1].map(|c| c.hold)],
    })
}

/// Sets the `T_0` end points of every two consecutive pieces to one point, their homogeneous
/// mean `((P_a + P_b) / 2, (w_a + w_b) / 2)`: a point between the two (their weights agree at
/// the vertex, scaled so by [`side_targets`], so it is their midpoint to rounding), with its
/// weight, so the strip faces on both sides share their column in every row. Where the two
/// are one point already, it stays bit for bit.
///
/// Refused: a piece without a `T_0` row or with an empty one, and an end weight that is not
/// positive.
pub fn meet_at_vertices(pieces: &mut [PieceTargets]) -> Result<()> {
    let end = |t: Option<&PieceTargets>, last: bool| -> Result<CPoint> {
        let c = t
            .and_then(|t| t.rows.first())
            .ok_or_else(|| invalid("a piece without its curve"))?;
        let p = if last {
            c.cpts().last()
        } else {
            c.cpts().first()
        };
        let p = p
            .copied()
            .ok_or_else(|| invalid("an empty control polygon"))?;
        if !(p.w > 0.0 && p.w.is_finite()) {
            return Err(invalid("a weight that is not positive at a vertex"));
        }
        Ok(p)
    };
    for k in 1..pieces.len() {
        let before = k.checked_sub(1).and_then(|i| pieces.get(i));
        let a = end(before, true)?;
        let b = end(pieces.get(k), false)?;
        let m = lin4(0.5, a, 0.5, b);
        set_end(k.checked_sub(1).and_then(|i| pieces.get_mut(i)), true, m);
        set_end(pieces.get_mut(k), false, m);
    }
    Ok(())
}

/// A side's targets regrouped onto the faces between `breaks` (module notes, Faces of a thin
/// band): each face's targets the pieces' rows over its interval, a piece cut where a break falls
/// inside it ([`Curve::extract_seg`], exact up to rounding), and pieces joined where a face spans
/// two of them ([`join`], raised to one degree, with a knot of multiplicity the degree at the
/// join, the shared column taken once). Where a break cuts a piece, the face after it starts on the
/// face before's end column, so the two share it bit for bit. Breaks that are the pieces' own ends
/// give the pieces back as they are.
///
/// Refused: breaks that are not increasing or do not span the pieces exactly, and a face over
/// pieces of different orders or fields (a face never holds a chain vertex or an order change: the
/// faces are cut there).
pub fn regrouped(pieces: &[PieceTargets], breaks: &[f64]) -> Result<Vec<PieceTargets>> {
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        return Err(invalid("a side with no piece"));
    };
    if breaks.first() != Some(&first.range[0])
        || breaks.last() != Some(&last.range[1])
        || breaks.windows(2).any(|w| matches!(w, [a, b] if !(a < b)))
    {
        return Err(invalid("faces that do not span the side's pieces"));
    }
    let mut out: Vec<PieceTargets> = Vec::new();
    for w in breaks.windows(2) {
        let [a, b] = [w.first(), w.get(1)].map(|x| x.copied().unwrap_or(f64::NAN));
        let here: Vec<&PieceTargets> = pieces
            .iter()
            .filter(|p| p.range[0] < b && p.range[1] > a)
            .collect();
        let Some(head) = here.first() else {
            return Err(invalid("a face over no piece"));
        };
        if here
            .iter()
            .any(|p| p.rows.len() != head.rows.len() || p.kind != head.kind)
        {
            return Err(invalid("a face over pieces of different orders or fields"));
        }
        let mut rows = Vec::new();
        for j in 0..head.rows.len() {
            let mut parts = Vec::new();
            for p in &here {
                let row = p
                    .rows
                    .get(j)
                    .ok_or_else(|| invalid("a piece without its rows"))?;
                let (lo, hi) = (a.max(p.range[0]), b.min(p.range[1]));
                parts.push(if [lo, hi] == p.range {
                    row.clone()
                } else {
                    row.extract_seg(lo, hi)?
                });
            }
            rows.push(if parts.len() == 1 {
                parts.pop().ok_or_else(|| invalid("a face over no piece"))?
            } else {
                join(parts, false)?
            });
        }
        // a break inside a piece: the face after it starts on the face before's end column
        let cut = pieces.iter().any(|p| p.range[0] < a && a < p.range[1]);
        if let (true, Some(before)) = (cut, out.last()) {
            for (row, prev) in rows.iter_mut().zip(&before.rows) {
                let end = prev.cpts().last().copied();
                if let (Some(slot), Some(end)) = (row.cpts_mut().first_mut(), end) {
                    *slot = end;
                }
            }
        }
        out.push(PieceTargets {
            range: [a, b],
            rows,
            kind: head.kind,
        });
    }
    Ok(out)
}

/// The first (`last` false) or last control point of a piece's `T_0` set to `m`.
fn set_end(t: Option<&mut PieceTargets>, last: bool, m: CPoint) {
    let Some(c) = t.and_then(|t| t.rows.first_mut()) else {
        return;
    };
    let pts = c.cpts_mut();
    let slot = if last {
        pts.last_mut()
    } else {
        pts.first_mut()
    };
    if let Some(slot) = slot {
        *slot = m;
    }
}

/// The joints of a field: where its targets would jump at order `order`, the inner knots where the
/// curve's `order`-th derivative jumps, `N^h_u`'s `order - 1`-th, `N^h_uu`'s and `N^h_us`'s values;
/// increasing, each once.
#[must_use]
pub fn joints(f: &CrossField, order: usize) -> Vec<f64> {
    if order == 0 {
        return Vec::new();
    }
    let below =
        |c: &Curve, j: usize| knots_of_multiplicity(c, (c.degree() + 1).saturating_sub(j).max(1));
    let mut at = below(&f.e, order);
    if let Some(c) = &f.n_u {
        at.extend(below(c, order - 1));
    }
    if order >= 2 {
        for c in [&f.n_uu, &f.n_us].into_iter().flatten() {
            at.extend(below(c, 0));
        }
    }
    at.sort_by(f64::total_cmp);
    at.dedup();
    at
}

/// The inner knots of a field's curve, smooth ones too; increasing, each once. Its rows hold the
/// same ones, or (sampled) knots of their own, which their maker puts where it likes.
#[must_use]
pub fn curve_knots(e: &Curve) -> Vec<f64> {
    knots_of_multiplicity(e, 1)
}

/// The side with each piece cut where its targets would jump (a circle of several rational
/// arcs is only C0 in homogeneous form at their joins, so its derivative jumps there): the
/// stretches, the vertices (a cut's free row and fade from the piece's two ends, by where it
/// lies along the piece), and the piece each stretch belongs to. At a cut the two stretches'
/// targets are made one value as at a vertex, and the rows are joined again after.
#[allow(clippy::type_complexity)]
fn stretches<'a>(
    side: &SideInput<'a>,
    orders: &[usize],
) -> Result<(Vec<Piece<'a>>, Vec<Vertex>, Vec<usize>, Vec<bool>)> {
    let mut pieces = Vec::new();
    let mut vertices = Vec::new();
    let mut owner = Vec::new();
    let mut cuts = Vec::new();
    for (i, p) in side.pieces.iter().enumerate() {
        let (Some(v0), Some(v1)) = (side.vertices.get(i), side.vertices.get(i + 1)) else {
            return Err(invalid("one vertex per piece end is needed"));
        };
        vertices.push(*v0);
        cuts.push(false);
        let [s0, s1] = p.range;
        let [u0, u1] = p.side_range;
        let own = orders
            .get(i)
            .copied()
            .ok_or_else(|| invalid("a piece without its order"))?;
        let mut at: Vec<f64> = joints(p.field, own)
            .into_iter()
            .chain(p.joints.iter().map(|[s, _]| *s))
            .filter(|&s| s > s0 && s < s1)
            .collect();
        at.sort_by(f64::total_cmp);
        at.dedup();
        if p.reversed {
            at.reverse();
        }
        let (mut s_prev, mut u_prev) = (if p.reversed { s1 } else { s0 }, u0);
        for s in at {
            let placed = p.joints.iter().find(|[x, _]| *x == s).map(|[_, u]| *u);
            let frac = match placed {
                Some(u) => (u - u0) / (u1 - u0),
                None if p.reversed => (s1 - s) / (s1 - s0),
                None => (s - s0) / (s1 - s0),
            };
            let u = placed.unwrap_or(u0 + frac * (u1 - u0));
            if !(u > u_prev && u < u1) {
                continue;
            }
            pieces.push(Piece {
                range: if p.reversed { [s, s_prev] } else { [s_prev, s] },
                side_range: [u_prev, u],
                ..*p
            });
            owner.push(i);
            vertices.push(Vertex {
                d_free: v0.d_free + (v1.d_free - v0.d_free) * frac,
                fade: v0.fade.min(v1.fade),
                bisect: None,
            });
            cuts.push(true);
            (s_prev, u_prev) = (s, u);
        }
        pieces.push(Piece {
            range: if p.reversed {
                [s0, s_prev]
            } else {
                [s_prev, s1]
            },
            side_range: [u_prev, u1],
            ..*p
        });
        owner.push(i);
    }
    if let Some(v) = side.vertices.last() {
        vertices.push(*v);
        cuts.push(false);
    }
    Ok((pieces, vertices, owner, cuts))
}

/// The Euclidean point `S` and cross derivatives `S_t`, `S_tt` at `u` from the homogeneous rows
/// `T_0..=T_k` (the quotient rule: `S = A / w`, `S_t = (A_t - w_t S) / w`,
/// `S_tt = (A_tt - 2 w_t S_t - w_tt S) / w`); a row not given reads 0. The rows carry explicit
/// weights, as [`side_targets`] gives them.
pub fn euclidean_jet(rows: &[Curve], u: f64) -> Result<[Vec3; 3]> {
    let Some(r0) = rows.first() else {
        return Err(invalid("no rows"));
    };
    let (_, hi) = r0.param_bounds();
    let side = if u >= hi { Side::Right } else { Side::Left };
    let at = |i: usize| -> Result<CPoint> {
        match rows.get(i) {
            None => Ok(CPoint::ZERO),
            Some(c) => {
                let p = c.eval_pt(u, side)?;
                if p.w == NOW {
                    return Err(invalid("a row without explicit weights"));
                }
                Ok(p)
            }
        }
    };
    let (a0, a1, a2) = (at(0)?, at(1)?, at(2)?);
    let w = a0.w;
    if !(w != 0.0 && w.is_finite()) {
        return Err(invalid("a weight of 0"));
    }
    let s0 = xyz(a0) / w;
    let s1 = (xyz(a1) - s0 * a1.w) / w;
    let s2 = (xyz(a2) - s1 * (2.0 * a1.w) - s0 * a2.w) / w;
    Ok([s0, s1, s2])
}

/// [`euclidean_jet`] in the cross parameter `x` of the surface the strip belongs to, as
/// coordinates: at a side where `x` runs against the strip's `v` (`reversed`: `v = -x`, a
/// high side of a T-spline), `S_x = -S_v` and `S_xx = S_vv`.
pub fn jet_across(rows: &[Curve], u: f64, reversed: bool) -> Result<[[f64; 3]; 3]> {
    let [s, sv, svv] = euclidean_jet(rows, u)?;
    let sx = if reversed { -sv } else { sv };
    Ok([s.to_array(), sx.to_array(), svv.to_array()])
}

#[cfg(test)]
mod tests;
