# SolidCraft iPad beta privacy

This policy covers Sven Carstensen's native SolidCraft iPad beta, with bundle identifier
`com.solidcraft.app`. It describes this beta build, not the desktop app or a future service.

## Data in the app

SolidCraft processes CAD designs on your iPad. Designs, preferences and recovery copies are
stored in the app's container. The app does not require a SolidCraft account and this build
does not include advertising, tracking, usage analytics or automatic uploads of your designs
or diagnostics. Online assistants, desktop update downloads and native plugin installation
are not available in this build.

The app reads file metadata to open and save documents and maintain recovery copies. It uses
monotonic timers for input, drawing frames and autosave. These operations do not identify you
or send device measurements to a server. Interface fonts are bundled with the app; the app
does not scan system font directories.

Documents appear in Files under **On My iPad → SolidCraft**. You can remove individual saved
files there. Deleting the app removes its local container, including preferences and recovery
copies; offloading it may retain that data. Copies you exported and any device backups are
separate. Their retention depends on the destination and your Apple backup settings.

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

Files you copy or share using Files or another app are handled by the provider you select.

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
