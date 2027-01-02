# Weld libraries

A weld library is a small JSON file of your own welding procedures and fillers. SolidCraft keeps
yours in your settings folder as `weld-library.json` once you enter the first one
(`weld.library.set`); it ships none. `weld.library.export` writes it as a file to share and
`weld.library.import` takes one in. Files are read only from where you say; SolidCraft never
fetches one. A design keeps its own copy of each procedure it uses.

## JSON (versions 1 to 3)

The procedure below is made up.

```json
{
  "format": "solidcraft-weld-library",
  "version": 1,
  "procedures": [
    {
      "number": "WPS-017",
      "wpqr": "WPQR-9",
      "cover": {
        "processes": ["135"],
        "weld_kinds": ["fillet"],
        "positions": ["PA", "PB"],
        "materials": ["S355"],
        "thickness_mm": {"min": 3, "max": 12}
      },
      "filler": {"designation": "ISO 14341-A G 3Si1", "form": "wire", "diameter_mm": 1.2},
      "preheat": "min 100 °C",
      "interpass": "max 250 °C",
      "runs": [{"run": "1", "process": "135", "current": "180 to 220 A", "voltage": "22 to 24 V"}],
      "quality": "ISO 5817-C"
    }
  ],
  "fillers": [
    {"designation": "ISO 14341-A G 3Si1", "form": "wire", "product": "Made Up 70", "density": 7850}
  ]
}
```

- `format` must be `solidcraft-weld-library` and `version` 1, or 3 for a file with `origins` (below).
- `procedures` and `fillers` may each be left out. A procedure needs its `number`, a filler its
  `designation`; each is in the file once. All other fields are optional:
  `engine.describe` on `weld.library.set` lists them with their lengths.
- `thickness_mm`, `outside_diameter_mm` and `diameter_mm` are millimetres, `density` kg/m³. Every
  other value is one plain line, in your own words: SolidCraft derives nothing from it. `preheat`
  and `interpass` each take up to 64 UTF-8 bytes independently; older builds (v0.80.0 and earlier)
  checked them combined within 64 bytes and can refuse a library file with longer values.
- `processes` are ISO 4063 numbers, `positions` ISO 6947 names, `weld_kinds` SolidCraft's weld types.

### Welders' certificates

SolidCraft keeps no data about people. A file that holds `certificates`, as test builds wrote them in
version 2 or 3, still opens with its procedures and fillers: the certificates are not read. Before the first
change to such a library SolidCraft keeps the file as it was beside it, as
`weld-library-with-certificates.json` (with `-2`, `-3`, … where that name is taken: no file is written
over), and says so once. If that copy cannot be written, the library is not changed either, and the message
says why. A shared file with certificates is not changed by importing it; they are not taken in.

### Origins (version 3)

`origins` gives each procedure, by its number, a mark of its own: 32 random hexadecimal digits, which
SolidCraft makes when the procedure is entered and keeps while it is changed. You need not write any. A
design that takes a copy keeps the mark with it, so SolidCraft can tell your own procedure, changed since,
from another shop's of the same number. A mark names no person or company. A shared file carries the
marks, so everybody who takes it in has the same procedures.

## What is refused

A file is checked before anything of it is used, and a refused file changes nothing. It is refused,
with a message naming the entry, when it is over 1 MiB, holds over 1000 procedures or 1000 fillers, is not UTF-8 or not valid JSON, has a field SolidCraft does not know, a number or designation twice, a text over its length or with line breaks, an unknown process, position, weld type or quality, a
range with min over max, or a length that is not positive. A file of a later version is refused as such.

Importing leaves a procedure or filler of yours as it is where the file's of the same name says
something else, and names it; `replace` takes the file's.
