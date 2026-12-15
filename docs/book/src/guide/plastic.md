# Plastic parts

MODEL → CREATE lists the plastic enclosure features:

- **Boss** (`plastic.boss`): screw bosses with a hole, fillets and optional ribs.
- [**Lip / Groove**](../reference/commands.md#command-plastic.lip) raises a ridge or cuts a recess
  around an opening. Select the flat rim across the tops of the walls. The guide shows where
  to pick on a shelled box and how to size the lip.
- **Snap Fit** (`plastic.snap_fit`): a cantilever snap hook and its catch.
- **Rest** (`plastic.rest`): a pad for a part to rest on.
- **Plastic Rules** (`plastic.manage_rules`, `plastic.assign_rule`): wall thickness, draft and
  clearance per material, used as the features' defaults.

Plastic Rules are in MANAGE → RULES. Rib and web in MODEL → CREATE complete the set. These features are checked against
hand-computed geometry.
