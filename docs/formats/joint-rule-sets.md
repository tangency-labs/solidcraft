# Joint plate rule sets

A company rule set is a built-in joint plate rule set made stricter to match a fabrication shop:
bigger edge distances and spacings, only the bolts and plate thicknesses it stocks, and no
punched holes if it doesn't punch. Rule-set files carry company sets between people and
machines: Export… in the Fabrication Rules window writes your company sets to a file, and
Import… adds a file's sets to yours. Files are read only from local files you choose;
SolidCraft never fetches one.

A rule set is a fabrication aid, not a design check: it keeps hole spacing, bolts and stock
within a shop's practice and the standard's detailing limits, and says nothing about whether a
joint is strong enough. The built-in sets it tightens (Eurocode, AISC, AS and Timber) are drafts until
their values are signed off against the current editions of the standards.

## JSON (version 1)

```json
{
  "format": "solidcraft-joint-rules",
  "version": 1,
  "sets": [
    {
      "name": "Acme Fab",
      "base": "eurocode",
      "edge_factor": 1.1,
      "pitch_factor": 1.25,
      "bolts": ["M16", "M20", "M24"],
      "thicknesses": [8, 10, 12, 15],
      "punching": false,
      "edition": "EN 1993-1-8:2005 + EN 1090-2:2018"
    }
  ]
}
```

- `format` must be `solidcraft-joint-rules`. `version` must be 1; left out, it is 1.
- `sets` lists at most 64 sets. Every set needs every field but `edition`.
- `name` is 1 to 128 characters, without spaces at either end, control characters or text
  direction marks. Names are unique, ignoring case.
- `base` is the built-in set it tightens: `eurocode` (EN 1993-1-8 and EN 1090-2), `aisc` (AISC
  360-22 and AWS D1.1), `as` (AS 4100 and AS/NZS 5131) or `timber` (EN 1995-1-1, for plates on
  timber). The None set has no limits to tighten.
- `edge_factor` scales the base set's least edge and end distances (under `timber` the end
  distances a₃, the side distance a₄ and a plywood plate's edges); `pitch_factor` its least
  pitch, gauges and staggered hole spacing (under `timber` a₁ and a₂). Each is a number from 1 to 5: a company set can
  only be stricter. The greatest pitch and edge distance are not changed.
- `bolts` lists the bolts allowed, once each, from the base set's bolts. `eurocode` and `as` take
  M12, M14, M16, M18, M20, M22, M24, M27, M30 and M36. `aisc` takes the metric bolts of AISC
  360-22 Table J3.3M (M12, M16, M20, M22, M24, M27, M30 and M36: not M14 or M18) and the inch
  bolts `1/2 in`, `5/8 in`, `3/4 in`, `7/8 in`, `1 in`, `1-1/8 in`, `1-1/4 in`, `1-3/8 in` and
  `1-1/2 in`. `timber` takes its wood screws `4 mm`, `5 mm`, `6 mm`, `8 mm`, `10 mm` and `12 mm`
  and the bolts M12 to M36. `thicknesses` lists the plate thicknesses allowed in mm, once each, at most 64, each
  over 0 and at most 1000. An empty list allows any.
- `punching` is whether holes may be punched (where the base set allows it at all).
- `edition` is the base set's edition when the file was written, for the reader. It is text of
  at most 128 characters without control characters, and import ignores it: a set takes the
  built-in set's current edition. A plate keeps the numbers and edition it was made with.

## What is refused

A file is checked before any set of it is used, and one bad set refuses the whole file. It is
refused, with a message naming the set (by its place in the file and its name) and the field,
when it is over 256 KiB or 64 sets, is not valid JSON, has another `format` or `version`, has a
field this version does not know (in the file or in a set), lacks a field, has a factor outside
1 to 5, a bolt not in its base set's list or listed twice, a thickness outside its bounds or
listed twice, more than 64 thicknesses, a base other than `eurocode`, `aisc`, `as` or `timber`, a name
outside its bounds, or two sets whose names differ only in case.

Importing never changes a company set you already have: a set in the file with the same name
(ignoring case) is left out and named.
