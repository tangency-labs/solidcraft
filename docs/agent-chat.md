# Agent chat

Agent chat is a side panel where you talk to a coding agent you already use (Claude Code,
Codex, Google Antigravity, OpenCode, Grok Build and others), or to a model behind an
OpenAI-compatible or Anthropic-compatible endpoint you choose (Ollama or LM Studio on your
computer, OpenAI, Anthropic, any other URL), and have it work on the design that's open. A
coding agent runs on your computer under **your own account** with that agent: SolidCraft
doesn't sell or proxy a model and needs no key for it. An endpoint's key, if it needs one, goes
into your system keychain, never into SolidCraft's settings.

For implementation details, see [the in-app agent chat design](design/in-app-agent-chat.md).

Desktop app only.

## Choosing an AI workflow

SolidCraft supports three ways to work with AI agents and models. Pick the one that fits how you work:

| Workflow | Best for | Setup | Tools & isolation |
|---|---|---|---|
| **In-app Assistant + coding agent (ACP)** | Interactive modelling inside SolidCraft with Claude Code, Codex, OpenCode, Mistral Vibe, XAI Grok, Google Antigravity, etc. | Install the agent's ACP adapter; SolidCraft detects it automatically (see [Agents](#agents)). | Uses SolidCraft's built-in `solidcraft-app` MCP server, **Attach selection** / **Pick context** pills, **Attach view**, one undo step per message, and per-agent **Ask / Edits / All** approvals. Agent shell/file tools stay off where supported. |
| **In-app Assistant + API / local model** | Running a local model (Ollama, LM Studio) or calling an OpenAI- or Anthropic-compatible API directly without installing a coding agent CLI. | **Preferences → Assistant → Add agent…**; API keys are stored in your system keychain. | Same panel, selection pills, undo grouping, and approval policy as ACP agents. Requires a model with native tool calling. |
| **External MCP client (bridged or headless)** | Driving SolidCraft from a coding agent in your terminal or IDE alongside your own repo/shell tools, or running repeatable headless scripts and CI pipelines. | `uvx solidcraft mcp` or `solidcraft-cli mcp setup` (see [Driving SolidCraft with an AI agent (MCP)](mcp.md)). | Bridged mode connects to the open desktop app (live viewport, selection, desktop management tools); `--headless` runs with no window for scripted batch jobs. |

## Turning it on and off

Everything about it is on one page: **Preferences → AI**.

- **Show AI features** (on by default) is the master switch. Turned off, SolidCraft shows nothing
  of it: no AI button, no shortcut, no menu entry, no panel, and nothing is looked for or
  started. The page stays, so you can turn it back on.
- **Show Assistant button in application bar** (on by default): the **Assistant** icon in the application bar
  row, which stays there however wide the window is. Turn it off to keep only the shortcut and
  the menu entry.
- **Connect the last-used agent when SolidCraft starts** (off by default): each launch starts
  the agent you connected last (the default one if you never connected), in the background,
  once SolidCraft has looked for the installed agents. The panel's header shows **Starting…**,
  then **Ready**, or **Connection failed** with **Retry** in place of **Connect** (the agent is
  missing, could not start, or ended while starting); the conversation says why. A design
  opened in place of the empty one SolidCraft starts with keeps the agent connected, as long
  as nothing was asked in that empty design's chat.
- **Open the Assistant panel when SolidCraft starts** (off by default): the panel (or its own
  window) is shown at each launch.
- **Keep one chat across design tabs** (off by default, under **Preferences → AI → Panel**): keep the same
  Assistant conversation and connection when switching tabs, opening linked sub-assemblies, or editing in
  place; tools always act on the active tab in front.

Neither applies when SolidCraft is started with `--control` for automation.

With AI features on, the panel opens from:

- the **Assistant** icon in the application bar;
- **Ctrl+Shift+A** (Cmd+Shift+A on a Mac), which also works from the chat's own text box;
- **View settings** (the last button of the navigation bar under the view) → **Agent chat**.

Nothing runs until you need it: SolidCraft looks for installed agents (a quick `--version`
each, in the background) when the panel or the AI page first opens, and starts an agent only
when you send a message or press **Connect** (or at launch, when you turned that on above).

## The panel

Assistant uses the shared panel layout. Narrow panels keep the conversation above
the composer. A wide floating panel places the conversation beside the provider
controls and composer when both columns have enough width. The conversation,
unsent draft and scroll state stay with the same Assistant when its placement
changes. The shared header reports the agent state and pending approvals.
The Assistant’s own native window keeps its existing layout.

Assistant fills the available side height. The compass and navigation bar use the
remaining viewport space. Clicks and scrolling over the panel stay in the chat.

A new chat shows a short introduction at the bottom of the conversation, just above the message
box, ending with the hint to type a request there (#11256).

After clicking in Assistant, keyboard input stays in the chat, including when selecting text
in an answer. Copy, Cut and Paste do not also operate on selected CAD geometry. Moving the
pointer back over the model does not change this: click outside Assistant to return the
keyboard to CAD. Closing or minimising the panel also releases it.

To select more of the conversation than fits in the panel, drag the selection to its top or
bottom edge and hold it there: the conversation scrolls, faster the further past the edge you
go, and the selection grows with it. It stays when its start scrolls out of view, and Copy takes
all of it.

In Assistant, outside the message box, Ctrl+A (Cmd+A on macOS) selects the whole conversation:
every prompt and answer, including those scrolled out of view, but not thoughts, tool cards, plans or
notices. Ctrl+C then copies them in order as plain text, each under who wrote it. Esc or a
click ends the selection; in the message box Ctrl+A selects only the draft.

From the Assistant header, choose **Export conversation as Markdown…** to save the current
chat as a `.md` file. The file preserves the original formatting of the prompts and replies
still in the chat. If a reply is arriving, the export captures the text received when you
open the save dialog. Select **Include tool details** to add the retained tool calls and results.
With this option selected, the dialog reminds you to review the file before sharing it. The file
lists attachments by name and skips the draft, thoughts, plans and approval cards.

- **Docking:** on the left, Assistant is the first panel, before vertical history and the browser.
  The drag highlight shows the actual destination bounds. Drag the panel's header (the dotted grip and the title) to the other half of the
  window and let go. The side it would land on lights up while you drag. You can also pick
  **Left** or **Right** under Preferences → AI → Panel. SolidCraft remembers the side.
- **Width:** drag the panel's inner edge. SolidCraft remembers it.
- **Its own window:** the pop-out button in the header (a window with an arrow) moves the chat
  into a window of its own, named after the design, which you can move anywhere, including
  another screen. The window's own close button closes the chat, which opens there again next
  time; **Dock** (the same place in its header) puts it back in the side panel. You can also
  pick **Own window** under Preferences → AI → Panel. SolidCraft remembers where the window
  was and how big.
- **Minimise** (the line in the header) folds the panel into a small floating strip (a side strip in the docked layout) that keeps the chat
  icon, the agent's state, and a count of anything waiting for your answer. Click the icon to
  unfold it. **Close** (×) hides the panel. Neither stops the agent; **Stop** does.
- **The agent switcher** under the title picks the agent for this conversation; switching stops
  the one running. When an ACP agent reports **configuration options** (including OpenCode V2),
  a compact inline strip below it shows the agent's model, reasoning effort, mode, and any other
  supported select options, each shown as **name · value**, wrapping when space is tight. Hover a selector for its full label and
  description. Their names and choices come from the agent: not every model offers adjustable
  reasoning effort. The model list shows every model the agent reports, up to 2,000. Changing the
  model can change or remove the effort choices. A selection is
  shown as applied only after the agent reports it; a rejected change leaves the confirmed
  selection in place and shows an error.
- **Service tier** shows the speed choices reported by the ACP agent. For endpoints configured
  with **Use OpenAI Responses API**, choose **Fast** or **Ultrafast**. OpenAI's hosted Chat
  Completions endpoint also offers **Fast**. The endpoint choice applies from the next turn.
  Choose **Provider default** to use the endpoint's configured tier. A new chat starts with that
  default. Availability depends on the model and account, and faster tiers can cost more.
  [OpenAI Fast mode](https://developers.openai.com/api/docs/guides/fast-mode) · [OpenAI Ultrafast mode](https://developers.openai.com/api/docs/guides/ultrafast-mode)
- **Older agents and API endpoints** keep their model and mode drop-downs when they report those
  choices (an ACP agent's legacy model/mode lists, or an endpoint's `/models`). SolidCraft remembers
  the last model choice for each agent and puts it back on the next session when still available.
  An endpoint's agent also keeps it as its default model. An agent that reports no choices shows
  no drop-down. When these model lists include more than one provider (Hermes and OpenCode name
  each model `Provider · model`, or say `Provider: …` in its description), the picker groups the
  models under their providers, each a header with the count of its models that a click folds or
  opens: the provider of the model in use starts open and the others folded, a search opens every
  provider with a match, and a provider folded by hand stays folded until the picker closes. Models
  with no provider named are listed under *Other*. An endpoint whose listing names its models
  `Vendor: Model` under ids `vendor/model` (OpenRouter) is grouped by vendor the same way; its rows
  read the model's name, and the id stays in the tooltip and in the search.
- **Picking a model.** Every model picker opens on a search box over the list the agent or endpoint
  gave at this connection: SolidCraft has no list of its own. The search covers ids, names and
  descriptions, and Enter takes the exact match or the first one shown. A model that isn't listed
  can be typed: **Use custom: …** takes what is in the box, for an endpoint, an ACP agent with a
  model option, or an older agent that listed models. An endpoint takes it as it is and keeps it as
  its default model. An agent may refuse it: its model stays as it was and the chat says why. Only
  an endpoint keeps a typed model for the next session; an agent gets it back only if it then
  lists it. An endpoint that can't list its models (it has no such address, or refuses the key)
  still shows its configured model, and the popup says why there are no others.
- **Reasoning effort is not permissions.** The agent's thinking setting does not change
  SolidCraft's Ask / Edits / All approval policy. Reasoning options belong to the current session;
  changing them here does not rewrite OpenCode's configuration or another OpenCode session.

Messages use right-aligned user bubbles and plain assistant text. Consecutive tool calls share
an activity group: click a row to inspect its output; failed calls have an error tint. Approval
cards retain the agent’s permission choices, and SolidCraft’s own approvals offer Deny, Always
allow and Allow once. The composer’s permission menu uses the same Ask / Edits / All policy as
Preferences, for the selected agent, and shows the actual changes used against the configured
turn limit. Queue, Send now and Stop keep their existing behavior.

## Files and pictures

A message can carry up to eight files, to show the agent what you mean: a concept picture, a
sketch, a brief, a part to fit around. That is for an OpenAI- or Anthropic-compatible endpoint,
which has only SolidCraft's tools, so the files go in the message as below. A coding agent reads
files with its own tools: it gets every file and folder by its path instead
([To a coding agent](#to-a-coding-agent)).

- **+** next to **Send** has **Choose files…** (a file dialog for the types below, several at
  once) and **Paste a picture** (the picture on the clipboard).
- **Drop files on the chat.** Files dropped on the panel (or its folded strip) attach to the
  next message, and the app doesn't open them too. While files are dragged over the chat, it says
  so. The window gives no position while something is dragged, so the drop is the chat's when the
  pointer was last seen over the chat; **+** always works.
- The files show as chips above the text box: a picture's thumbnail, the name, and × to take the
  file off. A picture is read off the window thread, so a large one never stops the window: its
  chip shows a spinner meanwhile, and **Send** waits for it. **Send** sends files with no text.
- **Pictures** (PNG, JPEG, GIF, WebP) go to the agent as they are when they are at most 2048 px
  on the long side and 3.75 MB (a picture's base64 then stays under 5 MB, so eight still fit in a
  prompt). Otherwise they are scaled down to 2048 px and re-encoded: as PNG when that fits, as
  JPEG when the picture has no transparency, halved until it fits; a GIF goes as its first frame.
  BMP and TIFF go as PNG. HEIC can't be read: export it as JPEG or PNG first. An agent that takes
  no pictures gets none, and the message says which were left out.
- **Text files** (UTF-8, up to 256 KB: Markdown, plain text, JSON, CSV, YAML, TOML, XML, SVG…)
  go in the message's text, whole as far as the message's 100,000-character cap allows: past it
  a file is cut (and says how much is missing) or named only.
- **CAD files** (STEP, IGES, FreeCAD, Rhino, STL, 3MF, OBJ, glTF) are imported into the design
  at once, as components of their own. A file joins the message once its import is in (its chip
  shows a spinner meanwhile, and **Send** waits), and the message tells the agent it was added; a
  failed import says why and the agent is told nothing of it. Taking a part's chip off the message
  leaves the part in the design (Undo removes it).
- **PDFs** (up to 12 MB) go whole as documents, so the model sees their pages, drawings and
  scans included. **Any other file** (a ZIP, a DXF) is refused: an endpoint has no tool that opens
  a file. Drop a DXF on the design instead to bring it in as a sketch.
- The conversation keeps every picture and PDF of the newest message, and two of each from the
  messages before it; older ones are swapped for a short note, as every request carries the
  whole conversation. One request carries at most 18 MB of pictures and PDFs: older ones go first,
  and a message whose own come to more isn't sent (the chat says how much it holds). An endpoint
  that doesn't take PDFs, such as some OpenAI-compatible servers, refuses the message.
- A message with pictures or PDFs that the endpoint refuses before it answers is taken out of the
  conversation, so the next message doesn't send them again; send it again to retry.
- Every file is named in the message. In the conversation the attached pictures show under it as
  thumbnails (hold the pointer over one for a bigger preview, click it to open the viewer, where
  the file's name is shown and ‹ › step through the message's pictures, together with the picture
  of the view); the other files are listed by name. Pictures in any of the formats above are
  decoded in the background, with a spinner until they are in. A photo stored turned by its EXIF
  orientation is attached upright: its chip and size are the turned picture's, and it is sent as
  upright pixels. A file that can't be attached says why.

Files stay with their message: one queued while the agent works keeps its files, and one sent
again after a sign-in sends them again. When several queued messages go as one prompt, their
files go with it, at most eight (200 to a coding agent); the rest are named in the chat and not
sent. **New chat** clears the files waiting on the chips too.

### To a coding agent

A coding agent (Claude Code, Codex, Gemini CLI…) reads files with its own tools, so it gets every
file and folder by its path, up to 200 on one message, whatever their type:

- **+** has **Choose files…** (any type) and **Choose folders…**, several at once; on macOS, whose
  file dialog chooses both together, one **Choose files or folders…**. Files and folders dropped
  on the chat attach the same way.
- SolidCraft reads nothing of them: no picture is scaled down, no text is cut, no CAD file is
  imported (drop it on the design for that). The message tells the agent each file's name, type,
  size and path, and each folder's path, so a batch of photos reaches the agent whole however
  many there are. Nothing in a folder is listed or counted (on a network share that would keep
  the message waiting); the agent lists it itself.
- Their chips show the file's type, or a folder; holding the pointer over one shows its path. The
  chips scroll past about three rows, so the text box and the conversation stay in view.
- A pasted picture has no path, so it still goes in the message, at most eight.
- Each path is a line in the message's text, which stops at 100,000 characters. A file or folder
  whose line falls past that isn't named to the agent and doesn't count as sent: shorten the
  message, or send the rest in another message.
- Claude Code reads what you sent by path, and what is in a folder listed under **Preferences →
  Assistant → Allowed folders**, without asking (and without a line in the chat), and the chat
  declines any other read of its own (see [What it can't do](#what-it-cant-do)). Another
  coding agent reads with its own tools and asks as its own mode says.

## Typing while the agent works

Each design tab has its own conversation, agent session, draft, attachments and queued messages.
A new tab starts with an empty chat and a session of its own; a sign-in the chat confirmed in one
tab still counts in the others, so a new tab doesn't mark the agent as signed out. Switching to
another tab keeps a running chat going in the background on its own design, and several tabs can
run independent chats at the same time; each tab's edits and undo history stay isolated to its own
design, and returning shows its progress or completed reply. Only **Stop**, **New chat**, closing
the design tab, or replacing the design stops a running turn. Closing a design closes its
conversation. Conversations are kept only while the tabs remain open.

When the agent itself creates a new design or opens a file, its conversation follows the new
design and the same turn continues. Its completed changes stay in each design's own undo
history. The original tab starts a fresh conversation if you return to it. Opening a file that
is already in another tab returns an error instead of displacing that tab's conversation;
select that tab yourself to continue there. Your own New or Open in a new tab leaves the
previous tab's running turn going in the background; replacing the active design stops its
current turn. Stop also cancels a file the agent is still opening.

With **Follow tabs opened by the Assistant** off (Preferences → Assistant, or the eye button in
the panel's header), a file the agent opens goes in a tab behind the one you are on, and the turn
goes on with it there. The open's reply tells the agent so (`background: true` and a `note`):
commands that need the design on screen, such as inserting a design, are refused in that tab.

The input stays enabled during a turn. **Enter** queues the message: it shows in the conversation
as a **Queued** bubble that you can **Edit** or remove (×) until it is sent. Several queued
messages go as one prompt, in order, when the turn ends normally.

- **Send now** (on the bubble, or **Ctrl+Enter** / **Cmd+Enter** in the input) stops the current
  step, waits for the agent to say it stopped, then sends the queue as the next prompt, with a
  short note that the agent's previous step was interrupted. What the interrupted message changed
  undoes as one step, like any other message.
- **Stop** (the square next to the input, or **Esc** in the input) stops the agent and keeps
  the queue: the bubbles wait for **Send**. With an AI provider (an API connection), a script or
  batch that is running ends too and its steps are undone, which the chat says ("Stopped, 3 steps
  undone"). If you changed the design in the meantime, the steps stay, and the chat says that.
  So do steps in another tab's design when each tab has its own conversation. A step
  already computing finishes first; after 30 seconds the message ends without waiting for it. If an external ACP agent does not finish its cancelled
  prompt within five seconds, SolidCraft disconnects it and stops its process in the background.
  Completed design changes stay undoable, and the queue stays put. Reconnect to start a new agent session.
- **New chat** (the header button, **Ctrl+Shift+L** / **Cmd+Shift+L** with the chat focused)
  stops what runs, clears the conversation, the queue and the files on the chips, and starts a
  fresh session on the same agent, keeping the agent and its mode. It asks first when a message
  is running or queued, or files are waiting. With an AI provider, a script or batch it stops
  halfway is undone as with **Stop**, and the new conversation starts by saying so, or by saying
  that the steps stay because you changed the design in the meantime. The design's undo history is
  otherwise untouched.

When you change the design yourself between two messages (a parameter, a feature, an undo, the
History marker), your next message tells the agent so first, in a short note the conversation
doesn't show: which parameters changed and from what to what, which features are new, edited or
removed, and where the History marker went. The note asks the agent to read the design again
instead of picking edges and faces where they were before. A new chat or a new agent session has
seen nothing yet, so its first message carries no note.

## Agents

Preferences → AI → **Agents** lists every agent the chat can use, each with its kind (a program or
an endpoint), version or model, whether it looks signed in, **Test**, **Default** (the one a new
conversation starts with), its own permission setting, and **Edit** and **Remove** for the ones you added.

### Found by themselves

SolidCraft looks for agents that speak the [Agent Client Protocol](https://agentclientprotocol.com)
on your `PATH` and in the usual install folders a desktop app's `PATH` often misses (npm's
global folder, nvm, Volta, bun, `~/.local/bin`, `~/.grok/bin`, Homebrew, `%APPDATA%\npm`). For each one it
shows its **version** (from `--version`, given three seconds) and whether a **login was found**.
Version checks and agent sessions also use those folders on their `PATH`, so adapters can find
runtimes such as Node when SolidCraft is opened from Finder or the Dock. Existing absolute
`PATH` entries keep their order; no shell startup files are run.
If a detected Node adapter fails with `SyntaxError: Unexpected token 'with'` on an older Node,
SolidCraft checks these folders for a Node version that supports import attributes. For an
adapter with an `env node` shebang, it retries with that Node and keeps the same interpreter
for the chat session, including programs the adapter starts. These extra checks run in the
background with a shared three-second limit for finding Node. Working adapters keep their
original launch command. If no suitable Node is found, the agent's error names the old version
and asks you to update Node and press **Refresh**.
SolidCraft only checks whether the agent's own login file (`~/.claude/.credentials.json`,
`~/.codex/auth.json`, `~/.gemini/oauth_creds.json`, …) or one of its key variables exists. It never
reads the file and never starts the agent to find out. On macOS Claude Code keeps its login in
the keychain, so SolidCraft doesn't guess there. A found login file may be expired: **Test** or a
chat connection verifies it. A successful ACP connection shows **signed in**; an authentication
rejection shows **not signed in**. These results apply to that agent until a newer connection
result or **Refresh**, which checks the installed agents again. An unrelated connection error
doesn't change the last known login state.

| Agent | What to install |
|---|---|
| Claude Code | `npm install -g @agentclientprotocol/claude-agent-acp` (the ACP adapter for Claude Code) |
| Codex | `npm install -g @agentclientprotocol/codex-acp` |
| Google Antigravity | Google's ACP server, a separate download from Google's `agy` command (which has no ACP mode): take the zip for your system from the [ACP registry](https://agentclientprotocol.com/registry), unzip it and put `agy_acp_server.par` (`agy_acp_server.exe` on Windows) on your `PATH`. The zip also holds `localharness_external`: leave the two together. It signs in itself (browser). |
| OpenCode | `npm install -g opencode-ai` (`opencode acp`) |
| Mistral Vibe | `uv tool install mistral-vibe` (`vibe-acp`) |
| XAI Grok | [Grok Build installer](https://docs.x.ai/build/overview), then `grok login` (`grok agent stdio` speaks ACP) |
| GitHub Copilot CLI, Qwen Code, goose | listed with their install command when missing |

The panel lists agents that aren't installed with their install command and a **Copy** button.
To copy an installation command during an active chat, open **Add agent…**, choose
**Installed agent**, and expand **Not installed**.

For Mistral Vibe, put `vibe-acp` on your PATH and refresh the agent list. Follow Vibe's sign-in
prompt, run `vibe --setup` in a terminal, or set `MISTRAL_API_KEY` before launching SolidCraft.
See [Mistral's ACP setup guide](https://docs.mistral.ai/vibe/code/use-vibe-in-other-ides).
**Refresh** looks again after you install one. An agent whose program is there but fails its
`--version` check without printing a version (an install that didn't finish, such as an npm
install whose setup script didn't run, or a program built for another kind of computer) is
still listed, marked **does not start** with the system's reason. Connecting to it first says
why and gives its install command; reinstall it until `--version` works in a terminal, then
press **Refresh**. A check that runs out of time is not counted as a failure. **Test** starts an agent briefly, asks it for a
session and ends it again.

### Flatpak

The Flatpak sandbox has no home-folder or network access by default. Agents installed
through nvm or `~/.local/bin` can therefore work in a terminal while SolidCraft reports
that no agent was found. For Claude Code and its ACP adapter, run:

```sh
flatpak override --user io.tangencylabs.solidcraft --filesystem=~/.nvm:ro --filesystem=~/.local/bin:ro --filesystem=~/.local/share/claude:ro --filesystem=~/.claude --filesystem=~/.claude.json --share=network
```

These permissions apply to SolidCraft for your user account:

- `~/.nvm:ro` exposes Node and globally installed npm adapters read-only.
- `~/.local/bin:ro` exposes locally installed executables read-only.
- `~/.local/share/claude:ro` exposes Claude Code's native installation read-only,
  including the targets of links in `~/.local/bin`.
- `~/.claude` and `~/.claude.json` allow Claude Code to read and update its sign-in
  and configuration files.
- `--share=network` lets the adapter reach its service. It also gives SolidCraft
  network access, including making an enabled control server reachable from the host.

Restart SolidCraft after applying the override. Other agents or installation folders
may need different filesystem permissions.

Starting from a computer with no Node, these steps set up Claude Code for the Flatpak. They were
tested on Linux Mint:

1. Install Node through nvm, not the distribution's package. A package such as `nodejs` from
   `apt` can be too old, and it installs to `/usr/bin`, which the sandbox can't see. Install
   nvm with the command from the [nvm README](https://github.com/nvm-sh/nvm#installing-and-updating),
   open a new terminal, then run `nvm install --lts` and check it with `node -v`.
2. Install Claude Code and its adapter:

   ```sh
   npm install -g --allow-scripts=@anthropic-ai/claude-code @anthropic-ai/claude-code
   npm install -g @agentclientprotocol/claude-agent-acp
   ```

   Newer npm versions skip a package's setup script unless it's allowed. Without
   `--allow-scripts`, Claude Code installs but its setup doesn't run. Check it with
   `claude --version`.
3. Run `claude` once and sign in. Claude Code needs a Pro, Max, Team or Enterprise plan, or an
   Anthropic Console account; the free Claude plan doesn't include it. Then quit it; it doesn't
   need to trust your home folder for SolidCraft to use it.
4. Run the `flatpak override` command above. **Preferences → Assistant** shows the same command
   with a **Copy** button.
5. Quit SolidCraft completely and start it again. **Preferences → Assistant → Agents** then lists
   Claude Code with **login found**.

The adapter includes the Claude Code engine itself, so steps 2 and 3 can likely be shortened to
installing only `@agentclientprotocol/claude-agent-acp` and signing in from the panel (see
[Signing in](#signing-in)). That shorter path hasn't been tested with the Flatpak yet.

### XAI Grok

Install **Grok Build** and run `grok login` in a terminal to sign in with your Grok account.
In SolidCraft, open **AI → Refresh**, select
**XAI Grok**, then **Connect**. You can make it the default under
**Preferences → AI → Agents**.

SolidCraft reuses Grok Build's sign-in in `~/.grok/auth.json`; it checks only whether that file
exists and does not read or copy its tokens. If sign-in is needed, the panel offers Grok's own
sign-in methods. You can also run `grok login` again and reconnect. Grok controls model access
and usage limits for your account. This connection does not require an API key in SolidCraft.
Grok Build also supports `XAI_API_KEY` for users who choose API authentication.

### Add agent…

- **Installed agent:** your own entry for an installed agent, for example with other arguments.
- **Custom command:** any other program that speaks ACP on stdin and stdout, such as
  `my-agent --acp`. SolidCraft starts it directly, not through a shell.
- **OpenAI-compatible API:** a preset (Ollama `http://localhost:11434/v1` first, then A to Z:
  AI/ML API `https://api.aimlapi.com/v1`, AIGROW `https://aigrow.gg/v1`, Atlara
  `https://api.atlara.ai/v1`, Atlas Cloud `https://api.atlascloud.ai/v1`, bf16.ai `https://api.bf16.ai/v1`,
  Cheaper Inference `https://api.cheaperinference.com/v1`, DeepSeek `https://api.deepseek.com`,
  dory2-metal `http://localhost:8427/v1`, Google Gemini
  `https://generativelanguage.googleapis.com/v1beta/openai`, Hopscotch `https://api.hopscotchlabs.ai/v1`,
  LLMTR `https://llmtr.com/v1`, LM Studio `http://localhost:1234/v1`, Mammouth AI
  `https://api.mammouth.ai/v1`, Mistral AI `https://api.mistral.ai/v1`, Morse
  `https://inference.trymorse.ai/v1`, OpenAI, OpenClaw `http://localhost:18789/v1`, OpenCode Go
  `https://opencode.ai/zen/go/v1`, OpenRouter `https://openrouter.ai/api/v1`, Qwen
  `https://dashscope-intl.aliyuncs.com/compatible-mode/v1`, Rapid-MLX `http://localhost:8000/v1`,
  UnoRouter `https://api.unorouter.com/v1`, Verda `https://inference.verda.com/v1`, Wafer `https://pass.wafer.ai/v1`) or a custom URL, the model name, and an optional key.
  For OpenAI models that need function tools with reasoning, turn on **Use OpenAI Responses API**
  in the agent's settings. This routes requests to `/responses` and lets the model continue
  reasoning after a tool call. Keep the base URL at `https://api.openai.com/v1` and choose a
  reasoning effort the model supports. Turn the option off for endpoints that use Chat Completions.
  OpenCode Go models are routed to their endpoint by themselves (`/responses`,
  `/messages` or Gemini for those families, `/chat/completions` for the rest),
  each conversation request carrying the session header Go asks for, so one
  preset covers every model.
  A model the list does not know is retried on the next protocol when Go names
  the mismatch.
  For OpenClaw, turn on its chat endpoint (`gateway.http.endpoints.chatCompletions.enabled` in its
  config) and use its gateway token as the key; the models it lists are its agents, such as `openclaw/default`.
- **Anthropic-compatible API:** a preset (Anthropic, DeepSeek `https://api.deepseek.com/anthropic`,
  Qwen `https://dashscope-intl.aliyuncs.com/apps/anthropic`) or a custom URL, for an endpoint that
  speaks the Anthropic Messages API (`{base}/v1/messages`). This covers Anthropic itself and
  providers that offer an Anthropic-compatible endpoint, such as DeepSeek and Qwen.
- The **Model** picker lists the endpoint's models, without a key where the endpoint allows that
  (OpenRouter does), once you leave the address and key fields; opening it asks again after a
  failure. You can also type a model. When an endpoint names the API of each listed model in
  `type` (AI/ML API does), only chat models are listed, and a model listed more than once
  appears once.
- An endpoint's card under Preferences → AI → **Agents** has the same **Model** picker. While the
  agent isn't running, opening the picker lists the models (just viewing the page asks nothing),
  and a pick becomes the model for its next connection. While it runs, a pick changes the chat's
  model at once.
- The key goes into the system keychain (Keychain on macOS, Credential Manager on Windows, the
  Secret Service on Linux). By default it is only sent over HTTPS or to this computer. **Test** asks an
  OpenAI-compatible endpoint for its models; an Anthropic-compatible one gets a short message,
  because not every such endpoint lists models (Qwen's has no model list). For these agents
  SolidCraft runs the conversation itself, with the same tools, limits and questions as for a
  coding agent, and no cap on model requests per message (Stop ends it). **Request timeout** is how long one model request may
  take: 300 s by default, from 30 s to a day. A slow local model (a large model on modest
  hardware, or a long message with many tool results) may need more; raise it here or in the
  endpoint's entry under **Agents**, where a change applies from the next request. A request that
  runs out of time ends the message with the limit it hit and where to raise it. **Reasoning
  effort** is optional and empty by default: nothing is sent and the provider's own default
  applies. When set, the value goes out as `reasoning_effort` on each `/chat/completions`
  request; accepted values differ per provider and model (for example `low`, `high` or `max`).
  A value you set is never replaced by SolidCraft: if the endpoint refuses it, the refusal is
  shown instead of being retried with `none`.

**Edit** on an agent you added opens the same dialog filled with its name and command, or its
protocol, endpoint, model and request timeout, and **Save** changes it in place: it keeps its id,
its permission setting and the tools you always allow for it. A stored key is never shown: leave
the key field empty to keep it, or type a new one to replace it. Moving an endpoint with a key to
a plain `http://` address elsewhere requires the confirmation described below. The running
conversation takes a new request timeout at once; a new command, endpoint
or model applies the next time the agent connects.

For a private or on-premises OpenAI-compatible endpoint that requires a key over HTTP, enable
**Allow insecure HTTP** in its Add/Edit dialog and confirm the displayed endpoint. This option is
off by default and applies only to that endpoint. The API key and conversation travel unencrypted:
anyone with access to the network may read or change them. Use it only on a network you trust.
The key remains in the system keychain. **Test**, model discovery and chat all use the same
permission; redirects are not followed. Changing the URL or preset clears consent and requires
confirmation again. Turning the option off keeps the stored key and disconnects that endpoint's
conversations, including those in other document tabs.

For Ollama, choosing a model checks its reported capabilities in the background. If its
capabilities list lacks `tools`, a warning below the model picker explains that the model can
only chat and suggests choosing one with tool support. Results are cached in memory per base URL and
model, with a limit of 128 entries. SolidCraft recognises Ollama through `/api/version` at the
endpoint's origin or the Ollama preset. Failed checks and older servers without a capabilities
field show no warning. The check never blocks sending a message.

### Local models

Choose a model that supports native tool calling to read or change the design. With Ollama,
look for `tools` in the model's capabilities; a model that only supports chat cannot operate
SolidCraft. Other OpenAI-compatible endpoints also need a model with native tool support.

If tools were available but a completed turn made no tool calls or changes, the panel shows a
short notice when the reply was empty, or when an explicit edit request received only text.
Ordinary answers to questions do not show it. Edit requests are recognised conservatively from
English opening words such as “make”, “rename”, or “can you move”; other phrasing may stay quiet.
Cancelled and failed turns keep their existing messages. Text describing a call is never run.
A reply that stopped at its length limit, or that the model declined, says that instead of the
tool-calling notice: an endpoint reports it as `max_tokens` or `refusal` (Anthropic), or as
`length`, `content_filter` or a refusal (OpenAI-compatible). A tool call cut off at the length
limit is not run.

### An agent inside WSL (Windows)

An agent installed inside WSL keeps its own settings, skills and sign-in there. Add it as a
**Custom command** that starts it through `wsl.exe`, for example:

```
wsl.exe -d Ubuntu -e bash -lc claude-agent-acp
```

`bash -lc` runs your login shell's setup, so the agent is found where your `PATH` puts it (npm,
nvm, Volta). When the command's program is `wsl` or `wsl.exe`, SolidCraft gives the agent its
working folder and the `solidcraft-app` server's program as WSL shows them (`C:\Users\…` becomes
`/mnt/c/Users/…`). The server itself still runs on Windows and reaches the app at `127.0.0.1`, so
this works with WSL's default networking. If you moved WSL's drive mounts away from `/mnt`
(`automount.root` in `/etc/wsl.conf`), those paths won't match and the agent can't start the server.

## Signing in

If a coding agent isn't signed in, it says so and the panel shows **Sign in to the agent** with
the agent's own ways to sign in:

- **A command for a terminal**, e.g. `claude-agent-acp --cli auth login --claudeai`, with a **Copy**
  button. Run it in a terminal, sign in there, then press **I've signed in: connect again**.
- **A button** for agents that sign in by themselves (Codex's ChatGPT login opens your browser).
- **A variable to set** for agents that take a key from the environment. The panel has no field
  for a coding agent's key, on purpose.

Whatever you typed before signing in is sent once the agent is ready.

## What the agent can do

The agent reaches the open design only through SolidCraft's own tools (the
[MCP server](mcp.md)), which SolidCraft hands it when the chat starts. SolidCraft starts that
server from its own program: the app is also the command-line tool (`solidcraft --cli mcp
--connect …`, bridged to the open window), so the chat needs no other file. `SOLIDCRAFT_CLI`, when
it names a `solidcraft-cli`, is started instead. That server is named
`solidcraft-app`, so an MCP server you set up yourself under the name `solidcraft` (as in
[client configuration](mcp.md#client-configuration)) doesn't take its place. Claude Code gets no
other MCP server in the chat: not the connectors of your claude.ai account (Google Drive and
the like), nor the servers in your own Claude Code configuration. Other coding agents may still
load servers you configured for them:

- **Read the design:** list commands, inspect features, sketches and parameters, measure,
  take pictures of the view.
- **Change the design:** run any modelling command, alone or in a batch. Changes show in the
  window as they happen.
- **One undo per message:** everything the agent changes while answering one message becomes
  a single undo step, named after your message. The conversation shows *N changes, one undo
  step* with **Undo these changes** while nothing else has happened since.
- **Review a hole before cutting:** ask the Assistant to propose a simple hole on an existing
  body and show it before applying. The review card lets you adjust the position, diameter and
  depth in millimetres. Leave depth empty for a through hole. The viewport shows the proposed
  cut without changing the design. **Apply** uses the values shown in the preview, and **Cancel**
  dismisses the proposal. Changes to the design or a switch to another tab invalidate the review.
  The Assistant requests this with a standalone `execute` call for `assistant.review_hole`, with
  `{target, position: [x,y,z], diameter, depth?}`. It returns the ordinary Hole result after Apply.
- **Show in model:** when a message adds or edits features, its changes card counts them.
  In a Model view, choose **Show in model** to highlight the features whose edits still match
  the Assistant's changes. **Hide highlight** clears the highlight. Closing Assistant,
  changing the design, switching tabs or undoing also clears it.
- **Tool cards:** each tool call shows as a card with its state; click it to see what it returned.
- **The agent's pictures** show in the conversation. Hover and click work as for **Attach view**.
  - One a tool returned (a picture of the view, say) shows under the call's card, also while the
    other calls around it are folded. PNG, JPEG, GIF and WebP are shown: from a coding agent's call
    at most eight of up to 4 MB, from an endpoint's at most four of up to 3.75 MB. Others stay a
    word in the call's result. Codex leaves the middle out of a result over 1 MB. For a picture of
    the window, SolidCraft shows the one it took for that call, reduced to 2048 pixels; any other
    picture that big stays a word.
  - A picture file on this computer that a call links to shows there as well. It is read when the
    call links it, and once more when the call ends if it was read before that, in case the call
    wrote it meanwhile. A later version of the file never takes its place; one over 4 MB is kept
    reduced to 2048 pixels. One that isn't there yet is read when the call links it again.
  - A picture file the answer names (`![caption](/path/to/picture.png)`, or a link to a picture
    file) shows under its caption, in headings and tables too. The path must be absolute and on this
    computer: a picture on the web shows as a link and is never fetched, and an address of another
    computer (`//host/…`) is never opened. On macOS and Linux a mounted network drive is read like a
    local folder. On Windows a drive that leads to a network share counts as that share: only an
    allowed folder there, or a file you sent, is read without asking, as for the agent's commands
    ([mcp.md](mcp.md)). A picture elsewhere on a share that a call links to isn't read. A link in a
    folder that leads to a share elsewhere isn't followed, because Windows would sign in there: its
    picture can't be read. A path with `%20` in it is tried as written, then with a space.
  - A file an answer names is drawn by itself only where the agent may read without asking you. The
    agent is the one running in the chat; while none runs, the one that ran in it last. For a
    coding agent that is the chat's working folder, your **Allowed folders** (unless your
    organization sets the permissions), the system's temporary folder, and what you sent by path.
    For an endpoint's model it is the working folder and the allowed folders, and only with **Do
    everything** or an **Always allow** for `canvas.insert`, the command it reads a picture file
    with. Links are followed first, so a link out of such a folder counts as the file it leads to.
    Any other file shows the path of the file that would be read and **Show picture**, which draws
    that one file in this chat.
  - When what the agent may read changes, each file that isn't drawn yet is looked at again.
  - The file an answer names is read again when its picture is decoded again (see below): one deleted
    meanwhile stays on show until then. One that can't be read is tried once more when the message is
    answered.
  - The conversation keeps the newest 64 pictures the agent sent or its tools returned. One answer
    draws at most 64 files; the others show as their path.
  - A picture is decoded only when its place in the conversation is on screen. Its size, from the
    file's header, holds that place. The 16 drawn last keep their decoded pixels, as do all on
    screen; an older one is decoded again when you scroll back to it. Three threads read and decode
    the pictures of every chat.
- **Formatted text:** the agent's answers show as Markdown: headings, lists, quotes, tables, code
  blocks (with **Copy**), bold, italic, `code` and links (web links only; each link is a button
  that opens it in your browser). A wide table scrolls sideways; one without the `|---|` line
  under its header, or with more than 200 rows or 2000 cells, shows as plain text. What you type, and the agent's thoughts, stay plain text.
- **Attach view:** tick it to send a picture of the current view with your message, for agents
  that take pictures. The picture is taken when the agent starts on the message and then shows as
  a small thumbnail under it. Hold the pointer over the thumbnail for a bigger preview that stays
  while you do; click it to open the viewer (the message's pictures one at a time, with **‹** and
  **›** or the arrow keys, closed with Esc or a click outside). A long message scrolls inside its
  box, so **Send** and the buttons beside it stay in view.
- **Attach selection:** on by default (untick it for a message that should go without); it sends what is selected in the model with your message, so the
  agent knows what "this edge" or "that feature" is. The box shows how many things are selected, counted as you clicked them (the two halves of a rim you clicked once are one).
  Faces and edges go with the names and numbers the agent's tools take and with their size and
  place (so they can be found again after an edit), features with their name and kind, bodies with
  their name. The agent gets them as text after your message; the conversation shows your message
  as typed (picks as pills) with the things that are not in a pill as chips below it, grouped (Elements, Features, Bodies) with a count;
  hover a chip to light its target in the model and to see what the agent was told about it. A chip
  whose target has since left the design (deleted, or changed so its face or edge is gone) is
  struck through, with a note on hover. At most 64 things go with one message; the
  rest are counted ("+N more"), not dropped silently. The selection is read when you send, also for
  a message that waits in the queue.
- **Pick context:** press it to choose what the message is about on purpose. A picker opens with
  three lists, **Elements** (faces, edges, vertices), **Features** (steps of the timeline) and
  **Bodies**. A click in the model goes into the list that is active (click a list to make it
  active). A step clicked in the History or the Browser goes into Features, and a body clicked in
  the Browser into Bodies, whichever list is active. Click a picked thing again to take it out.
  The arrow beside a list shows what it holds by name, as in every dialog; the × on a name takes
  it out. **OK**
  puts the pick into the message as a **pill**, `«1: Plate · 3 faces»`, at the text cursor (at the
  end when the box was never used). Typing `@` where a word starts does the same: the `@` is
  taken out and the picker opens, and the pill goes where it was. Pick as often as you like; each
  pick is a pill of its own, so "make `«1: …»` match `«2: …»`" says which is which. A pill is part
  of the text: it is edited, selected, cut and pasted like text, drawn as a pill, and Backspace
  or Delete next to it takes it whole (taking the mark out drops the pick). Hold the pointer on a
  pill to light its target in the model and to list what it holds; a pill whose target has left
  the design is struck through. The agent gets your text with the marks numbered 1, 2, 3 in
  reading order, and under it each numbered group with the faces, edges, features and bodies in
  it; what **Attach selection** adds is listed apart, as not placed in the message.
  **Cancel**, or **OK** with nothing picked, adds nothing.
- **Save notes:** off by default, and a choice of each design. Ticked, each message that changes
  the design leaves a note in it: the time, the agent, your request (up to 500 characters) and
  the features and parameters the agent changed. The agent is also asked for its reason: one or
  two sentences on what it decided and why, which it writes into the same note. The notes are
  saved in the design file, so whoever gets the file gets them too. Unticking stops the
  automatic notes and keeps the old ones; a note you ask the agent for is still written. To take
  them out, open the menu (⋯) in the panel's header, choose **Delete saved notes** (there while
  the design has some, with their number), and save the design. It undoes as one step. The
  version before a save stays beside the design as its `.bak` file, which holds the notes until
  you save again. A component saved to its own part file, and a package without history, take no
  notes along; a package with history takes the design's own. Agents and scripts can also write,
  change and delete single notes: `design_notes.add`, `design_notes.update`,
  `design_notes.delete`.

## Custom instructions

Preferences → AI → **Custom instructions** holds your own text for the agent: how you like to
work, rules to keep to ("don't start a new design from the chat", "sketch on XZ with explicit
plane vectors"). Every chat starts with it, after SolidCraft's own note about where the agent
is, by the same route that note takes: the system prompt of an endpoint's requests, or the
session an ACP agent opens. An agent that reads neither doesn't get it. A change applies from
the next chat (**Connect** or **New chat**), not to the one running. Blank text adds nothing;
at most 24000 characters are kept.

They are for this chat only: an MCP client you run yourself keeps its own instruction files,
and one text applies to every design.

## Permissions

Preferences → AI → **Permissions** decides what the agent may do without asking, for every agent;
each agent can have its own setting in its row.

- **Ask first:** every change to the design and every file action waits for **Allow**,
  **Always allow** or **Deny** in the panel.
- **Make edits** (the default): modelling commands run at once. Throwing away unsaved changes and
  undoing past the start of your message still ask. The rest depends on the agent:
  - An agent installed on your computer (Claude Code, Codex and others) saves, opens, exports,
    imports and runs plugins without asking. It can reach your files without SolidCraft too, so a
    question would protect nothing.
  - A model used through an API reaches your files only through SolidCraft. Saving, opening,
    exporting, importing, starting a new design and any command given a file name still ask.
- **Do everything:** nothing asks, except before a model used through an API runs a plugin. The page
  warns you: the agent can then save, overwrite and replace your design.

An installed agent's pictures never ask, in any of the three.

**Always allow** remembers that command for that agent. The page lists what you allowed this way,
per agent, with **Reset**.

Installed plugins are tools too (`<plugin>.<entry>`, see [Plugins as tools for
agents](plugins.md#plugins-as-tools-for-agents)). When a model used through an API calls one, the
call always waits for **Allow** or **Deny**, in every mode and after **Always allow**: running a
plugin's code needs your go each time. So does opening a file with an importer plugin
(`file.import`, or `doc.open` of a file an installed importer opens), alone or in a batch. For an
installed agent only **Ask first** asks. The plugin opens none of its own dialogs.

Two of the agent's own modes change what SolidCraft's tools may do:

- **Plan mode.** While the agent plans (Claude Code's or OpenCode's **Plan**, in the panel's
  header), nothing in the design changes. A modelling command, a file action or a Hole review is
  refused, whatever the setting above and even after **Always allow**, and the chat says why; so
  is a change that was waiting for **Allow** when the agent started planning. The agent can still
  read the design, measure it and take pictures of it. Only an answer to the plan's question
  while its message is in progress approves it.
- **Yes, manually approve edits.** When you approve a plan with this answer, every change to the
  design waits for **Allow** or **Deny**, as with **Ask first**; a command you allowed with
  **Always allow** still runs. That lasts until the agent's mode changes again (you pick another
  mode, or it plans again) or **New chat**. Approved with another yes (auto-accept edits, auto
  mode), changes follow the setting above.

These settings cover SolidCraft's tools. A coding agent's own tools (its shell, its file edits)
follow the agent's own mode, which you pick in the panel's header. When an agent asks before
using one of the chat's own SolidCraft tools and names it exactly as the Claude adapter does
(`mcp__solidcraft-app__batch`), SolidCraft answers for you, since its own gate checks the call;
nothing shows in the chat for it. So it does when Claude Code reads something you sent
by path in this conversation or something in a listed folder, or writes its plan or reads it back, and it declines any other
read or write of Claude Code's whatever the mode (see below). Any other question appears in the
panel, including a SolidCraft tool an agent words differently and a SolidCraft MCP server you
added to an agent other than Claude Code yourself. With **Do everything**, or after
**Always allow**, those questions are answered the
same way, also without a line in the chat.

What counts as "a command given a file name", which a model used through an API asks about: a parameter that holds a file or folder (`file`,
`dir`, `output`, …), or `path` and `source` when the value reads like a file name (a separator, `~`,
a leading dot or a known extension), or any value of those in a command that exports, imports,
saves, opens or inserts. A sweep's or pattern's `path` (curve ids) and an occurrence's `path`
(ids) are geometry and run without a question.

## What it can't do

- **Files wait for you** with **Ask first**, and for a model used through an API with **Make edits**
  too (see [Permissions](#permissions)). **Cancel** or **Stop** declines everything that's waiting,
  and a question nobody answers is declined after four minutes.
- **A model used through an API stays in its folders,** also after you allow: the design's folder,
  the recovery folder, the Assistant's own working folder (`<data folder>/agent-chat/work`,
  subfolders included), and any extra folders you add under **Preferences → Assistant → Allowed
  folders**. A file refused as outside these folders names that setting. A `batch` script given by its
  path is the exception: it can't be read from a folder listed there.
- **An agent installed on your computer has no folder limit** (Claude Code, Codex and others). It
  saves and opens files in every folder you can, even when folders are listed there. SolidCraft
  writes these files itself, so the agent's own sandbox does not limit where its SolidCraft tools
  save. To see each save before it happens, choose **Ask first**.
- **An optional limit per message.** There's none by default. Untick **Unlimited** on the AI
  page to cap the changes the agent may make per message (it starts at 24). Reading the design
  doesn't count. At the limit, it's told to stop and report what's left; send another message to
  let it carry on. **Stop** always works.
- **No crash reports,** whatever the permissions. Crash reports can hold other designs and file
  paths.
- **Not the rest of the app.** It can't click the interface, change settings, quit, or drive the
  chat itself, whatever the permissions. So it can't save, switch, rename, import or delete a
  settings profile or a saved layout, reset the toolbar or the app bar, or set the defaults of new
  windows; it can list them. Nor can it use the commands that set a preference: the graphics
  preset, ambient occlusion, the shadow's style, the scale bar, the view angles, quick
  measurement, dimensions on a click, the origin axes across the view, how isolated-away parts
  show, the view navigator, the floating or compact layout, the ribbon as tabs only, where the
  history sits, and projecting a face's edges into a new sketch. It can change what the window
  shows, as you can with one click: the camera, the grid, the visual style, the shadow on or off,
  perspective, the navigation bar, which parts are isolated or hidden, which panels, views and
  windows are open and where, and what a click selects. SolidCraft starts the next time with much
  of this as it was left, whoever changed it.
- **Its own tools stay off where we can turn them off.** SolidCraft declares no file system and
  no terminal to the agent, runs it in an empty working folder of its own, and asks the Claude
  Code adapter for a session with none of its own tools but the one that ends plan mode, its read
  tools and the file-writing tools it writes only its plan with (below), and with SolidCraft's
  MCP server as its only one. Your claude.ai connectors, your own MCP servers, and Claude Code's
  shell, web, scheduling and messaging tools aren't there.
- **Claude Code reads only what you sent or listed.** Its read tools (Read, Glob, Grep) are on, but they ask
  before every read. The chat allows a read inside a file or folder you sent by path in this
  conversation or a folder listed under **Preferences → Assistant → Allowed folders**, and of its own
  plan (below), and declines any other without asking you, whatever
  the mode and even after **Always allow**: a file you didn't send, a search whose pattern starts
  at a root or your home folder or steps up with `..`, or a link in a folder you sent that leads
  out of it (a path counts once links are followed). To let it read another file, attach it or list
  its folder.
  **New chat** starts with nothing sent.
- **Claude Code writes only its plan.** In plan mode (the **Plan** choice in the panel's header)
  Claude Code writes its plan to a file, then asks you to approve it: the plan is shown in that
  question, so you see what you approve, and again after you ask for a change. That question
  always waits for you, even with **Do everything**. Its Write and Edit
  tools are on for that and ask before every write. The chat allows a Markdown file right in
  Claude Code's plan folder (`plans` in the chat's working folder, not `~/.claude/plans`) and
  declines any other write without asking you, even with **Do everything**. Plans not changed
  for a week are deleted when the agent next starts.
- Its read and write tools are on only when the agent's command names the Claude Code adapter
  (`claude-agent-acp`, or the older `claude-code-acp`); started any other way, through a script
  of your own say, it can neither read nor write. If it ever reads or writes without asking
  first, the chat stops the message and says so.

When the panel's agent is stopped, another agent is picked, or SolidCraft quits, the agent and
every program it started (the CLI it wraps, its MCP server) are stopped.

## Privacy

Nothing goes anywhere except to the agent you run, or the endpoint you added. SolidCraft starts
a coding agent as a program on your computer and talks to it over its standard input and
output. What the agent sends to its own service, under your account and that service's terms,
is between you and that service, exactly as when you use the agent in a terminal. SolidCraft
never sees, stores or passes on a coding agent's password, token or key. An endpoint's key is
kept in the system keychain and sent only to that endpoint. SolidCraft's own connection to the
agent's tools uses a random per-launch token in a file only you can read, which never passes
through the agent.

## Troubleshooting

- **An installed agent is missing or marked *does not start*.** Run the agent's own `--version` command in a terminal to verify its installation finished cleanly, then click **Refresh** under **Preferences → Assistant → Agents**. If a Node-based adapter fails with `SyntaxError: Unexpected token 'with'`, install a newer Node (for example via nvm) and click **Refresh**. On Linux Flatpak, apply the `flatpak override` permissions under [Flatpak](#flatpak) and restart SolidCraft completely.
- **The agent reports it is not signed in.** A cached login file can expire. Click **Test** in **Preferences → Assistant → Agents** or follow the **Sign in to the agent** card in the panel (run the shown CLI command in a terminal or complete browser sign-in), then press **I've signed in: connect again**.
- **Saving, exporting, or opening a linked design is refused.** With **Ask first**, and for a model used through an API with **Make edits** too, file actions wait for your **Allow** in the panel. A model used through an API also stays in its folders after approval. Add extra directories under **Preferences → Assistant → Allowed folders**; they count from the next request on. An agent installed on your computer has no such limit.
- **The chat says SolidCraft could not find its own program to start as the agent's tools.**
  Releases before the chat started the app itself looked for a `solidcraft-cli` file beside the
  app and said "solidcraft-cli was not found next to the app" without one. Every package of 0.58.3
  ships that file (see [the CLI in each package](mcp.md#the-cli-in-each-package)), so the message
  meant a build from source (`cargo run -p solidcraft` builds no `solidcraft-cli`) or an app copied
  out of its folder without it. Update SolidCraft, keep `solidcraft-cli` beside the app, or set
  `SOLIDCRAFT_CLI` to the path of a `solidcraft-cli`, then connect again.
- **A turn looks stalled.** Check the panel for a pending **Allow / Deny** approval card (unanswered approvals time out after four minutes). Press **Stop** (or **Esc** in the input) to cancel; an ACP agent that does not finish cancelling within five seconds is disconnected in the background while keeping completed changes undoable.
- **You also need the agent's shell, git, or workspace file tools.** The in-app Assistant intentionally withholds file-system and terminal capabilities and isolates Claude Code to `solidcraft-app`. To let a coding agent combine CAD edits with repository files or scripts, connect it externally through the [MCP server](mcp.md).

## Trying it without an account

A scripted test agent is in the source tree. It makes a block, rounds it and measures it, with
no model behind it:

```sh
cargo build --release -p solidcraft-ui-egui --example acp_test_agent
```

Then add it under Preferences → AI → **Add agent… → Custom command** with the path of
`target/release/examples/acp_test_agent`. Put "save" in your message to see an Allow / Deny card,
or "ask" to see the agent ask its own permission.

## Benchmarking the Assistant

`solidcraft-cli bench-assistant` runs the eleven tasks of the
[standard model test (v1, #4851)](https://github.com/tangency-labs/solidcraft/issues/4851) against a
desktop app that is already running with a control port, and checks each result on the design
itself. Use it to see how well a local model drives SolidCraft before you post its results.

```sh
solidcraft --control 9271
# In another terminal:
solidcraft-cli bench-assistant --connect 127.0.0.1:9271 \
  --base-url http://localhost:11434/v1 --model qwen2.5:7b \
  --json results.json --markdown results.md
```

Each task replaces the open design with a new one, so save your work first. The command adds the
endpoint as an API agent named "bench", starts a new chat with All permissions for every task,
sends the prompt once, and waits for the turn to end. It runs only the setup the test prescribes
(the box some tasks start from) and does none of the modelling itself. When it finishes it stops
the agent and puts your permission setting back.

- The control token comes from `--token`, `SOLIDCRAFT_CONTROL_TOKEN`, or the app's
  [token file](control-protocol.md#token), in that order.
- `--tasks 1,2,5` runs only those tasks, `--repeat N` runs the test N times, and `--timeout-s`
  (default 300) is each turn's deadline; a turn that runs past it is stopped and fails as "timeout".
- A failed task gets one of the issue's failure categories ("wrote the call as text", "wrong or
  unknown command", "wrong arguments", "the endpoint refused tools", "an empty reply", "only
  talked", "gave up after errors", or "hit the request limit"), or "wrong result" when the calls
  worked but the design is not what the task asks for.
- `--markdown` writes the issue's comment template filled in; add the quantization, download
  size, and runtime before you post it. `--json` keeps each task's failed rules, conversation, and
  design before and after. Both files are rewritten after every task.

The show/hide shortcut defaults to Ctrl+Shift+A (Cmd+Shift+A on macOS). Change, clear or reset **Toggle Assistant** (`ui.assistant`) in Preferences → Shortcuts. The binding is saved with the other keyboard shortcuts; the assistant button tooltip follows it. Disabling AI features also disables the toggle.
