<p align="center">
  <img src="assets/icons/app/linux/exports/hicolor/256x256/apps/io.tangencylabs.solidcraft.png" width="96" height="96" alt="SolidCraft" />
</p>

<h1 align="center">SolidCraft</h1>

<p align="center">
  <strong>Open-source parametric 3D CAD, built in Rust.</strong><br />
  Sketch, constrain and build parts on a feature timeline, then change a dimension and watch it
  all rebuild. On Windows, macOS, Linux and in your browser.
</p>

<div align="center">

[![Download for Windows][badge-windows]][windows-msi]
[![Download for Apple silicon Macs][badge-macos]][macos-dmg]
[![Download for Intel Macs][badge-macos-intel]][macos-intel-dmg]
[![Download for Linux][badge-linux]][linux-appimage]
[![Download Snap package][badge-snap]][snap-install]
[![Try it in your browser][badge-web]][web-app]

</div>

<p align="center">
  <a href="https://solidcraft.io">Website</a> ·
  <a href="https://solidcraft.io/download">Download</a> ·
  <a href="https://solidcraft.io/app">Try it in the browser</a> ·
  <a href="https://docs.solidcraft.io/">Documentation</a> ·
  <a href="https://www.blacksmith.sh"><img src="https://img.shields.io/badge/CI-Blacksmith-000000?logo=githubactions&logoColor=white" alt="CI powered by Blacksmith" /></a>
  <a href="https://discord.gg/FtU4NQNVDH">Discord</a> ·
  <a href="https://github.com/tangency-labs/solidcore">SolidCore</a>
</p>

<p align="center">
  <a href="https://github.com/tangency-labs/solidcraft/actions/workflows/ci.yml?query=branch%3Amain"><img src="https://github.com/tangency-labs/solidcraft/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI" /></a>
  <a href="https://github.com/tangency-labs/solidcraft/releases/latest"><img src="https://img.shields.io/github/v/release/tangency-labs/solidcraft?label=release" alt="Latest release" /></a>
  <a href="https://github.com/tangency-labs/solidcraft/releases"><img src="https://img.shields.io/endpoint?url=https://solidcraft.io/badges/downloads.json" alt="Downloads" /></a>
  <a href="#licence"><img src="https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-67ac09" alt="Licence: MIT OR Apache-2.0" /></a>
  <a href="https://discord.gg/FtU4NQNVDH"><img src="https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
  <a href="https://remade.wiki/projects/solidcraft/"><img src="https://remade.wiki/badges/listed-on-remade-classic.svg" alt="Listed on Remade" /></a>
  <a href="https://github.com/tangency-labs/solidcraft/stargazers"><img src="https://img.shields.io/github/stars/tangency-labs/solidcraft?style=flat" alt="Stars" /></a>
</p>

<p align="center">
  <a href="https://trendshift.io/repositories/296178?utm_source=trendshift-badge&utm_medium=badge&utm_campaign=badge-trendshift-296178" target="_blank" rel="noopener noreferrer"><img src="https://trendshift.io/api/badge/trendshift/repositories/296178/daily" alt="tangency-labs%2Fsolidcraft | Trendshift" width="250" height="55"/></a>
  <a href="https://trendshift.io/repositories/296178?utm_source=trendshift-badge&utm_medium=badge&utm_campaign=badge-trendshift-296178" target="_blank" rel="noopener noreferrer"><img src="https://trendshift.io/api/badge/trendshift/repositories/296178/daily?language=Rust" alt="tangency-labs%2Fsolidcraft | Trendshift (Rust)" width="250" height="55"/></a>
</p>

![SolidCraft modelling a Raspberry Pi 4 case from an empty design: a dimensioned sketch, extrude, fillet and shell, patterned standoffs, port cut-outs, vent slots, engraved text, a material with its mass, and a height change in Parameters that rebuilds everything](docs/screenshots/demo.gif)

*A Raspberry Pi 4 case from an empty design, then one height change in Parameters and it all
rebuilds. Sped up 6×. [Full video](https://github.com/tangency-labs/solidcraft/raw/refs/heads/main/docs/screenshots/demo.mp4).*

## Download

- **Windows:** the [installer][windows-msi].
- **macOS:** the disk image for [Apple silicon][macos-dmg] or [Intel][macos-intel-dmg] Macs.
- **Linux:** the [AppImage][linux-appimage], a [Snap package][snap-install], or on Debian and Ubuntu
  the [apt repository](https://docs.solidcraft.io/guide/getting-started.html#linux-apt-repository),
  which keeps SolidCraft updated with the rest of your system.
- **Web:** [try it in your browser][web-app], no install.

ARM64, 32-bit, portable, .deb, .rpm, Flatpak and Arch packages are on the
[downloads page](docs/downloads.md), along with notes on Windows SmartScreen and updating from
older versions.

## Features

- **Part modelling:** sketches with lines, arcs, splines, slots, text and more, held by our own
  constraint solver; extrude, revolve, sweep, loft, fillet, chamfer, shell, draft, holes,
  threads, ribs, patterns, mirror, split and combine on an editable timeline; parameters with
  unit-aware expressions, and configurations for families of parts.
- **Surfaces:** lofts, sweeps, boundary surfaces, patches, blends, fillets, offsets, trim,
  extend, stitch and thicken, plus freeform Forms you push and pull into smooth shapes.
- **Sheet metal:** flanges, path flanges, hems, tabs, beads, perforations and press-in hardware,
  with fold, unfold and refold, bend tables and flat patterns out to DXF.
- **Plastic parts:** bosses, lips, snap fits and rests, driven by plastic rules.
- **Weldments:** frame members from a profile library, trim and extend at corners, gussets, end
  caps, mounting plates, tube copes with DXF templates, and welds with weld symbols.
- **Assemblies:** nested components and joints, gears, rack and pinion, cams and screws; motion
  studies, contact, interference checks, exploded views, mass properties and a bill of materials.
- **Drawings:** sheets with base, projected, section, detail, auxiliary and flat pattern views,
  dimensions, hole callouts, balloons, tables, revisions and title blocks, exported as PDF,
  SVG, PNG or DXF, or printed.
- **Import and export:** STEP, IGES, 3MF, STL, OBJ, glTF and OpenUSD in and out; FreeCAD and
  Rhino files in, with FreeCAD features kept editable; DXF and SVG into sketches; URDF, MJCF and SDF
  robot formats out; meshes converted to solids.
- **3D printing:** Send to Slicer hands your bodies to a slicer on your computer in one click,
  and 3MF export can keep a multi-body component together as one object.
- **Rendering:** a Render workspace for product images with materials, studio lights and HDR
  environments.
- **AI agents:** a built-in [MCP server](docs/mcp.md) lets agents model, measure and look at
  parts, and Agent chat works on the open design with the agent or model you choose.
- **Plugins:** add commands, importers, themes and view backgrounds; they run sandboxed in
  WebAssembly. See the [plugin guide](docs/plugin-runtime.md).
- **Scripting:** every action is a command, so you can script it from the
  [command line](docs/scripts.md) or [Python](python/README.md).
- **Platforms:** Windows, macOS, Linux and the web, with 3D mouse support on the desktop.

The complete list is in [docs/features.md](docs/features.md), and the user guide is at
[docs.solidcraft.io](https://docs.solidcraft.io/).

## Build from source

Install Rust, then run `cargo run --release -p solidcraft`. The CLI, the browser build and the
tests are covered in [docs/building.md](docs/building.md).

## Contributing

Help is welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers building, testing, the clean-room
rules and where help is wanted most. Open work is in
[GitHub issues](https://github.com/tangency-labs/solidcraft/issues); chat is on
[Discord](https://discord.gg/FtU4NQNVDH).

## Sponsors

[![CI powered by Blacksmith](docs/sponsors/blacksmith-ci-powered.png)](https://www.blacksmith.sh)

SolidCraft's continuous integration runs on [Blacksmith](https://www.blacksmith.sh), which
sponsors its CI minutes.

## Disclaimer

The files in this repository are provided as is, without warranty, liability or indemnity, and
Tangency Labs and the contributors accept no responsibility for any harmful or unlawful use of
them: read [DISCLAIMER.md](DISCLAIMER.md).

## Licence

MIT OR Apache-2.0, at your option. Developed under the
[clean-room contribution rules](AGENTS.md); third-party code and assets retain their
documented licences and attribution.

That includes the user interface code: the UI kit, the theme's design tokens, the look's glyphs,
themes and icon code. SolidCraft's branding and artwork are licensed separately, under
[LICENSE-BRAND](LICENSE-BRAND): the SolidCraft name, logo, app icon and brand kit, and the
interface icon artwork (the SVG masters in `crates/look/icons/design/svg`). Use them freely as part
of SolidCraft. Using them in another program or product needs the maintainers' written permission
first. ATTRIBUTION.md lists the licence of every asset file.

SolidCraft is independent. Behaviour is designed from public documentation, general CAD
conventions and user feedback. Reference tests use analytic values and open-source tools.
SolidCraft is not affiliated with, sponsored by or endorsed by Autodesk, Dassault Systèmes, PTC,
Siemens or any other CAD vendor. Fusion, AutoCAD, Inventor, SolidWorks, CATIA, Onshape, Creo, Blender and
Tinkercad are trademarks of their respective owners, named only to describe compatibility
(see [NOTICE](NOTICE)).

[badge-windows]: https://img.shields.io/badge/Windows-Download-0078D6?style=for-the-badge&logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCIgZmlsbD0id2hpdGUiPjxwYXRoIGQ9Ik0yIDJoOS41djkuNUgyek0xMi41IDJIMjJ2OS41aC05LjV6TTIgMTIuNWg5LjVWMjJIMnpNMTIuNSAxMi41SDIyVjIyaC05LjV6Ii8%2BPC9zdmc%2B
[badge-macos]: https://img.shields.io/badge/macOS-Apple_silicon-333333?style=for-the-badge&logo=apple&logoColor=white
[badge-macos-intel]: https://img.shields.io/badge/macOS-Intel-333333?style=for-the-badge&logo=apple&logoColor=white
[badge-linux]: https://img.shields.io/badge/Linux-AppImage-E95420?style=for-the-badge&logo=linux&logoColor=white
[badge-snap]: https://img.shields.io/badge/Snap-Download-82BEA0?style=for-the-badge&logo=snapcraft&logoColor=white
[badge-web]: https://img.shields.io/badge/Web-Try_in_browser-2EA44F?style=for-the-badge&logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCIgZmlsbD0ibm9uZSIgc3Ryb2tlPSJ3aGl0ZSIgc3Ryb2tlLXdpZHRoPSIyIj48Y2lyY2xlIGN4PSIxMiIgY3k9IjEyIiByPSIxMCIvPjxwYXRoIGQ9Ik0yIDEyaDIwTTEyIDJhMTUgMTUgMCAwIDEgMCAyME0xMiAyYTE1IDE1IDAgMCAwIDAgMjAiLz48L3N2Zz4%3D
[windows-msi]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-windows-x64.msi
[macos-dmg]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-macos-aarch64.dmg
[macos-intel-dmg]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-macos-x86_64.dmg
[linux-appimage]: https://github.com/tangency-labs/solidcraft/releases/latest/download/solidcraft-linux-x86_64.AppImage
[snap-install]: https://docs.solidcraft.io/guide/getting-started.html#linux-snap
[web-app]: https://solidcraft.io/app

