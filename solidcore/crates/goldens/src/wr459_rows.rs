//! WR-459 (#17169): the `blend.fillet_executive_p3` rows the kept target faces move only
//! by UV trims the clean-up no longer makes.
//!
//! With the flag retired, the clean-up after filleting leaves every edge between two of
//! the target's faces alone (`boolean::merge::p1`, `CleanupRelations::kept_faces`). Main's
//! clean-up visited those edges as merge candidates and, deciding about them, built the UV
//! trims their uses lacked; it merged none of them in these rows. So the result bodies are
//! the same bodies: the same vertices, edges and faces with the same geometry, tolerances
//! and mass, and only the count of uses holding a stored UV trim (a lazily built curve,
//! `topology::edgeuse::p3::get_or_create_uv_trim_curve`, made again when a query needs it)
//! is lower on those edges. [`ROWS`] lists, per row, each edge whose count moved with main's
//! count and this run's; [`rows_move_only_by_the_trims_main_built`] runs each row, checks
//! those counts, puts main's back and finds main's committed line under the goldens
//! comparator ([`crate::golden::diff`] with the unit's floors, the check `goldens` gates
//! on). [`MAIN_LINES`] holds those lines, copied from main's golden file; each hashes to
//! its row's [`ROWS`] hash. Not to the bit: main's own run of some of these rows already
//! sits a few ulps off its committed line, in the mass properties and in one geometry block
//! (inside the same comparator, so its golden file keeps the older bits; seen on
//! `source-box-union-edge0`, where this branch with main's counts put back is main's run
//! to the bit), and last bits may differ between machines.
//! The four `sphere_diff_3cylinders` rows are not here: they keep a sphere patch boundary
//! main merged (`units::blend_fillet_executive_p3::end_to_end`, `round_definition_rows`).
//! Nor are the ten rows the offset surface's extension from its base moves (#21288, WR-458):
//! main's line before WR-459 cannot be rebuilt from them any more. Each is certified on its
//! own by `units::blend_fillet_executive_p3::wr458_certificates`, one test per row.
//! One line is not main's to the comparator in its mass properties:
//! `issue_2176_tabbed_plate_disc_wall_r0_5`'s carries the mass properties of the fixed planar
//! rule (`mass::integrator::properties`, tangency-labs/solidcore#3325), which moves its
//! near-zero centroid and product terms past the comparator by rounding (at most 1.9e-11
//! absolute, its moments being about 1e6); `certify::trim_tolerance` checks those three values
//! (`mass_properties` 3, 10 and 11) against their certified enclosure.
//! Six lines are not main's to the comparator in their geometry:
//! `corner3x2-union-inset-side-step-edges1-18-r1`, `corner3x2-union-overhang-corner-edges6-13-r1`
//! and the `stubs3-union-` rows `inset-side-step-edges16-22-r1`, `inset-side-step-edges17-22-r1`,
//! `overhang-corner-edges14-22-r1` and `overhang-corner-edges15-22-r1` carry the values of an
//! ellipse point's angle read at its nearest point (`curve::ellipse::p2::foot_angle`,
//! tangency-labs/solidcraft#24194). Each fillet corner trims a cone/plane section at its points at
//! 45 and 135 degrees, whose angles that moves by 1 to 8 ulp (both values within the points' own
//! rounding of the exact angle), and the result follows by 1e-9 to 1.5e-8 relative in the mass and
//! the geometry blocks, with one topology hash (`edges6-13`). The values are a Linux run's, as this
//! unit's last bits differ between machines; the rows' trim-count checks stay.
//! The two `issue_2176_tabbed_plate` lines carry the polar circle that spans its surface of
//! revolution's sweep interval (`surface::surf_of_revolution::p1`, #18461): `disc_wall`'s
//! centroid x and products 10 and 11, zero by the plate's mirror symmetry, move by rounding
//! (8e-18, 4.7e-14 and 7.9e-13 absolute), and `corner_arc` lists the same edges in another
//! order: the round's contact arc on the top face (edge 24) comes 19th, its uses from the top
//! face first, with the same geometry, so only the topology hash and the weighted sum of
//! geometry block 1 move. Linux values; the trim-count checks stay.
//! Nine lines carry the platform-independent maths of `cad_geom::det` (libm and det's own
//! `atan2`, tangency-labs/solidcraft#28481): the five `corner3x2-union-` rows, the two
//! `stubs3-union-` rows and both `issue_2176_tabbed_plate` rows. Their inputs move by an ulp or
//! a few, and their mass and geometry blocks follow by at most 6.4e-8 relative.
//! `corner_arc`'s geometry block 1 keeps its sum and absolute sum to the bit and moves only its
//! index-weighted sum, so it lists the same geometry in another order again. Statuses and trim
//! counts are main's. Each line is that branch's run, and the hashes come from those lines.
//! `disc_wall`'s line then carries tangency-labs/solidcraft#31931's exact polar-to-NURB reading of
//! a short arc span (the plate's disc is a surface of revolution): its three mass properties that
//! are zero by the plate's mirror symmetry (`mass_properties` 3, 10 and 11) move by rounding,
//! 3.4e-17, 2.0e-13 and 3.0e-12 absolute against moments of about 1e6 (each under one ulp of the
//! largest moment, 2.3e-10), and nothing else in the line moves past the comparator.
//! `sweep5-letter_g-e1-r1.0` also moves one edge's end parameter by 5.7e-6, and its samples with
//! it, since tangency-labs/solidcraft#36172, and holds one face at the body's 1e-5 where main's
//! line has 4e-5 ([`SLID`]). The test puts main's values back there too, and
//! [`the_slid_edge_is_where_mains_was`] shows that the edge is where it was.
//! `issue_2176_tabbed_plate_disc_wall_r0_5`'s three mass properties that are zero by the plate's
//! mirror symmetry move by rounding once more ([`MIRROR_ZEROS`]).

use std::collections::BTreeMap;

use serde_json::Value;

use crate::case::{repo_root, CaseContext};
use crate::golden_format1::{diff, encode};
use crate::output::Output;
use crate::rng::fnv1a64;
use crate::UnitDiff;

/// The unit.
const UNIT: &str = "blend.fillet_executive_p3";

/// Main's committed lines of the [`ROWS`] rows (`crates/goldens/expected` at 77f72628af,
/// before this change re-blessed them), one per line, sorted by case.
const MAIN_LINES: &str = include_str!("wr459_rows/main_lines.jsonl");

/// Generated cases per unit, as `goldens` runs them (`main.rs` `DEFAULT_SEEDS`).
const SEEDS: usize = 16;

/// One row: case, the hash of main's committed line (its golden file at 77f72628af, the
/// line in [`MAIN_LINES`]; [`record`]), and per
/// moved edge `(edge, main's stored-trim count, this run's)`.
type Row = (&'static str, u64, &'static [(usize, u8, u8)]);

/// The rows the keep moves, besides the four sphere rows: every other row of the unit
/// is main's to the bit (the unit's golden file).
const ROWS: &[Row] = &[
    (
        "corner3x2-union-inset-side-step-edges1-18-r1",
        0xcf59_6b2d_bfe2_7c63,
        &[
            (17, 2, 0),
            (19, 2, 1),
            (20, 2, 0),
            (21, 2, 0),
            (25, 2, 1),
            (26, 2, 1),
            (29, 2, 1),
        ],
    ),
    (
        "corner3x2-union-inset-side-step-edges12-17-r1",
        0x8297_ae5e_6e56_93bd,
        &[
            (17, 2, 0),
            (18, 2, 1),
            (19, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 0),
            (23, 2, 0),
            (29, 2, 1),
        ],
    ),
    (
        "corner3x2-union-inset-side-step-edges13-19-r1",
        0x7ec4_e346_d8e6_8189,
        &[
            (5, 2, 1),
            (11, 2, 1),
            (18, 2, 0),
            (19, 2, 1),
            (20, 2, 1),
            (23, 2, 1),
        ],
    ),
    (
        "corner3x2-union-inset-side-step-edges14-27-r1",
        0xd818_2ef2_cb0f_51eb,
        &[
            (5, 2, 1),
            (10, 2, 1),
            (11, 2, 1),
            (12, 2, 1),
            (16, 2, 1),
            (20, 2, 1),
            (21, 2, 0),
            (22, 2, 0),
            (25, 2, 1),
        ],
    ),
    (
        "corner3x2-union-inset-side-step-edges15-19-r1",
        0x3b6f_31c5_cc0a_dab2,
        &[
            (17, 2, 1),
            (20, 2, 0),
            (21, 2, 0),
            (22, 2, 0),
            (23, 2, 1),
            (24, 2, 1),
            (25, 2, 1),
        ],
    ),
    (
        "corner3x2-union-inset-side-step-edges15-27-r1",
        0x0a41_7dbc_55cc_7433,
        &[
            (15, 2, 1),
            (17, 2, 1),
            (18, 2, 0),
            (19, 2, 0),
            (20, 2, 0),
            (23, 2, 1),
            (25, 2, 1),
        ],
    ),
    (
        "corner3x2-union-overhang-corner-edges6-12-r1",
        0xba91_7ae9_4523_cdd2,
        &[
            (10, 2, 1),
            (15, 2, 1),
            (16, 2, 0),
            (17, 2, 0),
            (18, 2, 0),
            (19, 2, 1),
            (20, 2, 0),
            (21, 2, 0),
            (22, 2, 1),
            (23, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "corner3x2-union-overhang-corner-edges6-13-r1",
        0x18ab_f8d4_ce5b_ae0d,
        &[
            (11, 2, 1),
            (12, 2, 1),
            (16, 2, 0),
            (17, 2, 1),
            (18, 2, 0),
            (19, 2, 1),
            (20, 2, 0),
            (21, 2, 0),
            (22, 2, 1),
            (23, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "corner3x2-union-overhang-front-edges15-22-r1",
        0xe724_6223_8133_7bc8,
        &[(16, 2, 1), (17, 2, 0), (21, 2, 1), (23, 2, 1)],
    ),
    (
        "corner3x2-union-overhang-front-edges15-24-r1",
        0xfd74_c3ad_7ab2_636e,
        &[
            (17, 2, 0),
            (18, 2, 0),
            (19, 2, 0),
            (20, 2, 1),
            (22, 2, 1),
            (25, 2, 1),
        ],
    ),
    (
        "issue_2176_tabbed_plate_corner_arc_r0_5",
        0x0635_18ad_e798_beb3,
        &[(0, 2, 1), (2, 2, 1), (8, 2, 1), (9, 2, 1)],
    ),
    (
        "issue_2176_tabbed_plate_disc_wall_r0_5",
        0xb6f2_38d9_fef6_3ac8,
        &[
            (1, 2, 1),
            (2, 2, 1),
            (4, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (16, 2, 1),
        ],
    ),
    (
        "source-box-union-edge0",
        0x36a0_fd57_d902_5ecb,
        &[(0, 2, 1), (8, 2, 1)],
    ),
    (
        "source-box-union-edge1",
        0xb477_67ea_a229_21c9,
        &[
            (1, 2, 1),
            (4, 2, 1),
            (5, 2, 1),
            (6, 2, 1),
            (10, 2, 1),
            (14, 2, 1),
            (16, 2, 1),
        ],
    ),
    (
        "source-box-union-edge10",
        0x156a_38c2_3e62_ecc0,
        &[(1, 2, 1), (3, 2, 1), (6, 2, 1), (9, 2, 1), (10, 2, 1)],
    ),
    (
        "source-box-union-edge14",
        0x2e9d_a59b_ea4c_4e4d,
        &[
            (2, 2, 1),
            (5, 2, 1),
            (6, 2, 1),
            (7, 2, 1),
            (11, 2, 1),
            (14, 2, 1),
            (16, 2, 1),
        ],
    ),
    (
        "source-box-union-edge2",
        0x5f04_6c3d_d3f2_cf72,
        &[
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (10, 2, 1),
            (11, 2, 0),
            (12, 2, 1),
        ],
    ),
    (
        "source-box-union-edge5",
        0x9ced_3349_fbff_ef63,
        &[
            (1, 2, 1),
            (2, 2, 1),
            (4, 2, 1),
            (6, 2, 1),
            (8, 2, 0),
            (9, 2, 0),
            (10, 2, 1),
            (11, 2, 0),
            (12, 2, 1),
        ],
    ),
    (
        "source-box-union-edge7",
        0x23f9_a3ac_3711_7d26,
        &[
            (0, 2, 1),
            (1, 2, 1),
            (3, 2, 1),
            (6, 2, 1),
            (8, 2, 0),
            (10, 2, 0),
            (11, 2, 0),
            (13, 2, 0),
            (14, 2, 1),
            (15, 2, 1),
        ],
    ),
    (
        "source-file-l_shaped_box-edge12",
        0x6c8d_b11f_b913_0b14,
        &[(4, 2, 1), (12, 2, 1), (16, 2, 1)],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge12-r0.5",
        0x9783_2b20_b953_a877,
        &[
            (14, 2, 1),
            (15, 2, 0),
            (16, 2, 1),
            (17, 2, 0),
            (18, 2, 1),
            (19, 2, 0),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (26, 2, 1),
            (28, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge12-r1.0",
        0x50fe_50c2_fe0c_99ea,
        &[
            (14, 2, 1),
            (15, 2, 0),
            (16, 2, 1),
            (17, 2, 0),
            (18, 2, 1),
            (19, 2, 0),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (26, 2, 1),
            (28, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge12-r2.0",
        0xf259_0048_447f_e80e,
        &[
            (14, 2, 1),
            (15, 2, 0),
            (16, 2, 1),
            (17, 2, 0),
            (18, 2, 1),
            (19, 2, 0),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (26, 2, 1),
            (28, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge13-r0.5",
        0x123b_e06a_cf5c_5d67,
        &[
            (13, 2, 1),
            (17, 2, 1),
            (18, 2, 1),
            (19, 2, 0),
            (20, 2, 1),
            (21, 2, 0),
            (22, 2, 1),
            (23, 2, 1),
            (24, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge13-r1.0",
        0x2f2f_44e4_4a0a_73c6,
        &[
            (13, 2, 1),
            (17, 2, 1),
            (18, 2, 1),
            (19, 2, 0),
            (20, 2, 1),
            (21, 2, 0),
            (22, 2, 1),
            (23, 2, 1),
            (24, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge13-r2.0",
        0x231e_479c_fddc_184a,
        &[
            (13, 2, 1),
            (16, 2, 0),
            (17, 2, 1),
            (18, 2, 0),
            (19, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (24, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge14-r0.5",
        0xff45_b971_7aa2_9c97,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (15, 2, 1),
            (16, 2, 0),
            (18, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (25, 2, 1),
            (26, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge14-r1.0",
        0x2579_9258_b9b9_1e43,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (15, 2, 1),
            (16, 2, 0),
            (18, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (25, 2, 1),
            (26, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge14-r2.0",
        0x2549_0c6e_167d_2757,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (15, 2, 1),
            (16, 2, 0),
            (18, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (25, 2, 1),
            (26, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge16-r0.5",
        0x9e09_ee09_c173_fbfe,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (13, 2, 1),
            (17, 2, 0),
            (18, 2, 0),
            (19, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (23, 2, 1),
            (26, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge16-r1.0",
        0xb170_52c6_e3aa_471e,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (13, 2, 1),
            (17, 2, 0),
            (18, 2, 0),
            (19, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (23, 2, 1),
            (26, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge16-r2.0",
        0x7fe3_2495_fe35_f4f1,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (13, 2, 1),
            (17, 2, 0),
            (18, 2, 0),
            (19, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (23, 2, 1),
            (26, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge17-r0.5",
        0x67cd_ee6a_7625_99d8,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (17, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (25, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge17-r1.0",
        0xc244_a6d1_f0fe_2b2a,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (17, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (25, 2, 1),
            (28, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge17-r2.0",
        0x78ec_5571_f4f6_33f6,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (17, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
            (25, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge19-r0.5",
        0x7354_59db_c851_e005,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (13, 2, 1),
            (19, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (28, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge19-r1.0",
        0x578f_566c_f428_c513,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (13, 2, 1),
            (19, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge19-r2.0",
        0x390f_a71c_85ba_5086,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (13, 2, 1),
            (19, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge9-r0.5",
        0x4d2f_fc43_ad0b_5b2b,
        &[
            (15, 2, 0),
            (16, 2, 0),
            (17, 2, 1),
            (19, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge9-r1.0",
        0x3018_061e_99dc_0da3,
        &[
            (15, 2, 0),
            (16, 2, 0),
            (17, 2, 1),
            (19, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
        ],
    ),
    (
        "stubs3-overhang-union-nx1-multi-neighbour-end-face-edge9-r2.0",
        0xed5f_55d0_7ab3_b115,
        &[
            (15, 2, 0),
            (16, 2, 0),
            (17, 2, 1),
            (19, 2, 1),
            (20, 2, 1),
            (21, 2, 1),
            (22, 2, 1),
        ],
    ),
    (
        "stubs3-union-inset-side-step-edges13-15-r1",
        0x0115_c889_84f0_7696,
        &[
            (5, 2, 1),
            (11, 2, 1),
            (15, 2, 1),
            (19, 2, 0),
            (20, 2, 0),
            (21, 2, 0),
            (22, 2, 0),
            (23, 2, 0),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-union-inset-side-step-edges16-17-r1",
        0x976f_eb11_b30c_c41b,
        &[
            (13, 2, 0),
            (20, 2, 0),
            (21, 2, 0),
            (22, 2, 0),
            (23, 2, 0),
            (24, 2, 0),
            (25, 2, 1),
        ],
    ),
    (
        "stubs3-union-inset-side-step-edges16-18-r1",
        0x4a9f_35f8_88ef_dfe3,
        &[
            (3, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (13, 2, 0),
            (15, 2, 1),
            (17, 2, 0),
            (18, 2, 0),
            (19, 2, 0),
            (24, 2, 0),
            (25, 2, 0),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-union-inset-side-step-edges16-22-r1",
        0x80eb_0027_962c_a1eb,
        &[
            (14, 2, 1),
            (19, 2, 1),
            (20, 2, 0),
            (21, 2, 0),
            (22, 2, 1),
            (23, 2, 0),
            (24, 2, 1),
        ],
    ),
    (
        "stubs3-union-inset-side-step-edges17-22-r1",
        0xe1d0_8dec_0679_df33,
        &[(13, 2, 1), (21, 2, 1), (22, 2, 1), (23, 2, 1), (24, 2, 0)],
    ),
    (
        "stubs3-union-overhang-corner-edges12-13-r1",
        0x2c1d_dde1_4b5c_7a30,
        &[
            (11, 2, 1),
            (12, 2, 1),
            (13, 2, 1),
            (16, 2, 1),
            (17, 2, 0),
            (18, 2, 0),
            (19, 2, 0),
            (20, 2, 1),
            (21, 2, 0),
            (22, 2, 0),
            (23, 2, 1),
            (24, 2, 1),
            (26, 2, 1),
            (27, 2, 1),
        ],
    ),
    (
        "stubs3-union-overhang-corner-edges14-22-r1",
        0xa7fa_f295_5ec3_26a8,
        &[
            (2, 2, 1),
            (3, 2, 1),
            (6, 2, 1),
            (10, 2, 1),
            (12, 2, 1),
            (16, 2, 0),
            (17, 2, 0),
            (21, 2, 1),
            (22, 2, 1),
            (24, 2, 1),
            (28, 2, 1),
        ],
    ),
    (
        "stubs3-union-overhang-corner-edges15-22-r1",
        0x6a0b_8e9a_01cc_81cf,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (13, 2, 1),
            (16, 2, 0),
            (17, 2, 0),
            (21, 2, 1),
            (22, 2, 1),
            (24, 2, 1),
            (28, 2, 1),
        ],
    ),
    (
        "stubs3-union-overhang-front-edges14-22-r1",
        0x8365_2826_1af8_caa1,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (14, 2, 1),
            (15, 2, 0),
            (20, 2, 1),
            (23, 2, 1),
            (28, 2, 1),
        ],
    ),
    (
        "stubs3-union-overhang-front-edges15-16-r1",
        0x0205_e348_ab1b_24a4,
        &[
            (6, 2, 1),
            (7, 2, 1),
            (8, 2, 1),
            (9, 2, 1),
            (12, 2, 1),
            (13, 2, 1),
            (16, 2, 0),
            (17, 2, 0),
            (18, 2, 0),
            (19, 2, 1),
            (21, 2, 1),
            (24, 2, 1),
            (26, 2, 1),
        ],
    ),
    (
        "sweep5-letter_g-e1-r1.0",
        0xd072_7ce2_51cb_460c,
        &[(14, 2, 1), (24, 2, 1), (27, 2, 1)],
    ),
];

/// The row whose mass properties at these places are zero by its body's mirror symmetry, so
/// their digits are rounding: each may move by an ulp of the row's largest moment (1.3e6).
const MIRROR_ZEROS: (&str, [usize; 3]) = ("issue_2176_tabbed_plate_disc_wall_r0_5", [3, 10, 11]);

/// The row with an edge whose parameters end elsewhere on the same line, and that edge's place.
const SLID: (&str, usize) = ("sweep5-letter_g-e1-r1.0", 0);

/// Main's values of the [`SLID`] edge that moved, as (index in `result_geometry`, value): the
/// end of its interval, then the x and y of its three samples (at 0.17, 0.37 and 0.83 of the
/// interval; z is 0). The last is a face's tolerance.
const SLID_MAINS: [(usize, f64); 8] = [
    (90, -8.724_452_240_174_625),
    (93, 3.895_679_346_377_588),
    (94, 14.236_393_895_920_601),
    (97, -1.972_328_922_874_619),
    (98, 12.423_288_869_400_126),
    (101, -0.847_998_455_009_424),
    (102, 0.919_490_750_689_220_5),
    (880, 4e-5),
];

/// The [`SLID`] edge is where main's was: main's samples lie on this run's curve, it ends at a
/// vertex within that vertex' tolerance, and it lies on both of its faces far within its own.
#[test]
fn the_slid_edge_is_where_mains_was() {
    use solidcore::topology::{brep::p1, edge};
    let mut k = crate::runner_kernel();
    let b = crate::units::blend_fillet_executive_p3::result_body_of(&mut k, SLID.0);
    let e = p1::edges(&b, None).unwrap()[SLID.1];
    let rec = b.edge(e).unwrap();
    let curve = rec.curve.as_ref().unwrap();
    let end = rec.interval.max();
    let main_end = SLID_MAINS[0].1;
    assert!((end - main_end).abs() < 1e-5, "{end} {main_end}");
    for xy in SLID_MAINS[1..7].chunks(2) {
        let p = solidcore::math::Point3::new(xy[0].1, xy[1].1, 0.0);
        let at = solidcore::query::api_queries::curve_closest_point(&k, curve, p).unwrap();
        let off = at.closest.point.distance(p);
        assert!(off < 1e-8, "main's sample {p:?} is {off:e} off this curve");
    }
    let near = |p: solidcore::math::Point3| {
        p1::vertices(&b, None)
            .unwrap()
            .into_iter()
            .map(|v| b.vertex(v).unwrap())
            .map(|v| (v.point.distance(p), v.tolerance))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
    };
    let (gap, tol) = near(curve.evaluate_point(&k, end).unwrap());
    assert!(gap <= tol, "its end is {gap:e} from its vertex");
    let faces = edge::faces(&b, e, None).unwrap();
    assert_eq!(faces.len(), 2);
    for f in faces {
        let surface = b.face(f).unwrap().surface.as_ref().unwrap();
        for i in 0..=40 {
            let p = curve
                .evaluate_point(&k, rec.interval.evaluate(f64::from(i) / 40.0))
                .unwrap();
            let at = solidcore::query::api_queries::surface_closest_point(&k, surface, p).unwrap();
            let gap = at.closest.point.distance(p);
            assert!(gap < 1e-8, "the edge is {gap:e} off a face");
        }
    }
}

/// Each edge's index in `result_geometry` of its stored-trim count
/// (`util::primitive::append`: per vertex its point and tolerance; per edge its tolerance,
/// interval, whether it has a curve and then three samples, its use count and the count
/// of uses holding a trim).
fn trim_count_at(g: &[f64], vertices: usize, edges: usize) -> Vec<usize> {
    let mut i = 4 * vertices;
    let mut at = Vec::with_capacity(edges);
    for _ in 0..edges {
        let has_curve = g[i + 3] == 1.0;
        i += 4;
        if has_curve {
            for _ in 0..3 {
                i += if g[i] == 0.0 { 4 } else { 1 };
            }
        }
        at.push(i + 1);
        i += 2;
    }
    at
}

/// The case's output.
fn run(u: &dyn UnitDiff, name: &str) -> Output {
    let ctx = CaseContext {
        root: repo_root(),
        seeds: SEEDS,
    };
    let case = u
        .cases(&ctx)
        .unwrap()
        .into_iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no case {name}"));
    u.run_rust(&case)
        .unwrap_or_else(|e| panic!("{name}: {e:?}"))
}

fn unit() -> Box<dyn UnitDiff> {
    crate::registry()
        .into_iter()
        .find(|u| u.id() == UNIT)
        .unwrap_or_else(|| panic!("no unit {UNIT}"))
}

/// Each [`ROWS`] row: every listed edge holds this run's count, lower than main's, and
/// with main's counts put back the row agrees with main's committed line under the goldens
/// comparator (and main's end of the one [`SLID`] edge): the topology, the integers and the error fields exactly, every vertex, edge
/// and face sample and tolerance and the mass properties within the comparator's rounding.
/// So nothing but those counts moved beyond rounding.
#[test]
fn rows_move_only_by_the_trims_main_built() {
    let mut names: Vec<_> = ROWS.iter().map(|r| r.0).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), ROWS.len(), "a row listed twice");
    let u = unit();
    let floors = u.abs_floors();
    let main = main_lines();
    assert_eq!(main.len(), ROWS.len(), "a main line per row");
    let mut failures = Vec::new();
    for &(name, main_hash, edges) in ROWS {
        let (raw, line) = main
            .get(name)
            .unwrap_or_else(|| panic!("{name}: no main line"));
        assert_eq!(fnv1a64(raw), main_hash, "{name}: not main's committed line");
        let mut out = run(u.as_ref(), name);
        let counts = out.ints["api_status_vertex_edge_face_counts"].clone();
        let (nv, ne) = (counts[1] as usize, counts[2] as usize);
        let g = out.values.get_mut("result_geometry").unwrap();
        let at = trim_count_at(g, nv, ne);
        for &(e, main, now) in edges {
            assert!(now < main, "{name}: edge {e} listed as not lowered");
            if g[at[e]] != f64::from(now) {
                failures.push(format!(
                    "{name}: edge {e} holds {} trims, not {now}",
                    g[at[e]]
                ));
            }
            g[at[e]] = f64::from(main);
        }
        if name == SLID.0 {
            for (i, main) in SLID_MAINS {
                // the values, or a tolerance that got smaller
                let near = (g[i] - main).abs() < 1e-5 || (i == 880 && g[i] == 1e-5);
                if !near {
                    failures.push(format!("{name}: value {i} is {}, not near {main}", g[i]));
                }
                g[i] = main;
            }
        }
        if name == MIRROR_ZEROS.0 {
            let mass = out.values.get_mut("mass_properties").unwrap();
            for i in MIRROR_ZEROS.1 {
                let main = line["values"]["mass_properties"][i].as_f64().unwrap();
                if (mass[i] - main).abs() > 2.4e-10 {
                    failures.push(format!("{name}: moment {i} is {}, not {main}", mass[i]));
                }
                mass[i] = main;
            }
        }
        if let Some(c) = diff(line, &encode(name, &out), floors) {
            failures.push(format!("{name}: not main's line with main's trims: {c:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Main's committed line of each [`ROWS`] row, by case: the raw text and its value.
fn main_lines() -> BTreeMap<String, (String, Value)> {
    MAIN_LINES
        .lines()
        .map(|raw| {
            let line: Value = serde_json::from_str(raw).unwrap();
            let name = line["case"].as_str().unwrap().to_string();
            (name, (raw.to_string(), line))
        })
        .collect()
}
