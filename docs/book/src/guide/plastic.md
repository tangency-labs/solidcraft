# Plastic parts

MODEL → CREATE lists the plastic enclosure features:

- **Boss** (`plastic.boss`): screw bosses with a hole, fillets and optional ribs.
- [**Lip / Groove**](../reference/commands.md#command-plastic.lip) raises a ridge or cuts a recess
  around an opening. Select the flat rim across the tops of the walls. The guide shows where
  to pick on a shelled box and how to size the lip.
- **Snap Fit** (`plastic.snap_fit`): a cantilever snap hook and its catch.
- **Rest** (`plastic.rest`): a pad for a part to rest on.
- **Core and Cavity** (`plastic.core_cavity`): the two halves of a mold round a part. A box of
  stock is cut at a flat parting plane and the part's shape is taken out of both halves. The
  cavity is the half the pull points to, the core is the other one, and the part stays as it is.
  What fills the inside of a lid or a box that stands on the plane goes with the half it stands on.
  A warning names the faces the mold would lock on.
- **Plastic Rules** (`plastic.manage_rules`, `plastic.assign_rule`): wall thickness, draft and
  clearance per material, used as the features' defaults.

Plastic Rules are in MANAGE → RULES. Rib and web in MODEL → CREATE complete the set. These features are checked against
hand-computed geometry.

## Lip / Groove

A lip is a thin band raised along the rim of an open case. The groove is the matching band cut
into the rim of the other half. Put together, the lip sits in the groove, so the two halves line
up and close tightly.

### Where to pick

Lip works only on a **rim**: the flat face at the top of a case's walls, with the outside edge
of the case round it and the opening into the case inside it. A solid box has no rim yet, because
its top face has no opening. Make one with **Shell** first:

1. Make the case, for example a **Box** 80 × 50 × 30.
2. Run **Shell** (MODEL → MODIFY) on the top face, 2 thick. The top face is removed, and the
   walls left standing are 2 thick. Their tops form the rim: a flat ring 2 wide, the 80 × 50
   outline outside and the 76 × 46 opening inside.
3. Run **Lip / Groove** and pick that ring.

Lip refuses other faces and says why:

| What you pick | Why Lip refuses it |
|---|---|
| The top of a solid box | It has no opening: Shell a face open first. |
| A face whose inner edges are where other features stand on it, not an opening | There is no cavity under it: Shell a face open, then pick that rim. |
| A face with several openings of about the same size, such as a plate full of holes | No single opening is the case's: Shell one cavity, or pick a rim round one opening. |

The rim must be a plain ring, with no hole through it. A screw hole in the top of a wall makes
Lip refuse the rim ("the face must have an outer and one inner loop"), so add the lip or groove
before such holes.

### Sizing

- **Type** is **Lip**, a raised band, or **Groove**, a band cut into the rim.
- **Width** is how wide the band is, measured across the rim from the edge it runs along.
  **Rim Edge** chooses that edge: **Inside** (the default), at the opening, or **Outside**, at
  the case's outer face. Keep the width under the wall thickness, so that some rim is left beside
  the band. For a groove, keep the width plus its clearance under the wall thickness.
- **Height** is how far a lip stands up from the rim, or how deep a groove is cut.
- **Clearance** (`gap` in scripts) shows only for a groove. It lets the lip slide in: the groove
  is that much wider *and* that much deeper than the width and height you give. Left empty, it
  is the clearance of the body's Plastic Rule, or of the active rule when the body has none of
  its own; with neither, it is 0.

The case above, with a lip 1 wide and 2 high on the inside edge: the band runs round the
76 × 46 opening, out to 78 × 48. It adds (78 × 48 − 76 × 46) × 2 = 496 mm³ to the case.

The matching lid is a box 80 × 50 × 10, shelled 2 thick on its top face. Give it a **groove**,
1 wide and 2 high, with a clearance of 0.2. The cut is 1.2 wide, out to 78.4 × 48.4, and 2.2 deep:
it removes (78.4 × 48.4 − 76 × 46) × 2.2 = 656.832 mm³ from the lid. Turned over onto the case,
the lid's groove takes the lip with 0.2 to spare in width and in depth.
