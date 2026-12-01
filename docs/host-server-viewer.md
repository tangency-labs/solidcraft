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
|  - Engine Session (B-rep, undo)   |  GET /api/v1/state         |  - WebGL2 mesh + edges   |
|  - Tessellator & PNG Snapshotter  |  GET /api/v1/scene (ETag)  |  - PNG snapshot fallback |
|  - Host Agent (direct / api / cmd)|  GET /api/v1/snapshot      |  - Bodies/Timeline/Param |
|  - Shared /mcp endpoint           |  GET /api/v1/events (SSE)  |  - Agent chat & approvals|
|  - Folder-scoped VFS (--dir)      |  POST /api/v1/chat, /exec  |  - Token in sessionStorage
+-----------------------------------+                            +--------------------------+
```

Every mutation—from the browser UI, the host agent, or an external MCP client connected to
`/mcp`—executes against the same serialized host session and increments the design `revision`.
The server pushes a `revision` SSE event so the browser immediately updates the inspector and
viewport.

## Quick start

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
accepted strictly on loopback addresses (`127.0.0.1` or `[::1]`).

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
| `--dir FOLDER` | Workspace folder on the host where design files can be opened and saved. |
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
`/api/v1/events`. The active mode and model appear in the badge at the top of the **Host Agent**
sidebar.

### 1. Direct command mode (`direct`)

When neither `--api-url` nor `--agent-cmd` is configured, the chat starts in `direct` mode. You can
execute any SolidCraft engine command directly from the chat composer with `/cmd`:

```text
/cmd solid.box {"length":30,"width":20,"height":10}
```

Or omit the JSON object for commands that take no parameters:

```text
/cmd edit.undo
```

### 2. API / local model (`api`)

Use `--api-url` and `--api-model` (and optionally `--api-key-env`) to talk to a local inference
server such as Ollama or LM Studio, or a hosted OpenAI- or Anthropic-compatible API:

```sh
solidcraft-cli serve \
  --no-token \
  --api-url http://127.0.0.1:11434/v1 \
  --api-model qwen2.5-coder:14b
```

API keys remain in host environment variables and are never sent to the browser.

### 3. Host CLI / ACP agent (`cmd` via `--agent-cmd`)

Pass `--agent-cmd` (and repeatable `--agent-arg`) to run an installed host coding agent or ACP
adapter:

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

- **Top bar**: design name, live revision badge, camera presets (**Iso**, **Front**, **Top**,
  **Right**, **Fit**), render mode toggle (**WebGL2 Mesh** vs **Server Snapshot**), **Undo** /
  **Redo** (`edit.undo` / `edit.redo`), **Save** (`file.save`), and **Token** modal trigger.
- **Left collapsible inspector**:
  - **Bodies**: colour swatch, opacity, and visibility toggle (`browser.visibility`).
  - **Feature Timeline**: feature names, kinds, suppression state, and inline error diagnostics.
  - **Parameters**: evaluated values and inline expression editing (`parameters.change`).
- **Center 3D viewport**:
  - **WebGL2 Mesh (primary)**: interactive shaded triangle mesh + sharp edge wireframe renderer
    with Blinn-Phong lighting, adaptive Z-up ground grid and XYZ origin axes, orientation triad,
    smooth orbit (left drag), pan (right/middle/Shift+left drag), zoom (wheel), auto-fit on first
    load, and HTTP `ETag` caching on `/api/v1/scene`.
  - **Server Snapshot (fallback / toggle)**: automatically activated if WebGL2 is unavailable, or
    selected manually at any time. Fetches host-rendered PNG frames via `fetch()` with the
    `Authorization` header and renders them via Blob object URLs so tokens never appear in URLs.

## HTTP and SSE endpoint reference

All `/api/v1/*` and `/mcp` endpoints require `Authorization: Bearer <token>` unless `--no-token`
is active.

| Method & Path | Request / Query | Response |
|---|---|---|
| `GET /` | — | `text/html` (`viewer.html`) |
| `GET /api/v1/health` | — | `200 OK` `{"ok": true}` |
| `GET /api/v1/state` | — | `200 OK` `{revision, design_name, auth_required, agent, bodies, features, parameters}` |
| `GET /api/v1/scene` | `If-None-Match: "rev-<N>"` | `304 Not Modified` or `200 OK` with `ETag: "rev-<N>"`, `{revision, bounds, bodies: [{name, color, opacity, positions, normals, indices, edges}]}` |
| `GET /api/v1/snapshot` | `?width=W&height=H&view=iso` or `yaw,pitch,distance,tx,ty,tz` | `200 OK` `image/png` |
| `GET /api/v1/events` | `Accept: text/event-stream` | SSE stream emitting `revision`, `agent_text`, `agent_tool`, `agent_approval`, `agent_done`, `agent_error` |
| `GET /api/v1/chat/history` | — | `200 OK` `{messages, pending_approvals}` |
| `POST /api/v1/chat` | `{"message": "...", "approval": "auto"\|"ask"}` | `202 Accepted` `{"turn_id": "..."}` |
| `POST /api/v1/chat/stop` | `{}` | `200 OK` `{"stopped": true}` |
| `POST /api/v1/chat/approve` | `{"id": "...", "allow": true\|false}` | `200 OK` `{"ok": true}` |
| `POST /api/v1/execute` | `{"command": "...", "params": {...}}` | `200 OK` `{"result": ..., "revision": N}` |
| `POST /mcp`, `DELETE /mcp` | Streamable HTTP JSON-RPC | Shared live MCP session synchronized with browser SSE |

### SSE event types

- `revision`: design state changed (from browser action, agent tool, or `/mcp`); triggers `/api/v1/state` and `/api/v1/scene` (or `/api/v1/snapshot`) refresh.
- `agent_text`: streaming assistant text or dimmed thought chunk for the active turn.
- `agent_tool`: tool call start/update/completion (`id`, `name`, `status`, `input`, `output`).
- `agent_approval`: pending tool approval request (`id`, `name`, `input`, `description`).
- `agent_done`: active turn completed; clears busy state and syncs state.
- `agent_error`: active turn failed with an error message.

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
  to the workspace scope (`--dir` and the design's allowed directory).
- **Serialized session access**: concurrent HTTP, agent, and `/mcp` operations serialize through
  the host session so geometry state and undo history stay consistent.
