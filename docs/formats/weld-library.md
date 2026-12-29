# Weld libraries

A weld library is a small JSON file of your own welding procedures, fillers and welder certificates. SolidCraft keeps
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

- `format` must be `solidcraft-weld-library` and `version` 1, 2 for a file with `certificates`
  or 3 for one with `origins` (both below).
- `procedures` and `fillers` may each be left out. A procedure needs its `number`, a filler its
  `designation`; each is in the file once. All other fields are optional:
  `engine.describe` on `weld.library.set` lists them with their lengths.
- `thickness_mm`, `outside_diameter_mm` and `diameter_mm` are millimetres, `density` kg/m³. Every
  other value is one plain line, in your own words: SolidCraft derives nothing from it.
- `processes` are ISO 4063 numbers, `positions` ISO 6947 names, `weld_kinds` SolidCraft's weld types.

### Welder certificates (version 2)

`certificates` holds welder certificates, each with the ranges as it prints them. The welder below is
made up.

```json
{
  "format": "solidcraft-weld-library",
  "version": 2,
  "certificates": [
    {
      "welder_id": "W-07",
      "certificate_no": "C-1",
      "name": "Example Welder",
      "cover": {
        "processes": ["135"],
        "weld_kinds": ["fillet"],
        "positions": ["PA", "PB"],
        "thickness_mm": {"min": 3}
      },
      "valid_until": "2028-01-31"
    }
  ]
}
```

- Each needs its `welder_id` and `certificate_no`, together there once. `name`, `standard`, `code`,
  `cover` (as a procedure's), `progression`, `backing`, `filler_group`, `filler_types` (coverings or
  cores: `S, M`), `layers` (`sl, ml`), `more`, `multiple_electrodes` (true or false), `valid_until` (its last day, `YYYY-MM-DD`) and `note` are optional.
- `more` lists further ranges of a certificate over several test pieces, weld types or processes, each with
  its own `cover`, `backing`, `filler_group`, `filler_types` and `layers`. A weld is compared with the one it
  fits best.
- They are data about people. SolidCraft keeps them in your settings folder only, never in a design,
  and `weld.library.export` leaves them out unless the Assistant asks for them with
  `certificates: true` (an outside program is refused); it says how many it left out.
  An import tells certificates by their place in the file (`certificate 2`), not
  by whose they are.
- A library without certificates and procedures is written as version 1.

### Origins (version 3)

`origins` gives each procedure, by its number, a mark of its own: 32 random hexadecimal digits, which
SolidCraft makes when the procedure is entered and keeps while it is changed. You need not write any. A
design that takes a copy keeps the mark with it, so SolidCraft can tell your own procedure, changed since,
from another shop's of the same number. A mark names no person or company. A shared file carries the
marks, so everybody who takes it in has the same procedures.

## What is refused

A file is checked before anything of it is used, and a refused file changes nothing. It is refused,
with a message naming the entry, when it is over 1 MiB, holds over 1000 procedures, 1000 fillers
or 1000 certificates, is not UTF-8 or not valid JSON, has a field SolidCraft does not know, a number, designation or certificate twice, a
day that is not one, a text over its length or with line breaks, an unknown process, position, weld type or quality, a
range with min over max, or a length that is not positive. A file of a later version is refused as such.

Importing leaves a procedure, filler or certificate of yours as it is where the file's of the same name says
something else, and names it; `replace` takes the file's.
