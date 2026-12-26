# Managing SolidCraft in an organization

An administrator can set some SolidCraft settings for everyone who uses a computer: with Group
Policy or Microsoft Intune on Windows, a configuration profile or MDM on macOS, and a file in
`/etc` on Linux and FreeBSD. A setting under policy shows in Preferences as **Set by your
organization**, and people cannot change it. When a setting is locked, the title bar says **Managed by** the organization.

A computer without a policy behaves exactly as before. SolidCraft only reads the policy: it
writes nothing, and it sends nothing about the policy anywhere.

## Install

The Windows installer (`solidcraft-windows-x64.msi`, also arm64 and x86) installs for all users.
`msiexec /i solidcraft-windows-x64.msi /qn` installs it without questions, so a deployment tool
can run it. People without administrator rights can install it just for themselves instead
([Getting started](getting-started.md#installing-on-windows)); policies under
`HKLM\Software\Policies\SolidCraft` apply to that copy too.

## The policies

| Policy | Registry value | Type | Values |
|---|---|---|---|
| Check for updates | `CheckForUpdates` | `REG_DWORD` | `1`: checks at start and once a day, and people cannot turn them off. `0`: no checks at all, as with `SOLIDCRAFT_UPDATE_CHECK=0` ([Updates and privacy](updates.md)). |
| Newest approved update | `UpdateMaxVersion` | `REG_SZ` | A semantic version such as `0.51.2`. Releases above it are never offered or installed; invalid text counts as not set. |
| Hours between update checks | `UpdateCheckInterval` | `REG_DWORD` | `1` to `168`: how many hours an open SolidCraft waits between automatic update checks (an hour to a week). The check at start stays. Not set, or a number outside that range: every 24 hours. After a failed check it still retries after an hour, and after a GitHub rate limit it still waits as long as GitHub says. GitHub allows 60 anonymous requests an hour per IP address, shared by every computer behind it. SolidCraft 0.54 or later. |
| Anonymous usage statistics | `UsageStatistics` | `REG_DWORD` | `0`: SolidCraft sends no usage statistics, keeps none to send later and shows no notice about them, and people cannot turn them on. `1`: each person chooses. SolidCraft 0.46 or later; what is sent is in [Privacy](https://github.com/tangency-labs/solidcraft/blob/main/docs/privacy.md). |
| Organization name | `OrganizationName` | `REG_SZ` | The name shown as **Managed by** and the name, up to 64 characters on one line. It changes no setting. |
| Update feed | `UpdateFeedUrl` | `REG_SZ` | An `https://` address, up to 2048 characters on one line, that SolidCraft asks for the latest release instead of GitHub. See [Your own update feed](#your-own-update-feed). An address that is not https, has a user name or password, or is too long counts as not configured. SolidCraft 0.54 or later. |
| Units of new designs | `DefaultUnits` | `REG_SZ` | `mm`, `cm`, `m`, `in` or `ft` (Preferences, Design). Designs that already exist keep their units. SolidCraft 0.46 or later. |
| Interface font | `InterfaceFont` | `REG_SZ` | the name of a font family installed on the computer, such as `Segoe UI`: the interface font, which people cannot change or replace with a font file; a family the computer does not have leaves the built-in font showing, and a file path counts as not configured. SolidCraft 0.51 or later. |
| Interface language | `Language` | `REG_SZ` | `system` to follow the operating system, or the code of a language SolidCraft has, such as `en`, `de`, `fr`, `pt-BR` or `zh-TW` (Preferences, General, Language lists them). SolidCraft 0.46 or later. |
| Reopen designs at start | `ReopenDesigns` | `REG_DWORD` | `1`: reopens the designs that were open when SolidCraft closed. `0`: does not, for example on shared computers. SolidCraft 0.46 or later. |
| Show the Discord button | `ShowDiscordButton` | `REG_DWORD` | `1`: the application bar shows it and people cannot hide it. `0`: hidden. The Help menu keeps the link. SolidCraft 0.46 or later. |
| Show the Donate button | `ShowDonateButton` | `REG_DWORD` | `1`: the application bar shows it and people cannot hide it. `0`: hidden. The Help menu keeps the link. SolidCraft 0.46 or later. |
| Show AI features | `AiFeatures` | `REG_DWORD` | `1`: the Assistant button, shortcut, menu entry and chat panel show. `0`: no AI features, and SolidCraft looks for or starts no AI agent. SolidCraft 0.46 or later. |
| Show the Assistant button | `AiToolbarButton` | `REG_DWORD` | `1`: the application bar shows it and people cannot hide it. `0`: hidden; the shortcut and View menu stay. SolidCraft 0.46 or later. |
| AI agent permissions | `AiPermissions` | `REG_SZ` | `ask` (every change asks first), `edits` (modelling runs, files and destructive actions ask) or `all` (nothing asks). An agent's own permissions and the **Always allowed** answers don't apply while it is set. SolidCraft 0.46 or later. |
| Changes per message | `AgentTurnLimit` | `REG_DWORD` | `1` to `200`: the most changes an agent in the chat makes for one message. `0`: no limit. SolidCraft 0.46 or later. |
| Let AI agents connect | `AgentControl` | `REG_DWORD` | `1`: the control channel (MCP, this computer only) is on. `0`: SolidCraft opens no port for agents, not even one named with `--control` or `SOLIDCRAFT_CONTROL_PORT`. SolidCraft 0.46 or later. |
| Allow crash reports | `AllowCrashReports` | `REG_DWORD` | `0`: SolidCraft writes no [crash report](https://github.com/tangency-labs/solidcraft/blob/main/docs/crash-reports.md), so it keeps no copy of a design for one. Reports written before stay until deleted. `1` or not set: it writes them. SolidCraft 0.54 or later. |
| Allow Open with EasyPrint | `AllowEasyPrint` | `REG_DWORD` | `0`: SolidCraft offers no EasyPrint and sends no model to Printables, whoever asks. `1` or not set: people can use it after agreeing once. SolidCraft 0.46 or later. |
| Allow problem reports | `AllowProblemReports` | `REG_DWORD` | `0`: no problem report opens or is sent, to SolidCraft's ticket server or GitHub. Help, About SolidCraft, **Copy diagnostic information** still copies the details. `1` or not set: people can send reports. SolidCraft 0.46 or later. |
| Add SolidCraft to AI apps | `ConnectAiApps` | `REG_DWORD` | `1`: SolidCraft adds its MCP server to the AI apps on the computer at start. `0`: it adds none and takes out the entries it added. SolidCraft 0.46 or later. |
| Show labels on the toolbar | `RibbonLabels` | `REG_DWORD` | `1`: the toolbar shows a label under each button. `0`: icons only (Preferences, Layout, Window, Toolbar). SolidCraft 0.51 or later. |
| Show the status bar | `StatusBar` | `REG_DWORD` | `1`: the status bar shows and people cannot hide it. `0`: hidden (Preferences, Layout, Window, Status bar). SolidCraft 0.51 or later. |
| Workspace layout | `Layout` | `REG_SZ` | `floating` (panels float over the model) or `compact` (panels docked around it): the workspace layout, which people cannot change (Preferences, Layout, Window, Panel style). SolidCraft 0.51 or later. |
| Export hidden edges as dashed lines | `DxfDashedHiddenLines` | `REG_DWORD` | `1`: File, Export Current View as DXF writes hidden edges as dashed lines. `0`: it leaves them out. The export dialog shows the choice as set by the organization. SolidCraft 0.51 or later. |
| Zero point of DXF view exports | `DxfOrigin` | `REG_SZ` | `target` (the point the camera looks at) or `origin` (the model's origin): where File, Export Current View as DXF puts the drawing's 0,0. SolidCraft 0.51 or later. |
| Curve tolerance of DXF view exports | `DxfTolerance` | `REG_SZ` | a number of millimetres from `0.001` to `1`, such as `0.01`: how far the segments File, Export Current View as DXF writes for a curve may stray from it, which people cannot change. A macOS profile or the JSON file may give it as a number. SolidCraft 0.51 or later. |
| Mesh export format | `MeshExportFormat` | `REG_SZ` | `stl`, `3mf` or `3mf-tagged` (3MF with face tags): the format File, Save As Mesh and Send to Slicer write; Export STL and Export 3MF open the dialog with it too. SolidCraft 0.51 or later. |
| Mesh export quality | `MeshExportQuality` | `REG_SZ` | `standard`, `fine` or `finest`: how closely a saved mesh follows curved faces. SolidCraft 0.51 or later. |
| Saved model compression | `SavedModelCompression` | `REG_SZ` | `fastest`, `balanced` or `smallest`: how hard a save from the window compresses the saved model, which people cannot change in Preferences (General, Files). A design that has a level of its own, and a save that names a `cache_level`, keep theirs. SolidCraft 0.54 or later. |
| Slicer | `Slicer` | `REG_SZ` | `prusa`, `bambu`, `orca`, `cura`, `superslicer`, `creality`, `elegoo`, `anycubic`, `ideamaker`, `lychee`, `qidi`, `chitubox`, `creatware`, `slic3r` or `easyprint` (EasyPrint, in the browser): the slicer File, Send to Slicer uses, which people cannot change; when it is not installed, Send to Slicer says no slicer was found. Open in EasyPrint uses it too. SolidCraft 0.51 or later. |
| Theme | `Theme` | `REG_SZ` | `dark`, `light` or the id of a built-in theme, such as `nord`, `high-contrast` or `solarized-light` (the file names in [`crates/look/themes`](https://github.com/tangency-labs/solidcraft/tree/main/crates/look/themes)): the interface theme, which people cannot change, import over or follow from a file; it does not switch between day and night. SolidCraft 0.51 or later. |
| Theme file | `ThemeFile` | `REG_SZ` | The full path of a SolidCraft theme file (`.json`) everyone follows, up to 4096 characters on one line. See [A theme for everyone](#a-theme-for-everyone). SolidCraft 0.51 or later. |
| Log folder | `LogFolder` | `REG_EXPAND_SZ` (or `REG_SZ`) | The full path of a folder on the computer SolidCraft writes its log (`solidcraft.log`, and the run before's `solidcraft.previous.log`) in, in place of the `logs` folder of its data folder; up to 4096 characters on one line. Each `%NAME%` is filled in from the environment of the person running SolidCraft, for example `%LOCALAPPDATA%\ACME\SolidCraft logs` or `C:\ProgramData\ACME\SolidCraft logs\%USERNAME%`; a variable that is not set leaves the policy unset. Use a local folder everyone can write to; two people running SolidCraft at once with the same folder share the one log, so use `%USERNAME%` to give each their own. If the folder can't be written, the log stays in the data folder and says why. SolidCraft 0.54 or later. |
| Settings profile | `SettingsProfile` | `REG_SZ` | The full path of a settings profile file (`solidcraft-profile/1`, written by `settings.profile.export`), up to 4096 characters on one line, that gives each new person your preferred settings. See [A settings profile for new people](#a-settings-profile-for-new-people). SolidCraft 0.54 or later. |

On Windows the values live in the key `Software\Policies\SolidCraft`:

- under `HKEY_LOCAL_MACHINE` for everyone on the computer, or
- under `HKEY_CURRENT_USER` for one person.

When both hold a value, the computer's value wins. A value of another type, a number or text
other than the ones listed, or an empty name counts as not set. Letter case and spaces around a
text value do not matter.

SolidCraft reads the policy when it starts. A change applies the next time SolidCraft starts.
SolidCraft keeps each person's own choice for a setting under policy, and saves it: when the
policy is removed, that choice is back.

The same value names and types under `Software\Policies\SolidCraft\Recommended` set defaults
that people may change. Precedence is mandatory policy, the person's own choice, Recommended,
then the built-in default. Existing saved preference keys count as personal choices, including
choices equal to the built-in default. Untouched defaults are omitted when saving so later
recommendations can apply. Recommended never locks a control.

Interface, units, startup, theme, export, compression, and slicer preferences can be recommended.
AI, agent permissions and connections, update controls, telemetry, reports, EasyPrint restrictions,
log location, organization identity, and settings profiles remain mandatory-only. Recommended
values for those keys have no effect.

## The templates

Each release has `solidcraft-<version>-windows-policy-templates.zip`, listed in
`SHA256SUMS.txt`. It holds the administrative template, `solidcraft.admx`, and its English text,
`en-US/solidcraft.adml` (they are also in `packaging/windows/policies/` in the source). Take the
zip from the release you deploy: it holds the policies that version reads. The policies appear in
the **SolidCraft** folder.

**Group Policy.** Copy `solidcraft.admx` into `PolicyDefinitions` and `solidcraft.adml` into
`PolicyDefinitions\en-US`, on one computer (`%SystemRoot%\PolicyDefinitions`) or in the domain's
central store. The policies are under both Computer Configuration and User Configuration,
Administrative Templates, SolidCraft.

**Intune.** In the Intune admin center choose Devices, Manage devices, Configuration, the
Import ADMX tab, Import, and upload the two files. Then choose Create, New policy, the platform
Windows 10 and later and the profile type Templates, Imported Administrative templates, and set
the policies. Intune takes one language file for a template, and only the English one. A later
version of the template has the same namespace, and Intune refuses a second upload of it: delete
the profiles that use the imported template and the template itself, then import the new files.
([Microsoft's instructions](https://learn.microsoft.com/mem/intune/configuration/administrative-templates-import-custom).)

**Without the templates.** Any tool that writes the registry values above gives the same
result, for example:

```
reg add HKLM\Software\Policies\SolidCraft /v CheckForUpdates /t REG_DWORD /d 0 /f
reg add HKLM\Software\Policies\SolidCraft /v OrganizationName /t REG_SZ /d "Example Corp" /f
reg add HKLM\Software\Policies\SolidCraft /v DefaultUnits /t REG_SZ /d in /f
reg add HKLM\Software\Policies\SolidCraft /v ShowDonateButton /t REG_DWORD /d 0 /f
reg add HKLM\Software\Policies\SolidCraft /v AiPermissions /t REG_SZ /d ask /f
```

## macOS

SolidCraft 0.46 and later read the same value names as managed preferences of the domain
`io.tangencylabs.solidcraft`, which a configuration profile installs: numbers as `integer`, the
name as `string`. `packaging/macos/policies/solidcraft.mobileconfig` in the source is a sample
profile; remove the keys you don't set and give it your own identifiers before you deploy it with
your MDM (or install it by opening it). A profile for the computer (`/Library/Managed
Preferences/io.tangencylabs.solidcraft.plist`) wins over one for the user, value by value.
Values under a `Recommended` dictionary set changeable defaults, as on Windows.

## Linux and FreeBSD

SolidCraft 0.46 and later read `/etc/solidcraft/policy.json`, a JSON object of the same value
names (`packaging/linux/policies/policy.json` in the source is a sample):

```json
{ "CheckForUpdates": 0, "UsageStatistics": 0, "OrganizationName": "Example Corp" }
```

A `recommended` object (also accepted as `Recommended`) carries the same names and types
for changeable defaults, for example `{"recommended": {"DefaultUnits": "mm"}}`.

Make it owned by root and not writable by others (`chmod 644`): a file anyone may write is
ignored. A Flatpak or Snap sees its own `/etc`, not the computer's, so use the distribution's
package (deb, rpm, AppImage or the FreeBSD package) where you need the policy to apply.

## Keeping data inside the organization

These are the features that send something from SolidCraft to a server outside your
organization, and the policy that turns each off:

| What leaves the computer | Where it goes | Policy |
|---|---|---|
| Update checks | GitHub's `api.github.com`, or your own update feed | `CheckForUpdates` = `0`, or `UpdateFeedUrl` to ask your own server |
| Anonymous usage statistics | SolidCraft's metrics server (`metrics.solidcraft.io`, [Privacy](https://github.com/tangency-labs/solidcraft/blob/main/docs/privacy.md)) | `UsageStatistics` = `0` |
| What a person asks an AI agent, and what the agent sees | The AI provider the agent uses | `AiFeatures` = `0`, `AgentControl` = `0`, `ConnectAiApps` = `0` |
| Problem reports, with what the person ticks | SolidCraft's ticket server, or GitHub | `AllowProblemReports` = `0` |
| A model sent to Open with EasyPrint | Printables | `AllowEasyPrint` = `0` |

Crash reports never leave the computer on their own, but a report often holds the design it
crashed on. `AllowCrashReports` = `0` stops SolidCraft writing them.

Linked designs and fonts on network locations are read from your own file servers
(Preferences, General, Network locations).

## What people see

- With `ShowManagedIndicator` unset, the title-bar badge appears only for mandatory preference locks, feature switches, or disabled usage statistics. Mandatory `ThemeFile` counts; update rules do not. Recommended values, a configuration source or signing key, a settings profile, a view navigator, plugins, and an organization name alone show no badge.
- Mandatory `ShowManagedIndicator: 0` hides the title-bar badge even with locks, for owners managing their own computers.
- Mandatory `ShowManagedIndicator: 1` shows the badge whenever any policy is set, keeping the previous behavior.

Locked controls always retain **Set by your organization**, including when the badge is hidden.
`ShowManagedIndicator` is a mandatory switch (Windows DWORD or macOS integer `0`/`1`),
available from each local policy source and in a configuration document's `Policies` object.
It has no effect under `Recommended`. Remove it from the deployment examples to use the lock-based default.

## Check that a policy applies

When a setting is locked, the application bar shows a briefcase and **Managed by** with the
organization's name (**Managed by your organization** without `OrganizationName`). A narrow
window shows **Managed** or the briefcase alone, and the tooltip has the whole text. Clicking it
opens Preferences, General. Preferences and About retain their policy information.

In Preferences, each setting a policy sets is greyed out, shows the organization's choice, and
says **Set by your organization**: Updates, Language, Saving and Community on the General page,
Units of new designs on the Design page, and the AI settings above on the Assistant page. With
`AiPermissions` set, the Assistant page also says that each agent's own permissions and the
**Always allowed** answers don't apply. With `CheckForUpdates` set to `0`, **Check now** is
unavailable too. A Donate or Discord button the policy shows has no way to hide it: its × says
**Set by your organization** instead.

An agent or a script sees the same through the control channel: the reply of `ui.prefs` has a
`policy` object that lists the locked settings, their values in force (`settings`), the
features turned off (`off`: `crash_reports`, `easyprint`, `problem_reports`) and the organization's name. The settings themselves report each person's own stored choice, and a
request that changes a locked setting is refused ([control protocol](https://github.com/tangency-labs/solidcraft/blob/main/docs/control-protocol.md)).

## Your own update feed

`UpdateFeedUrl` points update checks at a server you run, for networks that block
`api.github.com`, for organizations that approve each release before it is offered, and to keep
a whole fleet off GitHub's shared rate limit. macOS takes the key `UpdateFeedUrl` as a `string`;
Linux and FreeBSD take it in `policy.json` as a string.

The address must answer a plain `GET` over https with JSON in the shape of GitHub's
`releases/latest`. This is the least it needs:

```json
{
  "tag_name": "v0.54.1",
  "prerelease": false,
  "draft": false,
  "assets": [
    { "name": "SHA256SUMS.txt", "browser_download_url": "https://updates.example.org/solidcraft/0.54.1/SHA256SUMS.txt" },
    { "name": "solidcraft-linux-x86_64.AppImage", "browser_download_url": "https://updates.example.org/solidcraft/0.54.1/solidcraft-linux-x86_64.AppImage", "size": 41234567 }
  ]
}
```

- `tag_name` is a version, with or without the `v`. A release marked `prerelease` or `draft` is
  not offered. `name`, `body` (the release notes, Markdown) and `html_url` are used when
  present, and are optional.
- Each asset has the file name SolidCraft's releases use (`solidcraft-windows-x64.msi`,
  `solidcraft-linux-x86_64.AppImage`, ...) and an `https://` `browser_download_url`. The
  packages may be on any https server, the feed's or another. Assets that are not https are
  ignored.
- The list must include `SHA256SUMS.txt`; a feed without it counts as failed. Builds that carry
  an update signing key also need `SHA256SUMS.txt.minisig` in the list: a feed without it is
  still accepted for the check, but **Update now** refuses to install from it.
- Whatever server a package comes from, **Update now** checks it against that `SHA256SUMS.txt`,
  and the signature where the build has a key, exactly as for GitHub: a package that does not
  match is deleted and nothing changes.

If the feed cannot be reached, answers with anything but `200`, is not JSON of this shape, or
lacks assets, that check fails, the same as any other failed check, and SolidCraft's log has one
line saying the feed failed. GitHub is never asked while `UpdateFeedUrl` is set. The next check
tries the feed again. With `UpdateFeedUrl`
not set, SolidCraft asks GitHub as before. `CheckForUpdates` = `0` still turns every check off,
the feed's included.

**Update now** asks the feed again. If the feed answers, its release is what gets installed (a
rolled-back feed wins over the release the window showed). If the feed fails, the install fails
with a plain message and nothing changes; GitHub is never asked.

## A theme for everyone

`ThemeFile` gives everyone your organization's colours. Make the theme in SolidCraft
(Preferences, Interface, Theme: change a theme's colours and export it), then put the file where
every computer can read it and people cannot change it, for example
`C:\ProgramData\ACME\solidcraft-theme.json`, `/etc/solidcraft/acme-theme.json` or a read-only
network share, and set `ThemeFile` to its full path.

SolidCraft then follows that file, as **Follow a theme file** in Preferences does: its colours
replace the chosen theme, and when you replace the file, every running SolidCraft shows the new
colours within a second. People cannot stop following it or follow another file, and the
`--theme-file` option doesn't apply. The theme picker still records a person's choice, which
comes back when the policy is removed.

If the file is missing, cannot be read or is not a theme file, SolidCraft keeps the last theme
that loaded (the person's own at start) and Preferences, Interface says why the file was not
applied. A path that is empty, longer than 4096 characters or has a line break counts as not set.
The browser version of SolidCraft reads no policy.

## A settings profile for new people

`SettingsProfile` deploys personal preferences that have no policy of their own, such as the
toolbar buttons, the Donate and Discord buttons, shortcuts and the theme. Set them up in
SolidCraft, save them as a settings profile (Preferences, General, Settings profiles) and export
it with `settings.profile.export` (or its Export button). Put the file where every computer can
read it, for example `C:\ProgramData\ACME\solidcraft-profile.json`,
`/etc/solidcraft/profile.json` or a network share, and set `SettingsProfile` to its full path.

- **It applies once.** SolidCraft applies the profile the first time a person starts it with no
  saved settings. It locks nothing: people can change every setting afterwards, and what they
  changed is never overwritten. A changed profile file is not applied again to people who have
  already started SolidCraft; it reaches new people only.
- **Mandatory policies win.** A setting that another policy sets (for example `ShowDonateButton`
  or `Layout`) keeps the policy's value, whatever the profile says.
- **Not usable means not set.** A path that is empty, relative, longer than 4096 characters or has
  a line break, a file that is missing or cannot be read, and a file that is not a settings
  profile each count as not set. SolidCraft writes one line to its log and starts with the usual
  defaults.
- A profile carries the Donate and Discord buttons as ordinary preferences, but not the usage
  statistics choice: use the `UsageStatistics` policy for that.

## One configuration document for many computers

An administrator can point ten or more computers at one public HTTPS document. Set
`ConfigUrl` locally, under the Windows policy registry key, in the macOS managed
configuration profile, or in `/etc/solidcraft/policy.json` on Linux and FreeBSD.
`ConfigUrl` and `ConfigSigningKey` are local policies, never personal preferences
or values accepted from the downloaded document.

The document uses the same policy names and value types as local policies:

```json
{
  "Policies": {
    "OrganizationName": "Example Corp",
    "CheckForUpdates": 1,
    "UpdateCheckInterval": 6,
    "UpdateMaxVersion": "0.56.0",
    "UpdateFeedUrl": "https://updates.example.org/solidcraft/latest.json",
    "Theme": "dark"
  },
  "Recommended": {
    "DefaultUnits": "mm"
  },
  "SettingsProfile": {
    "Url": "https://raw.githubusercontent.com/example/solidcraft-policy/main/profile.json",
    "Sha256": "REPLACE_WITH_LOWERCASE_SHA256_OF_PROFILE_FILE"
  }
}
```

The document key list includes `Policies.ShowManagedIndicator` (integer `0` or `1`), alongside the existing policy names.

Local policy keys win over document keys. Within the document the order is
mandatory policy, the person's saved choice, recommended value, then the default.
The related update-max-version and policy-recommended changes provide enforcement
of `UpdateMaxVersion` and application of `Recommended`, respectively. This document
uses their existing value names; it does not implement those features separately.
`SettingsProfile` can instead contain an exported settings profile object inline.
Profiles still apply only to new people, as described above.

For a built-in theme, use `Theme` in `Policies` or `Recommended`. To distribute a
theme file, add a top-level `ThemeFile` object with `Url` and `Sha256`, like the
profile reference above. The file downloads away from the window thread and must
match the lowercase SHA-256 before it replaces the cached theme. A failed download
or a bad hash leaves the last good theme in use. The ordinary `ThemeFile` policy
inside `Policies` keeps its existing local-path type.

### Publish and sign the document

1. Generate a signing key pair on the administrator's computer:

   ```sh
   solidcraft-cli config keygen config-key
   ```

   Keep `config-key` private. Distribute only the public key in `config-key.pub`.
   Both files contain lowercase hexadecimal text; the private file contains a
   32-byte Ed25519 seed and the public file contains its 32-byte public key.
2. Write `solidcraft.json`, using the example above. Export a profile if needed,
   publish the referenced files, and replace each hash placeholder with the actual
   lowercase SHA-256 of that file.
3. Sign the exact bytes of the document:

   ```sh
   solidcraft-cli config sign --key config-key solidcraft.json
   solidcraft-cli config verify --public-key "$(cat config-key.pub)" solidcraft.json
   ```

   Signing writes a 64-byte Ed25519 signature as hexadecimal text in
   `solidcraft.json.sig` beside the document. Verification needs
   only the public key. Editing even one byte of the JSON invalidates the signature;
   sign again after every change.
4. Commit `solidcraft.json` and `solidcraft.json.sig` to a public GitHub repository.
   Do not commit the private key. Use the raw file address:
   `https://raw.githubusercontent.com/<owner>/<repo>/<branch>/solidcraft.json`.
   GitHub serves raw JSON as `text/plain`; SolidCraft accepts it without requiring
   a JSON content type. Redirects must stay on HTTPS. Private repositories and
   authentication tokens are out of scope.
5. On each of the ten computers, set `ConfigUrl` to that raw file address and
   `ConfigSigningKey` to the public key's text. The signature is fetched from the
   same address with `.sig` appended. When a signing key is configured, unsigned
   documents and signatures from another key are refused. A `ConfigSigningKey` that is set but
   is not a public key, such as a number, refuses every document, and the log says why.
6. To change the fleet later, edit the document, sign it again, and commit both
   files. Each computer follows the change on its next configuration check.

The document is limited to 256 KiB. An unreachable address, invalid signature,
oversized response, or invalid JSON keeps the last good cached document in the
app's configuration directory. SolidCraft tells the person that managed
configuration could not be updated and that it is using the last good copy.
With no cached copy, only local policies apply and the notice remains visible.
Unknown keys are ignored and listed once in the log.

The document cannot disable package verification. Update packages must still match
`SHA256SUMS`, whatever a configuration document or update feed says. It can set
`UpdateFeedUrl`, though, and a feed names both the packages and their `SHA256SUMS`: whoever
can change the document can choose where updates come from. Set `UpdateFeedUrl` locally, which
the document cannot override, or sign the document and keep the key safe. Builds that carry an
update signing key check a package's signature in any case.

## A policy is not a launcher

[Managed by a launcher](updates.md#managed-by-a-launcher) is about a program that installs and
updates SolidCraft for one person. A policy is an organization's setting. The two do not affect
each other.

## Hold updates at an approved version

Set `UpdateMaxVersion` to a semantic version such as `0.51.2`. macOS uses a string
in domain `io.tangencylabs.solidcraft`; Linux and FreeBSD use a string in
`/etc/solidcraft/policy.json`. Windows uses `Software\Policies\SolidCraft`.
Invalid values count as not set. A computer already newer is never offered a downgrade.

Without a custom feed, we ask GitHub's latest endpoint as before. If that release exceeds
the cap, we make one extra request to `releases/tags/v<version>` for the approved version.
That request also counts against GitHub's rate limit. Publish the approved release under
that tag; if it is unavailable, no release above the cap is offered. The pill and
**Check now** show the organization's approval limit. With `UpdateFeedUrl`, we cap its
answer without contacting GitHub; the feed must name an approved release.
**Update now** checks the cap again after refreshing the release.
Without this policy, update behavior stays the same.
