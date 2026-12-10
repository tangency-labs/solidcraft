# RFC 0028: Opening plugin file types from the operating system

| | |
|---|---|
| Status | Draft, open for comment. It grows the plugin API and is a platform integration, so it needs the owner's yes before code. |
| Started | 2026-12-10 |
| Apps | SolidCraft (desktop installers and packages; the web build only through File › Open) |
| Related | [RFC 0002](0002-plugins.md) (plugins, importers), [RFC 0018](0018-send-to-app.md) (file associations and the `solidcraft://` handler), `docs/plugins.md` (importer entries and their `extensions`), `assets/platforms/` (the installers' associations) |

## 1. Summary

A plugin importer already claims file extensions, and inside SolidCraft **File › Open** and drag-and-drop send such a file to the importer that claims it. Outside SolidCraft nothing does: the installers associate only SolidCraft's own design files, so double-clicking a file in the file manager, **Open with › SolidCraft**, or `solidcraft part.ext` on a command line does not reach the plugin.

This RFC proposes:

1. **One open path.** A file given to SolidCraft from outside (the command line, the operating system's open request, the hand-off to an already running window) is opened exactly as **File › Open** opens it, including by a plugin importer.
2. **Associations the person asks for.** When a plugin with importers is installed or turned on, SolidCraft offers to add its extensions to the operating system's **Open with** list, per user. Preferences › Plugins shows the same choice per plugin. Turning the plugin off or removing it takes away exactly what was added.
3. **Never silently the default.** SolidCraft adds itself as a choice for the file type. It never makes itself the default program for a type another program owns; the person does that in the operating system if they want to.

## 2. Goals and non-goals

**Goals.** A person who installs a plugin that reads a file type can open those files from their file manager in two clicks, on Windows, Linux, FreeBSD and macOS. A file that no plugin claims gets the same message File › Open gives.

**Non-goals.** No change to how importers read files, to their options dialog, or to scripts and MCP (`doc.open` already routes by extension). No browser integration: the web build opens files through File › Open only. No association for exporters.

## 3. One open path

Today's open request from outside is meant for SolidCraft's own design files. It changes so that:

- A path on the command line, in an operating-system open event (macOS) or forwarded to a running window by the single-instance hand-off is opened with the same function **File › Open** uses. A design file opens as before; a file a native reader reads (STEP, IGES, STL, 3MF and the rest) opens as before; a file an enabled plugin importer claims goes to that importer, with its options dialog if it has `file_first` or remembered options, exactly as from File › Open.
- Plugins are loaded before the request is handled. A request that arrives while they load waits for them.
- A file nobody claims gets File › Open's message. If a plugin is installed but turned off and claims the extension, the message names it and offers to turn it on.
- Two importers claiming the same extension: the one the person last chose for it in File › Open, else the existing choice dialog.
- A path that does not exist, or that can't be read, gets the existing error, and the window still opens.

This part is a fix, not an API change, and can land on its own before the rest.

## 4. Associations the person asks for

### 4.1 When it is offered

When a plugin whose importers claim extensions is installed or turned on in a window, a short offer appears with the plugin's approval, not as a separate dialog later:

> Open .ext1, .ext2 … files with SolidCraft? SolidCraft is added to the Open with list for these file types. It does not become their default program.
> **Add to Open with** · **Not now**

The offer lists each extension with a check box. An extension that many unrelated programs use for their own files (`.asm` is an assembler source file as well as a CAD assembly; `.prt` is used by several CAD programs) starts unticked, so SolidCraft does not appear in **Open with** for files it can't read; the host keeps that short list, not the plugin. **Not now** changes nothing. Either answer is remembered for that plugin; the offer is not repeated, also after updates. An update that claims a new extension offers only the new one. A headless install (CLI, MCP, scripts) never offers and never changes the operating system.

**Preferences › Plugins** shows, on each plugin with importers, **Open with SolidCraft** with the same per-extension check boxes. Changing one adds or removes that association at once.

A plugin never registers an association itself, and nothing in a manifest can ask for it to happen without the person's click. This keeps the line RFC 0018 draws: a file association is the person's choice, made in the host.

### 4.2 What is added, per platform

All of it is per user, needs no administrator rights, and is recorded in SolidCraft's settings so it can be removed exactly.

| Platform | What SolidCraft adds | What it never does |
|---|---|---|
| Windows | Under `HKCU\Software\Classes`: one ProgId `SolidCraft.PluginFile` with an open verb that starts SolidCraft with the file, and for each extension a value in `.<ext>\OpenWithProgids`. SolidCraft then appears in **Open with**; the person can make it the default there. | Change `.<ext>`'s default value, or any `HKLM` key. |
| Linux, FreeBSD | A per-user MIME package in `~/.local/share/mime/packages/` naming each extension's type (reusing a type the system already knows when there is one), and a per-user copy of SolidCraft's desktop entry in `~/.local/share/applications/` whose `MimeType=` adds those types; then `update-mime-database` and `update-desktop-database` on those folders. | Write `mimeapps.list` (the default program) or any system folder. |
| macOS | Nothing at run time: a bundle's document types are fixed when it is built. The app bundle declares the extensions of importers known at build time (section 6) with the **Alternate** handler rank, so SolidCraft is offered in **Open With** but never claims to own them. An open event for such a file goes through section 3; with no plugin claiming it, the person gets the message. | Use the **Owner** rank, or change the default program. |
| Flatpak | The sandbox cannot write the host's MIME database. The manifest's exported desktop entry can list types at build time, as macOS does; Preferences says per plugin that associations are not available here, and File › Open works as always. | |
| Snap | As Flatpak. | |
| Web | Not available. File › Open and drag-and-drop work. | |

### 4.3 Removing

Turning the switch off, turning the plugin off, or removing it deletes exactly the values, files and entries SolidCraft recorded adding for that plugin, and refreshes the databases. An extension another enabled plugin still claims, and has been added for, stays. If the person made SolidCraft the default for a type in the operating system, that choice is theirs: SolidCraft removes its own entries and the operating system falls back as it does for any removed program.

## 5. The plugin API

Nothing new in the manifest: importers already declare `extensions`. What is new is a capability a host advertises, `associations@0.1`, so a plugin can tell whether the host may offer associations (a plugin needs no change to benefit). Two commands, for scripts and tests, that never show the offer:

- `plugin.associations` `{plugin}`: the extensions the plugin's importers claim, whether each is added, and whether this platform supports adding them.
- `plugin.set_associations` `{plugin, extensions: [..]}`: the extensions to have added (an empty list removes all), what the check boxes do. Like every command, it runs without a dialog. It is refused in a headless session that has no user settings to record into.

## 6. macOS and the build-time list

macOS can't add types at run time, so the macOS bundle lists, at build time, the extensions claimed by importers of plugins in the official index (RFC 0017) when the release is built, each as an **Alternate** viewer. The list is generated, never hand-written, and shipped in `Info.plist`. A plugin outside the index works from File › Open and drag-and-drop on macOS, and from the Dock icon, which macOS lets the person drop any file on.

## 7. Tests

1. `solidcraft file.<ext>` for an extension an enabled plugin importer claims opens it with that importer; for an unclaimed extension it shows File › Open's message and opens an empty window; for a claimed extension of a disabled plugin the message names the plugin.
2. The single-instance hand-off and a macOS open event take the same path (one function, called from all three).
3. A request that arrives while plugins load is handled after they load.
4. `.sc` and every natively read format open byte-identically to before.
5. The offer appears once on enabling a plugin with importers in a window, never headless; a shared extension such as `.asm` starts unticked; **Not now** changes nothing and is not asked again; an update with one new extension offers only that one.
6. Windows: adding writes only the recorded `HKCU` values, under a test registry root; removing deletes exactly them; `.<ext>`'s default value is never written.
7. Linux and FreeBSD: adding writes only the recorded files under a test home; removing deletes exactly them; `mimeapps.list` is never written.
8. Two plugins claiming one extension: removing one keeps the association while the other is enabled.
9. `plugin.associations` and `plugin.set_associations` report and change the state without a dialog; the latter is refused without user settings.
10. A UI scenario: enabling a plugin shows the offer; Preferences › Plugins shows the switch and the extensions; screenshots of both.

Manual checks before release: a Windows machine of ours (double-click after **Open with › SolidCraft › Always**, and removal), a Linux desktop (GNOME Files and KDE Dolphin), and macOS (Open With lists SolidCraft as an alternate for a listed extension).

## 8. Open questions

1. **macOS list.** Is a build-time list of the official index's extensions acceptable in the shipped `Info.plist`, or should macOS stay File › Open only until there is a better way?
2. **Flatpak and Snap.** List the official index's extensions at build time there too, as on macOS, or leave them File › Open only?
3. **Extensions with a hyphen.** Importer `extensions` allow no hyphen today, but some programs' files end in one (an Onshape export ends in `.onshape-bundle`). Allow `-` inside an extension, for importers and for associations?
4. **One ProgId or one per plugin on Windows.** One `SolidCraft.PluginFile` keeps the registry small; one per plugin would let Explorer show the plugin's name for the type. This RFC takes one.
