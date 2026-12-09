# SolidCraft iPad beta privacy

This policy covers Sven Carstensen's native SolidCraft iPad beta, with bundle identifier
`com.solidcraft.app`. It describes this beta build, not the desktop app or a future service.

## Data in the app

SolidCraft processes CAD designs on your iPad. Designs, preferences and recovery copies are
stored in the app's container. The app does not require a SolidCraft account and this build
does not include advertising, tracking, usage analytics or automatic uploads of your designs
or diagnostics. Desktop update downloads and executable desktop agents are not part of this build.

API assistants are optional. Before connecting, the iPad app asks for permission for the
specific endpoint and explains the data sent. Existing configurations have no permission by
default. Permission belongs to this window's assistant configuration. Changing the endpoint
requires new permission; clear the checkbox and save in assistant settings to withdraw it.
Do this separately in other windows that have their own configured assistant. Stopping a reply
or withdrawing permission discards its eventual result; a request already started or queued
for transport can continue until the server responds or the connection times out. It cannot retract data already sent.
If you allow an API assistant and send a message, the selected endpoint receives your
conversation, attached files/pictures and model information returned by approved tools. The
endpoint applies its own privacy and retention policy and may associate requests with your
provider account using the API key. SolidCraft stores API keys in the iOS
Keychain, separately from preferences; remove a key in the assistant settings when no longer
needed. Opening an endpoint's model list also requests its available models. HTTPS requests
validate certificates, and requests do not forward credentials through redirects. A permitted
HTTP endpoint has no transport encryption. A local-network endpoint you configure may require
iPadOS local-network permission.

Downloadable plugins are disabled in this first device beta, including local packages,
URL installs and packages left by earlier builds. Their existing files are not deleted.
Only explicitly opted-in Simulator development builds can run them.

The app reads file metadata to open and save documents and maintain recovery copies. It uses
monotonic timers for input, drawing frames and autosave. These operations do not identify you
or send device measurements to a server. Interface fonts are bundled with the app; the app
does not scan system font directories.

Working copies are private in the app's Application Support directory. Copies you export to
**On My iPad → SolidCraft** appear in Files, where you can remove them. Older working documents
in that public folder remain intact; saving them asks you to save a copy through Files instead
of overwriting an externally editable original. Deleting the app removes its local container, including preferences and recovery
copies; offloading it may retain that data. Copies you exported and any device backups are
separate. Their retention depends on the destination and your Apple backup settings.
API keys are stored separately in Keychain; use the assistant settings to remove them rather
than relying on app-container deletion. Multiple windows share the app's local document storage
and configured credentials; each scene keeps its own workspace preferences and recovery entries.

## Links and files you choose to share

Links you select open in your browser. The destination website receives the browser's request
and applies its own privacy policy. This includes this policy page hosted by GitHub.

If you choose to report a problem, SolidCraft prepares an editable report. It may contain your
design's name, modeling operations and selections, errors, recent messages, and app and device
details. When you select "Open GitHub issue form", the title and, when it fits, report text are
included in the browser URL. GitHub receives that information when the form opens, before you
publish an issue. Review and remove private information before opening the form. Design files
and screenshots require separate attachment. Publishing the issue requires submitting it on
GitHub. Published issues are public and associated with your GitHub account. Project
contributors use these reports to investigate problems. You can edit your submitted report
on GitHub; GitHub manages the retention of information held by its service.

Open/import copies the file you select from a Files provider into SolidCraft's container.
Save As/export sends a copy to the provider you select. Share prepares a temporary design copy
for the iPadOS share sheet and removes it after the operation finishes. Providers and receiving
apps control their own copies and retention. Ordinary Save updates the app-local copy.

Clipboard text and pictures are read only when you explicitly paste, with the system's normal
paste permission. Copy actions write the content you selected to the system clipboard.

## Apple's TestFlight service

TestFlight is separate from the app's own data handling. Apple automatically collects beta
crash logs and usage information and shares them with the beta developer. Feedback you submit
through TestFlight is also shared and can contain screenshots, comments and contact details.
The developer uses this information to investigate problems and improve the beta, not for
advertising or cross-app tracking. Avoid including private design content in feedback unless
you want to share it for troubleshooting.

Apple explains the information collected and its retention in
[TestFlight & Privacy](https://www.apple.com/legal/privacy/data/en/test-flight/).
Apple manages retention of data held in TestFlight; deleting SolidCraft does not delete that
data. For questions or requests concerning beta feedback handled by the developer, contact
[Sven Carstensen](https://github.com/SvenCarstensen), or use the feedback contact provided in
your TestFlight invitation. Do not post private design files in a public GitHub issue.

## Changes

If a future build introduces an online service or new data collection, its policy and
in-app explanation must be updated before that behaviour is enabled.
