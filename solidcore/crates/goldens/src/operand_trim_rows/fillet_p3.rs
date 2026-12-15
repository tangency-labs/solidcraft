// `main` and `new` are digests without the `fillet_point_step` key, which recorded the
// retired step latch (#18916). The two shelled boxes' `main` and `new` also include the moves
// of WR-545's retired flag (every shell ends with its exact analytic edges, proved by
// goldens/tests/wr545_moved_rows_are_exact.rs); their vertex entries the exact edges move
// again are dropped. Their `main` and `new` also include the moves of WR-495's retired flag
// (the exact analytic mate, #21301; each row replayed in `goldens::wr495_rows`), which drop
// the 4v shell's vertex entry 78 as well.
// The 4v shell's `main` and `new` also include its shell mass properties under the fixed
// planar mass rule (tangency-labs/solidcore#3325): the volume and the mass move by two ulps
// (3431.893782901762 to 3431.8937829017627), the area not at all.
// `real-box-fillet1v-r3-shell-closed`'s `main` and `new` also include the moves of
// tangency-labs/solidcraft#31931's exact polar-to-NURB reading of a short arc span: two values of
// about 1e-5 (shell_geometry 423 and 567, 1.1e-12 lower) from 9.999867108536696e-6 to 9.999865966490319e-6 and
// 9.99986596649032e-6, one coordinate (436) by 1 ulp and the shell's volume and mass by 1 ulp
// (3485.9734457254963 to 3485.9734457254967); the listed moved values are unchanged.
// `real-box-fillet4v-r3-shell-closed`'s `main` and `new` include the same change's moves, none
// of them a listed moved value: eight values of about 1e-5 (shell_geometry 633, 651, 687, 723,
// 831, 903, 957 and 975) 1.14e-12 to 1.15e-12 lower, eleven coordinates by 1 or 2 ulp and the
// shell's area by 1 ulp (3457.0265241300713 to 3457.026524130071).
const ROWS: &[Row] = &[
    Row {
        case: "real-box-fillet1v-r3-shell-closed",
        main: 0xc3edf16552f725f9,
        new: 0xd988ecc30b6cb011,
        vertices: &[],
        edges: &[],
        reversed: &[],
        moved: &[
            ("shell_geometry", 43, 2e-05, 1e-5),
            ("shell_geometry", 47, 2e-05, 1e-5),
            ("shell_geometry", 51, 2e-05, 1e-5),
            ("shell_geometry", 55, 2e-05, 1e-5),
            (
                "shell_geometry",
                59,
                8.058559845150797e-05,
                4.0585598451507966e-5,
            ),
            ("shell_geometry", 61, 16.99999999999329, 16.999999999993292),
            (
                "shell_geometry",
                63,
                8.012223376799626e-05,
                4.006111688402113e-5,
            ),
            ("shell_geometry", 67, 2e-05, 1e-5),
            (
                "shell_geometry",
                71,
                8.012223376977261e-05,
                4.0061116887573894e-5,
            ),
            ("shell_geometry", 75, 2e-05, 1e-5),
            (
                "shell_geometry",
                79,
                8.058559845328433e-05,
                4.058559844973161e-5,
            ),
            ("shell_geometry", 350, 2e-05, 1e-5),
            ("shell_geometry", 368, 2e-05, 1e-5),
            ("shell_geometry", 386, 2e-05, 1e-5),
            ("shell_geometry", 404, 2e-05, 1e-5),
            ("shell_geometry", 422, 8e-05, 4e-5),
            ("shell_geometry", 440, 2e-05, 1e-5),
            ("shell_geometry", 458, 2e-05, 1e-5),
            ("shell_geometry", 476, 2e-05, 1e-5),
            ("shell_geometry", 494, 8e-05, 4e-5),
            ("shell_geometry", 512, 2e-05, 1e-5),
            ("shell_geometry", 530, 2e-05, 1e-5),
            ("shell_geometry", 548, 8e-05, 4e-5),
            ("shell_geometry", 566, 8e-05, 4e-5),
            ("shell_geometry", 584, 2e-05, 1e-5),
            ("shell_geometry", 602, 2e-05, 1e-5),
        ],
    },
    Row {
        case: "real-box-fillet4v-r3-shell-closed",
        main: 0xd6522730f78469ce,
        new: 0x9422307aaf4685bc,
        vertices: &[],
        edges: &[],
        reversed: &[],
        moved: &[
            ("shell_geometry", 66, 2.0, 1.9999999999999998),
            (
                "shell_geometry",
                67,
                8.006111688579754e-05,
                4.006111688579753e-5,
            ),
            (
                "shell_geometry",
                71,
                8.006111688579754e-05,
                4.006111688579754e-5,
            ),
            (
                "shell_geometry",
                75,
                8.058559845328433e-05,
                4.058559844973161e-5,
            ),
            (
                "shell_geometry",
                79,
                8.058559844973161e-05,
                4.058559844973161e-5,
            ),
            (
                "shell_geometry",
                83,
                8.05855984514059e-05,
                4.058559845128592e-5,
            ),
            (
                "shell_geometry",
                87,
                8.006111688224483e-05,
                4.006111688579749e-5,
            ),
            (
                "shell_geometry",
                91,
                8.058559844618788e-05,
                4.0585598447964244e-5,
            ),
            (
                "shell_geometry",
                95,
                8.012223377088284e-05,
                4.012223377110488e-5,
            ),
            (
                "shell_geometry",
                99,
                8.058559844995366e-05,
                4.0585598449953654e-5,
            ),
            (
                "shell_geometry",
                103,
                8.006111688635265e-05,
                4.006111688624165e-5,
            ),
            (
                "shell_geometry",
                107,
                8.058559845161899e-05,
                4.0585598451507966e-5,
            ),
            (
                "shell_geometry",
                111,
                8.006111688646366e-05,
                4.006111688646369e-5,
            ),
            (
                "shell_geometry",
                115,
                8.029279922531438e-05,
                4.058559845039774e-5,
            ),
            (
                "shell_geometry",
                119,
                8.006111688535345e-05,
                4.012223377110488e-5,
            ),
            (
                "shell_geometry",
                123,
                8.029279922309394e-05,
                4.029279922309394e-5,
            ),
            (
                "shell_geometry",
                127,
                8.012223376444354e-05,
                4.006111688402118e-5,
            ),
            ("shell_geometry", 560, 8e-05, 4e-5),
            ("shell_geometry", 578, 2e-05, 1e-5),
            ("shell_geometry", 596, 8e-05, 4e-5),
            ("shell_geometry", 614, 2e-05, 1e-5),
            ("shell_geometry", 632, 8e-05, 4e-5),
            ("shell_geometry", 650, 8e-05, 4e-5),
            ("shell_geometry", 668, 2e-05, 1e-5),
            ("shell_geometry", 686, 8e-05, 4e-5),
            ("shell_geometry", 704, 2e-05, 1e-5),
            ("shell_geometry", 722, 8e-05, 4e-5),
            ("shell_geometry", 740, 2e-05, 1e-5),
            ("shell_geometry", 758, 8e-05, 4e-5),
            ("shell_geometry", 776, 8e-05, 4e-5),
            ("shell_geometry", 794, 2e-05, 1e-5),
            ("shell_geometry", 812, 8e-05, 4e-5),
            ("shell_geometry", 830, 8e-05, 4e-5),
            ("shell_geometry", 848, 8e-05, 4e-5),
            ("shell_geometry", 866, 2e-05, 1e-5),
            ("shell_geometry", 884, 8e-05, 4e-5),
            ("shell_geometry", 902, 8e-05, 4e-5),
            ("shell_geometry", 920, 8e-05, 4e-5),
            ("shell_geometry", 938, 2e-05, 1e-5),
            ("shell_geometry", 956, 8e-05, 4e-5),
            ("shell_geometry", 974, 8e-05, 4e-5),
        ],
    },
];
