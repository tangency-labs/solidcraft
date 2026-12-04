# Host server and thin browser viewer (`solidcraft-cli serve`)

`solidcraft-cli serve` runs a host-only CAD server with a thin browser viewer at `/`.
All CAD computation, B-rep evaluation, file access, snapshot rendering, and AI agent execution run
on the host machine. The browser is a stateless display and control client: it fetches tessellated
meshes (or host-rendered PNG snapshots), displays the model inspector, and streams host agent
events over Server-Sent Events (SSE).

Use this mode when you want to work on a design from a browser—on the same computer, over a LAN,
or over a private mesh network such as Tailscale—while keeping the SolidCraft engine, files, and
AI credentials on the host.

## Architecture (Option 1)

```text
+-----------------------------------+        HTTPS / HTTP        +--------------------------+
| Host (solidcraft-cli serve)       | <------------------------> | Browser (viewer.html)    |
|                                   |  GET /                     |                          |
|  - Engine Session (B-rep, undo)   |  GET /api/v1/state         |  - Menu Bar & 8-Tab Ribbon
|  - Command Registry & JSON Schemas|  GET /api/v1/commands      |  - Schema Tool Dialogs   |
|  - Tessellator & PNG Snapshotter  |  GET /api/v1/scene (ETag)  |  - Ctrl+K Command Palette|
|  - Host Agent (direct / cli / api)|  GET /api/v1/snapshot      |  - WebGL2 mesh + PNG     |
|  - Host CLI Discovery & Config    |  GET /api/v1/agents        |  - Host Folder Open/Save |
|  - Shared /mcp endpoint           |  GET /api/v1/events (SSE)  |  - Agent chat & approvals|
|  - Folder-scoped VFS & Export     |  GET/POST /api/v1/files*   |  - Token in sessionStorage
|                                   |  GET /api/v1/export        |                          |
|                                   |  POST /api/v1/chat, /exec  |                          |
+-----------------------------------+                            +--------------------------+
```

Every mutation—from the browser UI, the host agent, or an external MCP client connected to
`/mcp`—executes against the same serialized host session and increments the design `revision`.
The server pushes a `revision` SSE event so the browser immediately updates the inspector and
viewport.

## Quick start

You do **not** need to pass `--api-url` or `--agent-cmd` to use an AI assistant. Simply start `solidcraft-cli serve` (with `--no-token` on loopback or a Bearer token for remote access), open the viewer in your browser, and use the **Agent Chat** sidebar to pick any installed host AI CLI (such as Claude Code, Codex, OpenCode, or Google Antigravity) or configure a custom CLI / OpenAI-compatible / Ollama endpoint directly in the UI.

### Local loopback (`--no-token`)

For local-only use on loopback (`127.0.0.1`), you can disable Bearer authentication:

```sh
solidcraft-cli serve --no-token
```

Or open an existing design and expose a workspace folder:

```sh
solidcraft-cli serve --in part.sc --dir ~/cad-projects --no-token
```

Open the printed URL (by default `http://127.0.0.1:8787/`) in your browser. `--no-token` is
accepted strictly on loopback addresses (`127.0.0.1` or `[::1]`). In the right-hand **Host Agent**
panel, use the agent switcher dropdown or click **Configure** to pick an installed host CLI or
enter an endpoint without restarting the server.

### Remote LAN or Tailscale (`--token-file` + HTTPS reverse proxy)

When exposing the server beyond `127.0.0.1` (for example behind Caddy, Nginx, or `tailscale serve`
on a LAN or Tailscale network), require a Bearer token (at least 32 characters) stored in a
private file or `SOLIDCRAFT_SERVE_TOKEN`, and terminate TLS in front of the server:

```sh
# Create a random 32-byte hex token (64 chars) readable only by your user account
umask 077
openssl rand -hex 32 > ~/.config/solidcraft/serve.token

# Start SolidCraft bound to loopback and let your HTTPS reverse proxy forward to it
solidcraft-cli serve \
  --listen 127.0.0.1:8787 \
  --token-file ~/.config/solidcraft/serve.token \
  --in assembly.sc \
  --dir ~/cad-projects \
  --allow-origin https://cad.example.ts.net
```

Example with Tailscale Serve (HTTPS on your tailnet forwarding to the local server):

```sh
tailscale serve --bg http://127.0.0.1:8787
```

When you open the viewer in your browser, `/api/v1/state` returns `401 Unauthorized` and the UI
prompts for the Bearer token. The token is stored only in the tab's `sessionStorage` and sent in
the `Authorization: Bearer <token>` header on every HTTP and SSE request.

## CLI reference

```text
solidcraft-cli serve [--in DESIGN.sc|SCRIPT.json] [--dir FOLDER] [--listen 127.0.0.1:8787]
                   [--token-file FILE | --no-token] [--agent-cmd CMD [--agent-arg ARG]...]
                   [--api-url URL --api-model MODEL [--api-key-env VAR]] [--approval auto|ask]
                   [--render-gpu] [--allow-origin ORIGIN]... [--param-check off|warn|strict] [--compact]
```

| Flag | Purpose |
|---|---|
| `--in FILE` | Starting design (`.sc`), STEP file, or command script to load into the warm session. |
| `--dir FOLDER` | Workspace folder on the host where design files can be opened and saved (defaults to the parent folder of `--in`, or the current working directory when `--in` is omitted). |
| `--listen ADDR` | Address and port to bind (default `127.0.0.1:8787`). |
| `--token-file FILE` | Read the required Bearer token (`>= 32` characters) from `FILE` instead of `SOLIDCRAFT_SERVE_TOKEN`. |
| `--no-token` | Disable Bearer token authentication (allowed on loopback bind addresses only). |
| `--agent-cmd CMD` | Host CLI / ACP agent executable to run for chat turns (`cmd` mode). |
| `--agent-arg ARG` | Additional argument passed to `--agent-cmd` (repeatable). |
| `--api-url URL` | OpenAI- or Anthropic-compatible API endpoint URL (`api` mode, e.g. Ollama `http://127.0.0.1:11434/v1`). |
| `--api-model MODEL` | Model name for `--api-url`. |
| `--api-key-env VAR` | Name of the host environment variable holding the API key for `--api-url`. |
| `--approval auto\|ask` | Default tool-approval policy for host agent turns (`auto` or `ask`). |
| `--render-gpu` | Enable the headless GPU rasterizer for snapshot rendering. |
| `--allow-origin ORIGIN` | Allow cross-origin requests from `ORIGIN` (repeatable; useful behind a reverse proxy). |
| `--param-check off\|warn\|strict` | Validate engine command parameters against their JSON schemas before execution. |
| `--compact` | Compact tool output for agents (`inspect_design` summaries, non-pretty JSON). |

## Agent modes

The host agent runs entirely on the host machine and streams live turn updates to the browser over
`/api/v1/events`. The active agent kind and model appear in the badge at the top of the **Host Agent**
sidebar.

You can switch or configure agents at any time from the browser UI—no restart or CLI flags required:

- **Agent Switcher dropdown**: lists **Direct Commands** plus every installed/ready AI CLI discovered
  on the host (for example **Claude Code (CLI)**, **Codex (CLI)**, **OpenCode (CLI)**, **Google
  Antigravity (CLI)**, or a custom configured agent). Changing the selection sends
  `POST /api/v1/agents/select`.
- **Configure modal** (**Host Agents & Configuration**):
  - **Discovered Host CLI Agents**: shows all known host CLIs (installed and not-installed) with
    executable path, login status badge (`ready`, `logged in`, `key in env`, `missing`), a **Use**
    button for installed agents, install hints for missing ones, and a **Rescan host** button
    (`POST /api/v1/agents/rescan`).
  - **Custom Local CLI Agent**: enter any local `program`, optional display `name`, and `args`
    (space-separated or JSON array) to run as `custom_cli`.
  - **OpenAI-Compatible / Ollama API Endpoint**: enter `api_url`, `api_model`, optional `name`, and
    optional host `api_key_env` environment variable name to run as `custom_api`.

### 1. Direct command mode (`direct`)

When neither `--api-url` nor `--agent-cmd` is configured at startup, the chat starts in `direct` mode
(and shows the `/cmd` hint bar). You can execute any SolidCraft engine command directly from the chat
composer with `/cmd`:

```text
/cmd solid.box {"length":30,"width":20,"height":10}
```

Or omit the JSON object for commands that take no parameters:

```text
/cmd edit.undo
```

### 2. API / local model (`api`)

Configure an OpenAI-compatible or Ollama endpoint in the browser's **Configure** modal, or pass
`--api-url` and `--api-model` (and optionally `--api-key-env`) on startup to talk to a local
inference server such as Ollama or LM Studio, or a hosted OpenAI- or Anthropic-compatible API:

```sh
solidcraft-cli serve \
  --no-token \
  --api-url http://127.0.0.1:11434/v1 \
  --api-model qwen2.5-coder:14b
```

API keys remain in host environment variables (referenced by variable name via `api_key_env`) and
are never sent to or entered as raw keys in the browser.

### 3. Host CLI / ACP agent (`cli` / `cmd`)

Pick any discovered host CLI directly in the **Agent Chat** switcher, configure a custom CLI in the
**Configure** modal, or pass `--agent-cmd` (and repeatable `--agent-arg`) on startup to run an
installed host coding agent or ACP adapter:

```sh
solidcraft-cli serve \
  --no-token \
  --agent-cmd claude \
  --agent-arg --mcp-config
```

The agent process runs on the host under your host user account and operates on the live session.

### 4. Tool approvals (`Auto` / `Ask`)

The **Host Agent** header includes an **Auto / Ask** toggle sent with each `POST /api/v1/chat`
request (defaulting to `--approval`):

- **Auto**: tool calls run immediately on the host.
- **Ask**: tool calls pause and emit an `agent_approval` event; the browser displays an inline card
  with **Approve** and **Deny** buttons (`POST /api/v1/chat/approve`).

### 5. Shared `/mcp` live sync

The same server exposes MCP Streamable HTTP on `/mcp` backed by the same in-memory design session
(see [MCP documentation](mcp.md)). When an external MCP client (such as Claude Code, Codex, or a
Python script) modifies the design through `/mcp`, the session revision increments and the server
emits a `revision` SSE event, so the browser viewer updates live without reloading the page.

## Browser viewer capabilities

The browser UI served at `/` is a single self-contained HTML document (`viewer.html`) with no
external CDN scripts, fonts, or build step:

- **Desktop-style Top Menu Bar**:
  - **File**: **New Design** (`POST /api/v1/files/new`), **Open / Import Local File…** (browser file picker posting raw bytes directly to `POST /api/v1/files/upload?name=...` without saving to disk), **Open from Host Folder…** (modal backed by `GET /api/v1/files` and `POST /api/v1/files/open`), **Save** (`POST /api/v1/files/save`), **Save As…** (relative path inside the host workspace), **Export** (**STEP**, **STL**, **3MF**, **OBJ** via `GET /api/v1/export?format=...` with the `Authorization: Bearer` header and Blob download), and **Token / Auth…**.
  - **Edit**: **Undo** (`edit.undo`, `Ctrl+Z`), **Redo** (`edit.redo`, `Ctrl+Y`), **Add Parameter…**
    (`parameters.add`), and **Command Palette…** (`Ctrl+K`).
  - **View**: standard camera presets (**Isometric**, **Front**, **Back**, **Top**, **Bottom**,
    **Left**, **Right**, **Fit All**), renderer switcher (**Render: WebGL2 Mesh** / **Render:
    Server Snapshot PNG**), and panel toggles (**Toggle Left Inspector**, **Toggle Right Agent
    Chat**, **Collapse/Expand Ribbon**).
  - **Create**: quick access to `solid.box`, `solid.cylinder`, `solid.sphere`, `sketch.new` /
    `sketch.create`, `feature.extrude` / `solid.extrude`, `feature.revolve` / `solid.revolve`,
    `feature.loft` / `solid.loft`, and `feature.sweep` / `solid.sweep`.
  - **Modify**: quick access to `feature.fillet` / `solid.fillet`, `feature.chamfer` /
    `solid.chamfer`, `feature.shell` / `solid.shell`, `feature.draft` / `solid.draft`,
    `feature.mirror` / `solid.mirror`, `feature.pattern_linear` / `solid.pattern.rectangular`,
    `feature.combine` / `solid.combine`, and `feature.split` / `solid.split_body`.
  - **Inspect**: **Measure** (`inspect.measure`), **Mass Properties**, and **Section Analysis**.
  - **Agent**: **Configure Host Agents…**, **Rescan Host CLIs**, and **Toggle Approval (Auto / Ask)**.
  - **Right-side status & quick actions**: SSE connection indicator, active design name, live
    revision badge, **Undo** / **Redo** quick buttons, clickable **Render Mode** badge, **Commands
    (Ctrl+K)** trigger, panel toggles, and **Token** button.
- **Collapsible Ribbon Tab Bar**:
  - Eight CAD tabs populated dynamically from `GET /api/v1/commands`: **Model**, **Curves**,
    **Surface**, **Sheet Metal**, **Assemble**, **Construct**, **Inspect**, and **Manage**.
  - Each tab organizes the most common CAD tools into labeled groups (with inline SVG icons),
    provides a **More…** popover listing all remaining host commands in that tab, and includes a
    live **Filter tools…** input plus a collapse/expand toggle.
- **Dynamic Command Parameter Dialog & Command Palette (`Ctrl+K`)**:
  - Clicking any parameterized ribbon or menu command opens a modal populated from the command's
    JSON Schema (`input_schema`), rendering typed controls (numbers, expressions, integers, booleans,
    enums, strings, and JSON arrays/objects) with required markers (`*`) and defaults, plus a
    collapsible **Raw JSON params** editor kept in sync with the form.
  - **Run on Host** sends `POST /api/v1/execute`, displays any returned result or error directly in
    the dialog, and refreshes the 3D scene and inspector automatically.
  - Pressing `Ctrl+K` (or clicking **Commands (Ctrl+K)**) opens the **Command Palette** to search
    and launch any command from `GET /api/v1/commands` with keyboard navigation.
- **Host Folder Open / Save As Modal**:
  - Lists design and CAD files under the host workspace folder (from `--dir`, defaulting to the
    parent of `--in` or the server working directory) via `GET /api/v1/files` with live
    filename/path filtering, file sizes, and timestamps.
  - In **Open** mode, clicking a row opens the design (`POST /api/v1/files/open`) or clicking
    **Open / Import Local File…** opens a file from the user's browser without saving to the host
    folder (`POST /api/v1/files/upload?name=...`); the **Save As** bar is shown only in **Save As**
    mode (`POST /api/v1/files/save`).
- **Left collapsible inspector**:
  - **Bodies**: colour swatch, opacity, and visibility toggle (`browser.visibility`).
  - **Feature Timeline**: feature names, kinds, suppression state, and inline error diagnostics.
  - **Parameters**: evaluated values and inline expression editing (`parameters.change`).
- **Center 3D viewport**:
  - **WebGL2 Mesh (primary)**: interactive shaded triangle mesh + sharp edge wireframe renderer
    with Blinn-Phong lighting, adaptive Z-up ground grid and XYZ origin axes, orientation triad,
    quick top-right camera preset bar (**Iso**, **Front**, **Top**, **Right**, **Fit**), Mac
    trackpad & Fusion-style navigation (2-finger pan, Shift+2-finger orbit, pinch/wheel zoom to
    cursor, middle-drag pan, Shift+middle/right-drag/Alt+left-drag orbit, middle double-click
    Fit All), left-drag on bodies to move (`occurrence.drag` / `solid.move`), left-drag on empty
    space for marquee box selection (blue window L→R, green crossing R→L), double-click focus
    ghosting, auto-fit on first load, and HTTP `ETag` caching on `/api/v1/scene`.
  - **Server Snapshot (fallback / toggle)**: automatically activated if WebGL2 is unavailable, or
    selected manually at any time. Fetches host-rendered PNG frames via `fetch()` with the
    `Authorization` header and renders them via Blob object URLs so tokens never appear in URLs.
- **Right Agent Chat sidebar**:
  - **Agent Switcher & Configure modal**: switch between `Direct Commands`, discovered host CLI
    agents (Claude Code, Codex, OpenCode, Google Antigravity, etc.), a custom local CLI
    (`custom_cli`), or a custom OpenAI-compatible / Ollama endpoint (`custom_api`), and rescan the
    host `PATH` on demand.
  - **Live streaming & approvals**: streams thoughts, tool call cards, inline `Approve` / `Deny`
    prompts, and `Auto` / `Ask` approval toggle.

## HTTP and SSE endpoint reference

All `/api/v1/*` and `/mcp` endpoints require `Authorization: Bearer <token>` unless `--no-token`
is active.

| Method & Path | Request / Query | Response |
|---|---|---|
| `GET /` | — | `text/html` (`viewer.html`) |
| `GET /api/v1/health` | — | `200 OK` `{"ok": true}` |
| `GET /api/v1/state` | — | `200 OK` `{revision, design_name, auth_required, agent, bodies, features, parameters}` |
| `GET /api/v1/commands` | — | `200 OK` `{"commands": [{id, label, category, description, input_schema}]}` |
| `GET /api/v1/files` | — | `200 OK` `{"root": "...", "files": [{path, name, size, modified_ms}]}` |
| `POST /api/v1/files/new` | `{}` | `200 OK` `{"revision": N, "design_name": "..."}` |
| `POST /api/v1/files/open` | `{"path": "..."}` | `200 OK` `{"opened": "...", "revision": N, "design_name": "..."}` |
| `POST /api/v1/files/upload` | `?name=<filename>` + raw binary body (up to 64 MiB; `.sc`, `.solidcraft`, `.json`, `.step`, `.stp`, `.stl`, `.3mf`, `.obj`, `.gltf`, `.glb`) | `200 OK` `{"opened": "...", "revision": N, "design_name": "..."}` |
| `POST /api/v1/files/save` | `{"path"?: "..."}` | `200 OK` `{"saved": "...", "revision": N}` |
| `GET /api/v1/export` | `?format=step\|stl\|3mf\|obj` | `200 OK` binary file download |
| `GET /api/v1/agents` | — | `200 OK` `{active_id, agents: [{id, name, kind, installed, login, program, args, api_url, model, api_key_env, install_hint}]}` |
| `POST /api/v1/agents/rescan` | `{}` | `200 OK` same JSON payload as `GET /api/v1/agents` |
| `POST /api/v1/agents/select` | `{"id": "..."}`, `custom_cli`, or `custom_api` payload (optional `"approval": "auto"\|"ask"`) | `200 OK` updated active agent JSON (or `409 Conflict` if a turn is running) |
| `GET /api/v1/scene` | `If-None-Match: "rev-<N>"` | `304 Not Modified` or `200 OK` with `ETag: "rev-<N>"`, `{revision, bounds, bodies: [{name, color, opacity, positions, normals, indices, edges}]}` |
| `GET /api/v1/snapshot` | `?width=W&height=H&view=iso` or `yaw,pitch,distance,tx,ty,tz` | `200 OK` `image/png` |
| `GET /api/v1/events` | `Accept: text/event-stream` | SSE stream emitting `revision`, `agent_text`, `agent_tool`, `agent_approval`, `agent_done`, `agent_error`, `agent_config` |
| `GET /api/v1/chat/history` | — | `200 OK` `{messages, pending_approvals}` |
| `POST /api/v1/chat` | `{"message": "...", "approval": "auto"\|"ask"}` | `202 Accepted` `{"turn_id": "..."}` |
| `POST /api/v1/chat/stop` | `{}` | `200 OK` `{"stopped": true}` |
| `POST /api/v1/chat/approve` | `{"id": "...", "allow": true\|false}` | `200 OK` `{"ok": true}` |
| `POST /api/v1/execute` | `{"command": "...", "params": {...}}` | `200 OK` `{"result": ..., "revision": N}` |
| `POST /mcp`, `DELETE /mcp` | Streamable HTTP JSON-RPC | Shared live MCP session synchronized with browser SSE |

### Agent configuration payloads (`POST /api/v1/agents/select`)

- **Select discovered or direct agent**:
  `{"id": "claude"}` (or `"direct"`, `"codex"`, `"opencode"`, `"antigravity"`, etc.)
- **Configure custom local CLI (`custom_cli`)**:
  `{"id": "custom_cli", "kind": "cli", "name": "My CLI", "program": "/path/to/agent", "args": ["--acp"]}`
  (`name` and `args` optional)
- **Configure OpenAI-compatible / Ollama API (`custom_api`)**:
  `{"id": "custom_api", "kind": "api", "name": "Local Ollama", "api_url": "http://127.0.0.1:11434/v1", "api_model": "qwen2.5-coder:14b", "api_key_env": "OPENAI_API_KEY"}`
  (`name` and `api_key_env` optional; `api_key_env` names a host environment variable, never a raw key)

### SSE event types

- `revision`: design state changed (from browser action, agent tool, or `/mcp`); triggers `/api/v1/state` and `/api/v1/scene` (or `/api/v1/snapshot`) refresh.
- `agent_text`: streaming assistant text or dimmed thought chunk for the active turn.
- `agent_tool`: tool call start/update/completion (`id`, `name`, `status`, `input`, `output`).
- `agent_approval`: pending tool approval request (`id`, `name`, `input`, `description`).
- `agent_done`: active turn completed; clears busy state and syncs state.
- `agent_error`: active turn failed with an error message.
- `agent_config`: active host agent configuration changed; triggers `/api/v1/agents` refresh and updates the switcher and header badge.

## Security model

- **Host-side execution boundary**: the browser never loads `.sc` files directly, never runs CAD
  kernels, and never holds LLM API keys.
- **Bearer authentication**: unless `--no-token` is passed on loopback, all `/api/v1/*` and `/mcp`
  endpoints require `Authorization: Bearer <token>` (verified against `SOLIDCRAFT_SERVE_TOKEN` or
  `--token-file`, minimum 32 characters). The browser viewer uses `fetch()` for all API
  calls—including SSE (`/api/v1/events`) and PNG snapshots (`/api/v1/snapshot`)—so tokens are never
  placed in query strings or URLs, and stores the token only in `sessionStorage` (cleared when the
  browser tab closes).
- **Origin and TLS controls**: non-loopback `Origin` headers require explicit `--allow-origin`
  allowlisting. Plain HTTP is safe only on `127.0.0.1` / `[::1]`; across a LAN or WAN, bind
  `solidcraft-cli serve` to loopback and expose it through an HTTPS reverse proxy or Tailscale
  Serve so the Bearer token is encrypted in transit.
- **File path scoping**: host file commands (`doc.open`, `file.save`, `file.export`) are confined
  to the workspace scope (`--dir`, defaulting to the parent of `--in` or the server working
  directory, and the design's allowed directory). `POST /api/v1/files/upload` validates a plain
  basename with an allowed CAD/design extension, stages the payload in a private temporary folder
  cleaned up immediately via RAII, and keeps the opened/imported model unsaved in memory without
  writing to the workspace folder.
- **Serialized session access**: concurrent HTTP, agent, and `/mcp` operations serialize through
  the host session so geometry state and undo history stay consistent.
