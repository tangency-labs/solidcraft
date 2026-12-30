# STEP AP242 Edition 4: a fold and a reversed triangle

Two triangles can keep their areas when one folds or its corners change order.
Check how they traverse their shared edge before interpreting the angle between
their normals. A reversed flat triangle would otherwise look like a 180° fold.

The [reader test](../../solidcore/crates/solidcore-step/src/tessellated_tests.rs)
`a_fold_and_reversed_winding_stay_distinct_after_reindexing` reads the original
mesh before repair. The test itself follows the pair in the Part 21 records.
The example omits the product and report representations. It tests geometry and
indexing only. SolidCraft does not import or export a quality report here.

## Reproduce the geometry

In millimetres, take A = (0, 0, 0), B = (10, 0, 0), C = (10, 10, 0) and
D = (0, 10, 0). The first triangle ABC traverses the diagonal from C to A.
Each triangle has area 50 mm² in every case.

| Case | Second triangle | Shared edge on the second triangle | Expected check |
| --- | --- | --- | --- |
| Flat | ACD | A → C | 0°, below the test threshold |
| Folded | ACD′ | A → C | 60°, above the test threshold |
| Reversed | CAD | C → A | Inconsistent winding |

Rotate D by 60° about AC. Its distance from the axis is √50. Its in-plane
offset from the midpoint halves, giving D′ = (2.5, 7.5, √37.5). The ordered
cross products are (0, 0, 100) and (10√37.5, −10√37.5, 50). Both have length
100 and their dot product is 5,000, so the cosine is ½. The test uses 30°
as a local threshold. AP242 does not prescribe that value.

## Identify the pair in the file

In the [Edition 4 schema][iso], [`adjacent_triangle_pair`][pair] inherits its
first triangle number and base face from [`triangulated_face_element`][face].
The numbers select two distinct, one-based rows of the **same face's**
triangle list. Check the shared edge separately. The range and distinctness
rules alone cannot prove adjacency.

The example uses `ADJACENT_TRIANGLE_PAIR('',1,#2,2)`. Face `#2` has an empty
`pnindex`, so its [corner indices][face] select [coordinates][coords] directly.
With rows A, B, C, D the triangles are (1,2,3) and (1,3,4). With rows D, C, A, B
they become (3,4,2) and (3,2,1). The pair still names rows 1 and 2. Splitting
along BD instead gives BCD and BDA under the same row numbers. Reusing the
old finding would require a verified correspondence to the new geometry.

## Map the two checks

The links below point to the [NIST-hosted EXPRESS snapshot][snapshot] (N11521).
They identify the records to inspect when evaluating an exchange file.

- [`abrupt_normal_change_of_adjacent_triangles`][fold] uses a numerical test with a
  `positive_plane_angle_measure`. Its threshold is a [lower value limit][limit]
  of the same measure type. Keep the angular unit explicit. The flat case is
  a geometric control. Zero cannot be stored as a [positive angle][positive].
- [`inconsistent_normals_of_adjacent_triangles`][winding] uses a logical test
  and a `boolean_value`. The measured value and the inspection result's
  [judgement] are separate.
- For a detailed [instance report][report], follow `inspection_result` to the
  [triangulated shape result][result] and its `criterion_inspected`. Follow
  `inspected_instances` to the [item] carrying the representative measured value.
  For either criterion, the [element type check][check] expects one
  `tsdq_inspection_element` in the item's `inspected_elements`. The
  [relationship] has that element on its **related** end and the triangle
  pair on its **relating** end. Two loose triangle numbers would lose the face.

[iso]: https://standards.iso.org/iso/ts/10303/-442/ed-7/tech/express/mim_lf.exp
[snapshot]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L1-L26
[pair]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L7903-L7909
[face]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L36606-L36622
[coords]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L35434-L35443
[fold]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L7600-L7611
[limit]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L31851-L31855
[positive]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L5721-L5724
[winding]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L20407-L20414
[judgement]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L13364-L13367
[report]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L13308-L13345
[result]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L7448-L7470
[item]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L7097-L7107
[check]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L51137-L51155
[relationship]: https://github.com/usnistgov/UUID/blob/aedcd2202684429c3330e29e53d964cc54f1186e/ap242_schema/mim_lf.exp#L36657-L36678
