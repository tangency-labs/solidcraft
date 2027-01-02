# UI localization

SolidCraft embeds its translations and works offline. English, Afrikaans, Arabic, Bosnian, Czech, Danish, German, Greek, English (UK), Spanish, Basque, Finnish, French, Galician, Hebrew, Hindi, Croatian, Italian,
Japanese, Georgian, Korean, Latvian, Malay, Norwegian Bokmål, Dutch, Polish, Brazilian Portuguese, European Portuguese, Russian, Slovak, Serbian (Cyrillic and Latin script), Turkish, Ukrainian and Chinese are currently registered in `crates/ui-egui/src/i18n.rs`. Adding a language requires an
embedded catalog and one registration there; the preferences selector and validation use the same
registry.

The `language` preference is a registered locale ID, or `system` (the default on a first start):
the app then matches the system's preferred locales — the OS locale on desktop,
`navigator.languages` in the browser, read with the `sys-locale` crate — against the registry:
exact tag, then base language, then English (`match_system_tags` in
`crates/ui-egui/src/i18n.rs`). A saved specific language always wins, so existing users keep
their choice. In tests and scenarios the system's language is English, so they read the same
words on every PC.

## Messages

`assets/locales/en.json` defines stable message IDs and English fallback text.
Keep IDs when changing wording. Other catalogs use the same IDs; missing messages fall back
to English. Translate the entire sentence, including punctuation, so a translator can reorder
its arguments. Placeholder values are inserted literally, even if a document name contains braces.

A message is read with `tr!`, which takes its id as written in the catalog:

| | |
|---|---|
| `tr!("ui.preferences")` | the text, in the language of the thread that draws |
| `tr!(app, "ui.preferences")` | the text, in the app's language (or a `Locale`'s) |
| `tr!("recovery.days_ago", count = &days)` | the text with its placeholders filled; with `app` first, in the app's language |
| `template!("prefs.export_name_hint")` | the text unfilled, for the few places that want the template itself |
| `msg!("ui.visible")` | the message, to keep and read later with `tr(msg)` |

The id is checked when the crate compiles, against the English catalog (`en.json`, the shared
`crates/ui-text/locales/en.json` and the pending files). An id no catalog has, a placeholder
left without a value and a name the message does not have all stop the build at the call, the
first with the nearest id. Only English is read then: another language lacking the message is
still found by `cargo xtask i18n` and the catalogs' tests.

The UI kit (`crates/ui-kit`) is the exception: a shared crate cannot be checked against one
app's catalog, so its few literal ids are read with `tr_by_id` and checked by the catalogs'
tests.

`tr` itself takes only what `msg!` made, so `app.tr("ui.preferences")` does not compile. An
id that is built at run time (a command's label, a row of a table) is read with `tr_by_id`
(`Locale::text`), and with `Locale::format` for its placeholders; nothing checks such an id
until it runs, so keep it for ids that cannot be written out.

What the macros put in the program is not the id but its place among the English catalog's
sorted ids (`solidcraft_ui_text::numbered`). The build packs each catalog as a table of its
texts in that order, and every catalog but English is embedded as its table alone, without its
JSON: an id is in the program at most twice (the English catalog's, and the macro's beside its
place), not once per language. The macro's copy names a message no catalog has, before any
catalog is installed too, so it never reads as nothing. The tests read every catalog's JSON, and one compares each table with
it, message by message.

The English-label adapter (`app.tr_label`) supports existing engine and UI tables. It maps
display text to a message ID, then uses the same catalog lookup. New UI messages should use
stable IDs directly. The adapter does not change command IDs, model names, or scenario handles.
When a table's English wording changes, update the corresponding English catalog entry too.
Generated browser labels use named templates while their underlying model names stay intact.

Catalogs are parsed once and looked up through ordered maps. This is offline localization,
not a claim of zero runtime overhead. The catalog tests check registered locale IDs,
translation keys, and placeholder consistency. Run `cargo xtask ci` before submitting changes.

## Terms

The [glossary](book/src/reference/glossary.md) gives one English term for each idea, and each
entry has a note for translators: what the term must not be confused with. Its "Words with more
than one meaning" table lists the English words that need a separate catalogue entry for each
meaning (Construction, Flat, Round, Normal, Gap, Clearance).

## Case

Command labels (`cmd.*`: what menus, the toolbar, the command palette and the shortcut list show)
are in title case: "Home View", "Center of Mass". All other English text is in sentence case:
buttons, links, settings, rows, headings and tooltips, as in "Restore page defaults" or the "Center of
mass" row in Design properties. So the same words can appear in both cases, as a command and as a
link or row beside it (New Design in the File menu, New design on the home screen). Two buttons
on one page never differ only by case; give them different words.

## English UI text by role

Choose the wording for the place where the text appears. The examples below illustrate
the rule for new text. A command and a field can refer to the same thing.

| Role | Guidance | Example |
| --- | --- | --- |
| Command | Use title case and keep CAD acronyms intact. | Export STEP |
| Field, heading or option | Use sentence case. | In Extrude, label the field “Extent type”. |
| Action button | Name the outcome in sentence case. | “Apply” keeps the tool open. “Finish” ends placement. |
| Tooltip | Describe the effect in the present tense. | Line — “Draws a straight segment between two points.” |
| Tool hint | Give the next step as an imperative. Use “you” only to clarify who makes a choice. | Line — “Pick the start point.” |
| Menu action | Use an ellipsis (…) when more input is required to complete the action. | Save As… needs a file name. File → Settings opens a submenu. |
| Progress and result | Distinguish work in progress from a completed action. | “Saving {path}…” then “Saved {path}.” |
| Error | Name the item, cause and next step. | “Could not save {path}. The folder is read-only. Choose another folder.” |
| Clipped text | Let the control shorten the label. Keep the full text in the catalog. | “Extent ty…” indicates hidden text. |

Opening a destination such as Preferences is a separate case. Keep the existing
“Preferences…” label until the project settles a convention for these windows.

### Hover help

Explain what the control means or changes in one short sentence in the present tense.
Include the unit when unclear. For a disabled action, name the prerequisite when known.
Keep essential instructions and errors visible without hover.

| Control | Adds no explanation | Explains the effect |
| --- | --- | --- |
| Field | Extent type | Determines where the extrusion ends. |
| Checkbox | Reverse direction | Extends the profile on the opposite side of the sketch plane. |
| Value | 5° | Sets the angle of the side walls in degrees. |
| Icon | Eye | Hides this body in the viewport. |
| Disabled button | OK | Select a cylindrical face to create a thread. |

A clipped name still needs its full text. Show that first, with any explanation on a
separate line. Keep the accessible name and keyboard shortcut available.

**Review new and changed messages**

- Check each use in context, including entries in `assets/locales/pending/*.json`.
  Check shared labels by role and report exceptions with examples.
- Match the [glossary](book/src/reference/glossary.md) across commands, fields and hints.
  Follow each language’s conventions for capitalization and forms of address.
- Keep command IDs, search aliases, placeholders and stored expressions intact.

## English spelling

Use US English for the source text in `en.json` and the `en` section of pending files.
For example, write “color”, “center” and “recognize”. Review the **displayed value**,
including messages with placeholders. A key such as `Colour` can display “Color”.
Keep stable keys, command IDs, input syntax and proper names unchanged.

## English (US) and English (UK)

The language lists show `en` as English (US), so nobody takes it for the UK one. Its id stays `en`.

`en-GB.json` holds only the English messages whose spelling differs in UK English (Centre,
Customise, Organisation, Licence, colours, …); every other message falls back to English. When an
English message with a US spelling is added, add its UK spelling there too.

## Signs

Text that a person reads shows the sign itself, not what is typed for it. This holds for new text
in every language. It also holds for text written in the Rust code, such as readouts and messages
from the engine, which no check looks at.

| Sign | Code point | Instead of | Example |
|---|---|---|---|
| `−` | U+2212 | a hyphen as a minus | from −256 to 256, −X |
| `×` | U+00D7 | `x` or `*` | 40 × 20 mm |
| `±` | U+00B1 | `+/-` | ±0.1 mm |
| `°` | U+00B0 | `deg` | 45° |
| `⌀` | U+2300 | the letter `Ø` (U+00D8) or the empty set `∅` (U+2205) | ⌀12 mm |
| `…` | U+2026 | three full stops (`...`) | Reading the file… |
| `·` | U+00B7 | a space, a hyphen or `*` between units | N·m |
| `≤` `≥` `≠` | U+2264, U+2265, U+2260 | `<=`, `>=`, `!=` | ≤ 1000 g/cm³ |
| `²` `³` | U+00B2, U+00B3 | `mm2`, `cm3`, `mm^2` | mm², g/cm³ |
| powers of ten | superscript digits, with `⁻` (U+207B) | `1.17e-5` | 1.17 × 10⁻⁵ |

This section is about the words and signs you write. It does not say how the app formats a negative
number, a formula or the text of a drawing.

Some text keeps the typed form, because a program reads it or because it is a name:

- stored designs, the JSON of the CLI, MCP and the control channel, STEP, IGES, SVG paths, G-code,
  CSV and scripts;
- names of faces, file names and code in backticks;
- threads (`M5x0.5`, `1/4-20`), profiles (`SHS 100x100x5`) and standards (`ISO 7380-1`);
- a hyphen that is not a minus: in a word, in a range (`0-255`), in section letters (`B-B`) and
  between the length and pitch of a weld (`50-100`).

Message IDs and catalog keys never change because of a sign. The ID `Counterbore Ø` keeps its
letter, and its English text shows `⌀`. The English-label adapter finds the translations of some
labels in the code by their English text. Change such a label in the code and in the English catalog
together, or the app no longer finds its translations. `KEPT_STAND_INS` in `xtask/src/lists.rs` names
the labels that still have a stand-in. Remove the entry when you change the label.

What people type stays free. An expression (`crates/doc/src/expr.rs`) reads the typed form and the
sign alike: `-` and `−`, `*` and `×` or `·`, `/` and `÷`, `deg` and `°`, `mm^2` and `mm²`. In an
expression `x` and `mm2` are names, not a sign and a unit. An expression has no comparison signs,
neither `<=` nor `≤`: `le(a, b)` compares.

`cargo xtask lists` checks the catalogs and the pending files. It refuses `...`, `+/-`, `mm2`, `mm3`,
`cm2`, `cm3`, a hyphen as a minus before a digit (`-5 mm`) and a hyphen in an exponent (`1e-6`).
Text in backticks passes. The check does not find `x` for `×`, `deg`, `Ø`, `<=` or an axis name
such as `-X`, and it does not read text in the code. Look for those yourself.

Every character of an English message must be in a font that is always loaded. Otherwise some
computers show an empty box. The test `the_bundled_faces_have_every_character_of_the_english_catalog`
in `crates/ui-egui/src/fonts.rs` checks this. The signs in the table are all in those fonts. `ⓘ` is
not: use the UI kit's info icon (`help_icon`).

## Coverage

A message a locale never received falls back to English silently, so a gap shows up only as a row
that looks untranslated. Two guards catch that in the build:

- `every_complete_catalog_carries_every_english_message` — adding a key to `en.json`
  without giving it to a complete catalog fails the tests. English is the source catalog,
  Arabic, Hebrew, Japanese and Chinese are delivered complete; Afrikaans, Bosnian, Croatian, Serbian, Georgian, Greek, Latvian and Slovak carry
  every English message today but are not held to it, so a new label may follow later in them; Danish, German, Spanish, Basque, Finnish, Galician, Italian, Korean, Malay, Norwegian Bokmål, Polish, Brazilian Portuguese, European Portuguese, Russian, French, Ukrainian and
  Turkish are partial — their gaps fall back to English and are reported by `cargo xtask i18n` without
  failing the build. A new label needs en, ar, he, ja, zh, de and ko; Russian, French, Ukrainian and Malay may
  follow later.
- `every_toolbar_tab_and_panel_is_in_the_english_catalog` — tabs and panels reach the UI as bare
  source strings, resolved only by the English-label adapter, so a heading missing from `en.json`
  can never translate.

Command labels are the same case on a larger scale: every label in the engine's registry now has
an entry under `cmd.<command id>`, and `every_command_label_is_in_the_english_catalog` fails if a
command is added without one.

The context menu and the browser are the same case again, and they carry the most labels of all:
`every_menu_label_is_in_the_english_catalog` opens every menu the app can reach, flips the state
each conditional label branches on (origin shown, bodies locked, bodies hidden) so both branches
are seen, and fails on any label the catalog has never seen. Unit symbols are left out of the
sweep: `mm` is `mm` in every language, so they are not prose to translate. The sweep also asserts
it keeps reaching a broad set of labels, so it cannot pass by finding nothing.
`every_menu_label_in_the_code_is_in_the_english_catalog` reads the labels in the code too, for the rows
of states the sweep does not open, such as a lost projection or a sketch pattern.

`cargo xtask i18n` prints the same picture across every locale — which messages each one is
missing and which command labels English cannot translate. `--check` turns it into a non-zero exit
for CI. `--add-missing` writes each uncovered label into `en.json` under `cmd.<command id>`, with
the English label as its text, so the label adapter can find it and only the translations are left
to do. One key per distinct label: two commands that share a label (`Trim`, `Extend`) must not both
claim it, or the English-text lookup would silently pick one.

## Rendering and coverage

The Afrikaans catalog (`af`, shown as Afrikaans) uses original South African Afrikaans
translations of SolidCraft's English messages. Its core terminology is Skets (Sketch),
Liggaam (Body), Komponent (Component), Vlak (Face), Werkvlak (Plane), Rand (Edge),
Hoekpunt (Vertex), Punt (Point), Bewerking (timeline Feature), Beperking (Constraint),
Afmeting (Dimension), Ekstrudeer (Extrude), Roteer (Revolve), Afronding (Fillet),
Afskuinsing (Chamfer), Patroon (Pattern), Dop (Shell), Las (Joint) and Samestelling
(Assembly). The Browser panel is Modelboom so it is never confused with a web browser;
the feature History panel is Tydlyn, apart from undo/redo (Ontdoen/Herdoen). Established
technical terms such as Loft, Sweep, Spline and Offset remain unchanged. Command IDs,
shortcuts, file formats, units and user-provided names are not translated.

The Italian catalog uses original translations of SolidCraft's English messages, not text
extracted from commercial CAD software. Its core terminology is Schizzo (Sketch),
Estrusione (Extrude), Raccordo (Fillet), Smusso (Chamfer), Corpo (Body), Componente
(Component) and Vincolo (Constraint). Draft geometry is Sformo, while a report draft
is Bozza; Counterbore is Lamatura and Countersink is Svasatura. Established technical
terms such as Loft, Sweep, Spline and Offset remain unchanged. Command IDs, shortcuts,
file formats, units and user-provided names are not translated.

The Bosnian (`bs`, Bosanski), Croatian (`hr`, Hrvatski) and Serbian (`sr`, Српски) catalogs are
original translations kept in step: Bosnian and Croatian are ijekavian in Latin script, Serbian is
ekavian in Cyrillic. They share Skica (Sketch), Ograničenje (Constraint), Kota (Dimension),
Ekstrudiraj (Extrude), Zaobljenje (Fillet), Skošenje (Chamfer), Niz (Pattern) and Spoj (Joint), and
follow each standard where it differs: Tijelo/Tijelo/Telo (Body), Ravan/Ravnina/Ravan (Plane),
Tačka/Točka/Tačka (Point), Ivica/Brid/Ivica (Edge), Ugao/Kut/Ugao (Angle), Rupa/Provrt/Rupa (Hole),
Sačuvaj/Spremi/Sačuvaj (Save). A timeline feature is Operacija in Bosnian and Serbian and Značajka in
Croatian; the Browser panel is Stablo modela, so it is never confused with a web browser
(preglednik/pregledač); the undo history is Historija/Povijest/Istorija and the timeline Vremenska
traka. In Serbian, brand and file names, acronyms, units, key names and placeholders stay in Latin
script inside the Cyrillic text. Serbian in Latin script (`sr-Latn`, Srpski (latinica)) has no catalog file
of its own: `crates/ui-egui/build.rs` transliterates `sr.json`, pending messages included, letter for
letter (Љ, Њ and Џ become Lj, Nj and Dž, or LJ, NJ and DŽ inside capitals), so translate Serbian once,
in Cyrillic, and both scripts follow. Latin script is used only when chosen in the preferences:
every Serbian system language, `sr-Latn-RS` included, keeps Cyrillic. Command IDs, shortcuts, file
formats, units and user-provided names are not translated.

The Georgian catalog (`ka`, shown as ქართული) uses ესკიზი (Sketch), სხეული (Body), ოპერაცია (timeline Feature), შეზღუდვა (Constraint), ზომა (Dimension), ამოწევა (Extrude), ბრუნვით აგება (Revolve), მომრგვალება (Fillet), ფასკა (Chamfer), მასივი (Pattern), შეერთება (Joint), წახნაგი (Face), წიბო (Edge) and წვერო (Vertex); a design is a პროექტი. The Browser panel is მოდელის ხე (model tree) and the timeline ქრონოლოგია, apart from the undo history (ისტორია). Georgian has no letter case, so capitalised English labels are written in ordinary Mkhedruli, never in Mtavruli; a count stays singular after its number, so counted labels are written as `კომპონენტი: {count}`. The catalog is written in Mkhedruli; where no Georgian system font is found, egui's built-in Hack draws it in its monospace design. Command IDs, shortcuts, file formats, units and user-provided names stay unchanged. Written with Claude Code from the meaning of each English string; terminology and doubtful strings decided by a native Georgian speaker (@devius).

The Greek catalog (`el`, shown as Ελληνικά) uses Σκίτσο (Sketch), Σώμα (Body), Έδρα (Face), Ακμή (Edge),
Κορυφή (Vertex), Χαρακτηριστικό (timeline Feature), Περιορισμός (Constraint), Διάσταση (Dimension), Εξώθηση
(Extrude), Περιστροφή προφίλ (Revolve), Στρογγύλεμα (Fillet), Λοξότμηση (Chamfer) and Συναρμολόγηση (Assembly); a design
is a Μοντέλο and a drawing a Σχέδιο. Loft is Μετάβαση διατομών, Draft is Κλίση αποκαλούπωσης, Web is Δίκτυο
νευρώσεων, a screw Boss is Υποδοχή βίδας while a raised shape in general is an έξαρμα. Commands and buttons are nouns
(Αποθήκευση, Διαγραφή); instructions address the user in the polite plural. Greek nouns change with the number and
messages have no plural selection, so a count follows a label (`Σώματα: {count}`). Quotes are «…». Headings in
capitals carry no accents, except ribbon tab and group names: the app cases those itself, so they are written normally. Command IDs, shortcuts, file formats, units and user-provided names stay unchanged.

The Finnish catalog (`fi`, shown as Suomi) uses Luonnos (Sketch), Kappale (Body), Piirre (timeline Feature), Rajoite (Constraint), Mitta (Dimension), Pyöristys (Fillet), Viiste (Chamfer), Pursotus (Extrude) and Pyöräytys (Revolve); a design is a malli and an AI model a tekoälymalli. Draft is Päästö, Flat Pattern is Levityskuva, Hem is Huulos, and Counterbore/Countersink are Upotus/Kartioupotus. Camera and view angles are Nyökkäys (pitch), Kääntö (yaw) and Kallistus (roll); a saved render shot is a Kuvakulma. Finnish puts a space before % (50 %). Command IDs, shortcuts, file formats, units and user-provided names stay unchanged.

The Norwegian Bokmål catalog (`nb`, shown as Norsk bokmål) uses Skisse (Sketch),
Kropp (Body), Funksjon (timeline Feature), Binding (Constraint), Avrunding (Fillet)
and Fas (Chamfer). Ground/Unground are Fest posisjon/Frigjør posisjon, Draft is
Slippvinkel, Flat Pattern is Utbretting, and Counterbore/Countersink are Sylindrisk
forsenkning/Konisk forsenkning. Capture Position is Registrer posisjon, while
sketch snapping is Punktfangst. Loft, Sweep, Spline and Offset remain technical
terms. Command IDs, shortcuts, file formats, units and user-provided names stay
unchanged.

The Polish catalog (`pl`, shown as Polski) uses Szkic (Sketch), Bryła (Body), Ściana (Face),
Krawędź (Edge), Wierzchołek (Vertex), Operacja (timeline Feature), Wiązanie (Constraint), Wymiar
(Dimension), Wyciągnięcie (Extrude), Obrót (Revolve), Przeciągnięcie (Sweep), Wyciągnięcie złożone
(Loft), Zaokrąglenie (Fillet), Faza (Chamfer), Szyk (Pattern), Skorupa (Shell), Złącze (Joint) and
Złożenie (Assembly); a design is a projekt and a workspace is a środowisko (Projekt, Renderowanie).
Draft is Pochylenie (a GitHub draft is a szkic zgłoszenia), Flat Pattern is Rozwinięcie, Suppress is
Wygaś, Ground is Unieruchom, and Counterbore/Countersink are Pogłębienie walcowe/Pogłębienie stożkowe.
Messages use sentence case and the informal "ty" in lower case, with no masculine-only forms. A
button or command named inside a sentence takes a word that carries the grammar ("kliknij Zastosuj",
"poleceniem Aktualizuj łącza", "opcję Nowa bryła"). Polish nouns change with the number, and messages
have no plural selection, so a count follows a label (`Bryły: {count}`) or a unit
(`{count} min temu`) rather than an inflected noun. Typography: „…” quotes, an en dash with spaces
( – ) and the ellipsis character (…). Command IDs, shortcuts, file formats, units and user-provided
names stay unchanged.

The Hindi catalog (`hi`, shown as हिन्दी) uses स्केच (Sketch), बॉडी (Body), कॉम्पोनेंट (Component), फ़ीचर (timeline Feature), कंस्ट्रेंट (Constraint), डायमेंशन (Dimension), एक्सट्रूड (Extrude), रिवॉल्व (Revolve), फ़िलेट (Fillet), शैम्फ़र (Chamfer), पैटर्न (Pattern), शेल (Shell) and जॉइंट (Joint); a design is a डिज़ाइन and the Browser panel is ब्राउज़र. The desktop host installs a system Devanagari font (`Nirmala UI` or `Mangal` on Windows, `Kohinoor Devanagari` or `Devanagari Sangam MN` on macOS, `Noto Sans Devanagari` or `Lohit Devanagari` on Linux, or `NotoSansDevanagari-Regular.ttf` in `CRAFT_FONTS_DIR`), placed first among script fallbacks for `hi` so `egui`'s `harfrust` shaper shapes conjuncts and matras in one run while IBM Plex Sans keeps Latin letters, digits and CAD symbols. The web build does not bundle a Devanagari font yet, so browsers stay on English for `hi` and `hi-IN` until one is added (`NO_WEB_FONT` in `crates/ui-text/src/lib.rs`). Command IDs, shortcuts, file formats, units and user-provided names stay unchanged.

One immutable `Locale` type handles all translations. Table widgets without an app reference
use a render scope that restores the previous locale when it exits, including nested renders.
Standalone translated panels enter the same scope. Measure rendered text to size custom
widgets; UTF-8 byte lengths do not describe their displayed width.

The desktop host tries system CJK fonts across Windows, macOS and Linux, the Flatpak host font
folders (`/run/host/fonts`, `/run/host/user-fonts`), the folders listed in `SOLIDCRAFT_FONT_DIRS`
and an optional `CRAFT_FONTS_DIR` font pack, and skips files that cannot be parsed. The lists of known fonts per script are in
`sketch::fonts::fallback`. Chinese uses its own fallback
chain after the general CJK font: many Japanese CJK fonts (Hiragino Gothic, Meiryo, Yu Gothic)
match the CJK font search but lack simplified characters, so a second fallback found by the
Chinese font-name list (`PingFang`, `Microsoft YaHei`, `Noto Sans CJK SC`, …) covers them per
glyph. No fonts are redistributed in native desktop distribution packages; native builds rely
entirely on existing operating system fonts or craft-fonts.

In the browser, `solidcraft-web` ships self-hosted script fonts (SIL OFL 1.1) in the web distribution
artifacts only, loaded asynchronously from the same origin without contacting any external CDNs or
third-party servers:

- Japanese: `./fonts/BIZUDPGothic-Regular.ttf`
- Simplified Chinese (`zh`): `./fonts/CraftUI-SC.otf` (a locale-glyph subset of Noto Sans SC, renamed
  under the OFL so it does not use the reserved name Noto)
- Traditional Chinese (`zh-TW`): `./fonts/CraftUI-TC.otf` (same for Noto Sans TC)
- Korean (`ko`): `./fonts/CraftUI-KR.otf` (a Hangul, kana and Latin subset of Noto Sans KR, renamed
  the same way)

A CJK interface language fetches the matching face on demand. With any other interface language, the
first time Japanese text (kana, kanji or full-width forms in a design name, file name, body name or
typed text) is drawn, the Japanese face is fetched (#720).

A drawing's text takes whole fonts, not the interface's subsets, each fetched once from the same origin
the first time a drawing's text needs it: BIZ UDPGothic for kana and Japanese Han, Noto Sans KR for
Hangul and Korean Han, Noto Sans SC or TC for simplified or traditional Chinese Han (by the drawing's
language, as on the desktop), and Noto Sans Arabic (`./fonts/noto-sans-*/`, each with its OFL.txt). A
script none of them has (Thai) is refused by name. A session that never shows such text downloads no
script font. If the needed face fails to load, the web interface
shows English for that session only to prevent missing glyphs (tofu); the saved language preference is
kept, so the next visit tries again. The Korean subset covers the whole Hangul syllable block and the
Hangul jamo, so Korean text typed into a design renders as well. It carries no Hanja (CJK ideographs):
a Korean interface fetches the Korean face alone, so Hanja in a design name is not drawn unless the
Japanese face is fetched too, and the desktop falls back to the system Hangul font, which covers Hanja.

Persian (`fa`, فارسی) uses طرح اولیه (Sketch), بدنه (Body), مؤلفه (Component),
عملیات (timeline Feature), قید (Constraint), اندازه (Dimension), اکسترود (Extrude),
گردکردن (Fillet) and پخ (Chamfer). The Browser panel is درخت مدل (model tree), not a web
browser. Write logical Unicode Persian with Persian ی and ک; join the plural suffix ها
with ZWNJ, and keep counted nouns singular after a number. Command IDs, file formats,
units, shortcuts, placeholders and user-provided names stay unchanged. The interface uses
the existing Arabic-script font and bidirectional-text path. Native-speaker review remains pending.

## Right-to-left text

egui 0.36 shapes each run of one font with harfrust, so a run of Hebrew letters is drawn right to
left, but it has no bidirectional layout: the runs of a line (words, spaces, numbers, punctuation)
are placed left to right in the order they are stored. A Hebrew sentence stored in reading order
would show its words in the wrong order and its punctuation on the wrong side. `crate::bidi` runs
the Unicode Bidirectional Algorithm (the `unicode-bidi` crate, UAX #9) over every message of a
catalog that has right-to-left text, once, when the catalog is first used, and `Locale::text`
returns the order egui needs: the runs of the line in display order, brackets inside
right-to-left text mirrored, and the letters of each Hebrew run left in reading order for the
shaper to reverse. Each line is its own paragraph and takes its direction from its first strong
letter, so English fallback text is unchanged. `hebrew_messages_land_on_screen_in_display_order`
lays messages out with a real Hebrew font and checks where the glyphs land.

Arabic takes the same path. Its letters join, which the shaper does from the font's own tables, so
each Arabic word is one run: the Arabic font comes after the Latin interface font, which keeps the
spaces, digits and Latin text, and it is the first fallback for an Arabic UI (Segoe UI, Tahoma or
Arial on Windows; SF Arabic, Geeza Pro, Damascus or Tahoma on macOS; Noto Sans or Naskh Arabic,
KACST One or DejaVu Sans on Linux; `NotoSansArabic-Regular.ttf` in `CRAFT_FONTS_DIR`). Write Arabic
messages with Western digits, which keep their left-to-right order inside the sentence.
`arabic_messages_land_on_screen_in_display_order` checks the word order on screen.

Placeholders are kept whole where they stand, so `format` substitutes values into the
display-order text and a value keeps the order it has: a number, a file name, a label that is
already in display order. Translators write normal Hebrew in reading order; they never add
directional marks. When a prefix letter joins a Latin word or a placeholder, use the maqaf
(`ב־{name}`, `ל־STEP`), which is a Hebrew letter to the algorithm, not an ASCII hyphen.

This relies on Hebrew letters and the spaces and punctuation between them coming from different
fonts (the bundled IBM Plex Sans has no Hebrew), which is how the default fonts are set up; an
interface font that covers both Hebrew and Latin puts a whole line in one run and can reverse it.
What this does not do yet: the layout is not mirrored (the browser stays on the left, labels stay
left-aligned), and a message egui wraps onto several lines keeps the order of the whole string, so
its lines read bottom to top. Names people type in Hebrew are shown as stored. The desktop host
appends a system Hebrew font (Arial Hebrew or SF Hebrew on macOS, Segoe UI or Arial on Windows,
Noto Sans Hebrew or DejaVu Sans on Linux); the web build has no Hebrew font yet, so a Hebrew
interface shows empty boxes there.
Georgian is the same: the desktop host appends a system Georgian font (SF Georgian on macOS,
Sylfaen or Segoe UI on Windows, Noto Sans Georgian or DejaVu Sans on Linux); in a Georgian interface it
comes ahead of Hack, elsewhere after it, so other interfaces keep Hack's symbols. The web
build has no Georgian font yet: there egui's built-in Hack draws the Mkhedruli letters in its
monospace design, and Asomtavruli and Mtavruli show as empty boxes.

The current messages support named substitution, not locale-specific plural selection,
number/date formatting, right-to-left layout mirroring, or shaping for joining scripts such as Arabic. Add those capabilities when
introducing messages or languages that need them; use an established message formatter for
plural rules instead of adding language branches to panels. The catalogs cover the UI surfaces
introduced by this PR, not every engine error or every newer command dialog.
