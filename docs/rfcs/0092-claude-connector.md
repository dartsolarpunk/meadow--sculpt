# RFC 0092: Claude in Meadow Sculpt — chat panel, full app control, and a remote connector

- **Status:** Phase 1 (in-app panel, tool layer, activity feed, gated snapshots) implemented; remote connector (relay + app side) implemented and tested locally, not yet deployed; voice designed, not built
- **Requested by:** Justin (DART Meadow), Dec 2026
- **Changes:** AGENTS.md "No network calls" list gains a third opt-in feature (the Claude panel) and a fourth (the remote connector)
- **Builds on:** [RFC 0003](0003-mcp.md) (local MCP server)

## Problem

People want to tell Claude what to do in Meadow Sculpt and watch it happen:
"add a torus and drape cloth over it", "smooth the left ear", "export the
visible pieces". That needs three things:

1. Claude has to be able to drive **the whole app**, not only the mesh: menus,
   brushes and settings, primitives, pieces, transforms, physics, export, the
   camera, strokes in the viewport.
2. Claude has to **know what is going on**: what is loaded, what is running,
   what an operation produced, ideally without needing a picture, and with a
   picture only when the user agrees.
3. People have to be able to talk to Claude **from inside the app** (a tablet
   has no terminal or desktop MCP client), by keyboard or by voice, with
   their **own** Claude account, and nothing stored on Meadow Sculpt's side.

The app already had a local MCP server (RFC 0003) with mesh-level tools.

## Decision

### 1. One tool layer, three ways in

All of Claude's access goes through the existing MCP tool layer (`oxy-mcp`
parses, `oxy-app/src/agent.rs` executes on the UI thread):

| Caller | Transport | Undo label |
|---|---|---|
| A local MCP client (Claude Desktop, Claude Code, Cursor) | loopback HTTP / stdio (RFC 0003) | `Agent:` |
| The in-app Claude panel | in-process channel (`Inbox::in_process`), no socket | `Claude:` |
| The user's own Claude app through the remote connector (§6) | the app dials out to a relay | `Claude:` |

New **control tools** (`oxy-mcp/src/control.rs`, executed in
`oxy-app/src/agent_control.rs`):

| Tool | What it does |
|---|---|
| `list_commands` / `run_command` | Every command-palette command (≈250) by stable id, with its menu path, shortcut and description; runs exactly as the palette does. Built on `palette::entries` / `palette::run_cmd`, so **new features are covered with no change here**. |
| `list_menus` / `run_menu` | The menu bar as a tree of paths (`View › Shading › X-ray`) with enabled and checked state; choosing one is `menu_model::activate`, like a click. Same automatic coverage. |
| `scene_summary` | Tabs, files, pieces (bounds, levels, fur, parent, physics role), brush, symmetry, physics, running operation, recent undo steps, status, sharing state. |
| `activity` | The live feed (below). |
| `view_snapshot` | The viewport as PNG, **only while the user's Share view switch is on**. |
| `screen_controls` / `use_control` | What is on the screen, read from the interface's AccessKit tree (`agent_screen.rs`), and pressing, setting or dragging one control. Covers everything inside panels and windows: fur, Tessera, cloth filter, garments, lights, plugin panels. |
| `viewport_gesture` | The pointer in the viewport with the tool in hand: handles, selection shapes, cut lines, tubes, combing. |
| `transform_piece` | Move / rotate / scale about the gizmo pivot (`apply_gizmo_transform`), one undo step. |
| `piece_edit` / `delete_piece` | Rename, show, hide, solo, duplicate; delete is its own tool. |
| `physics_get` / `physics_set` / `physics_playback` / `physics_bake` / `physics_apply_frame` | Read scene physics; set settings or a piece's role (cloth/hair/collider/none with options); play, pause, frame, stop a bake; bake or clear the cache; apply the shown frame. Split by read, write and destructive (see [connector-directory.md](../connector-directory.md)). |

Plus the existing typed tools (strokes in screen or world space, brushes,
symmetry, masks, remesh, decimate, subdivide, camera, open/save/import/
export, undo/redo, living strokes).

Rules carried over from RFC 0003: every edit is an ordinary undo step
labelled with the caller; mutating calls wait while the user is mid-stroke
or an operation runs (watching or stopping a bake still works); long work
runs in the editor's background jobs. Commands that need a **file chooser**
refuse and point to the path-based tools. Menu items that open web pages,
the file manager or the clipboard, or run or install outside code (Python
plugins, add-on install), are refused: those stay the user's. The same holds
for a button that does one of these, wherever it is; and the Claude window, the
Plugins, AI agent and Updates pages of Preferences, plugin install questions,
file choosers and the unsaved-work prompts are not listed and can't be pressed.

Not undoable, as in the UI itself: piece names and visibility (the Pieces
list doesn't record them either), camera moves, playback position.

### 2. The live state feed

`activity {since}` returns entries after a cursor: operations started and
finished (with duration and result), undo steps recorded (with their labels,
so the user's own strokes show up too), undo, tabs opened/closed/saved,
status-line messages (bursts folded), and tool calls by agents. It is fed
once per frame by `oxy-app/src/activity.rs`, which diffs the editor against
the previous frame, so it needs no hooks in individual features. A ring of
2048 entries; a reader that falls behind gets `truncated: true` and should
re-read `scene_summary`.

### 3. Viewport snapshots: opt-in per session, always visible

- **Let Claude see the model** is a switch in the Claude panel. It is **off at
  every launch** (never saved).
- While it is on, a badge **"● Sharing view with Claude"** sits at the top of
  the viewport, whether the panel is open or not.
- Only then does `view_snapshot` answer, and the panel attaches a snapshot to
  each message the user sends. With it off, Claude works from
  `scene_summary` and `activity`.
- Snapshots are scaled to the size Claude reads images at (long edge ≤ 2576,
  ≤ 4784 visual tokens) and the reply states the factor from image pixels
  to viewport pixels, so screen-space strokes land where Claude means.
- The local MCP server's older `screenshot` tool is unchanged (a local client
  was already opted in by turning the server on), and the panel does not
  offer it.

### 4. The in-app panel

Tools > **Claude…** (also in the command palette). A chat with a text box
(desktop keyboard, or the on-screen keyboard: on Android the focused box is
mirrored into a real, invisible text field, so the keyboard's own voice typing,
suggestions and corrections work), Enter to send,
Shift+Enter for a new line, **Stop**, **New chat**, a model picker
(default **Claude Opus 5.6**, `claude-opus-5-6`; also Sonnet 5.6, Haiku 5.5,
Fable 5.2) and an effort picker (Quick / Balanced / Thorough → `low` /
`medium` / `high`). Tool calls show as they run, with their results.

Engine (`oxy-claude` crate, GPU-free, tested with a mocked transport):

- `POST https://api.anthropic.com/v1/messages`, `anthropic-version:
  2026-10-21`, streamed (SSE), `thinking: {type: adaptive, display:
  summarized}`, explicit `output_config.effort`, top-level automatic prompt
  caching, `max_tokens` 64000.
- Server-side refusal fallbacks (`fallbacks: "default"`, beta
  `server-side-fallback-2026-07-01`) on the models that offer them; a
  `refusal` stop discards the partial reply and tells the user; after a
  mid-reply fallback, thinking and tool calls before the `fallback` block are
  dropped and only later calls run.
- A manual tool loop (no SDK tool runner exists for Rust): run calls only on
  `stop_reason: tool_use`, all results in one user message, images as image
  blocks, `pause_turn` continues, up to 40 rounds. Tools stream their input
  (`eager_input_streaming`), so arguments are parsed strictly; invalid JSON
  is answered with an `INVALID_JSON` error result and never run, and the tool
  layer validates every field before touching the scene.
- The history is append-only (thinking blocks and signatures echoed
  unchanged, as the API requires); a stop or error answers any open tool call
  so the next request is valid.
- Retries 429/5xx/529 twice with backoff (honours `retry-after`); errors are
  shown in words (bad key → "check it in Setup").

**Why raw HTTP and not the official Rust SDK:** the SDK is async-only (needs
tokio) and needs a C compiler; the app has no async runtime and keeps to pure
Rust except `ring`. The panel reuses the updater's ureq + rustls stack behind
the `claude` cargo feature (on in the Android build, `meadow-android`).
Without the feature the panel still opens and says the build has no network
access.

#### Pictures and clips

**Attach** takes pictures (JPEG, PNG, WebP, GIF, and on Android whatever the
device decodes) and, on Android, video clips. Pictures are scaled to a long
edge of 1568 px and sent as image blocks. The Messages API has no video or
audio block and reads only the first frame of an animation, so a clip is sent
as up to 16 still frames spread over it, with their times, and no sound; the
panel says so. Files uploaded with an API key live in that key's Console
workspace, and there is no documented way for an app to put media into a
claude.ai account. So each attachment has a **Claude app** button that hands
it to the Claude app through Android's share, where the user sends it.

#### Accounts: API keys, not claude.ai sign-in

The panel shows only whether a key is saved, never the key or part of it.
The user pastes **their own API key from the Anthropic Console**
(platform.claude.com → API keys). It is checked for shape, stored in
`claude_api_key` beside the settings file (mode 0600 on Unix; the app's
private storage on Android), never in `settings.txt`, never logged (`ApiKey`
has no `Display` and its `Debug` shows `sk-ant-…abcd`), and sent only in the
`x-api-key` header to `api.anthropic.com`. Setup can remove it.

Signing in with a **claude.ai** (Pro/Max/Team) account from a third-party app
is not something this app may offer: claude.ai subscriptions don't authenticate
other apps' API calls, and API usage is billed to a Console organization, never
to a claude.ai plan. (Some plans — Max, Ultra, Team at the time of writing —
include monthly API credits that the account owner can link to a Console
organization from claude.ai Settings › Billing; that is the user's step.) The
way to use a claude.ai account *as such* is the remote connector below, where
Claude runs in the user's own Claude app and calls into Meadow Sculpt.

Nothing goes to Meadow Sculpt's servers from the panel. (The remote connector
in §6 uses a relay the owner deploys; it stores no conversation content.)

#### Network rules

The panel is the app's third opt-in network feature: off by default (Setup
has "Let Claude use the internet"), never in automated runs (`--screenshot`
forces it off and the key is never read), contacts only `api.anthropic.com`
over HTTPS, and sends the conversation, tool results and — only while
sharing — viewport pictures. See AGENTS.md.

### 5. Voice (designed, not in this build)

Hands-free talk needs speech-to-text and text-to-speech from the platform.
On Android those are `android.speech.SpeechRecognizer` and
`android.speech.tts.TextToSpeech`. Findings:

- The APK is a pure `NativeActivity` (`android:hasCode="false"`): no Java
  or Kotlin code. `SpeechRecognizer` reports results only through a
  `RecognitionListener`, a Java interface; JNI alone can't implement one
  (and `java.lang.reflect.Proxy` needs an `InvocationHandler`, also an
  interface). `RecognizerIntent` needs `onActivityResult`, which a
  NativeActivity can't receive without Java either.
- Getting a `JavaVM` from `ndk-context` in Rust needs `unsafe`
  (`JavaVM::from_raw`), which the workspace forbids outside
  `meadow-android`.

What it takes: (1) `hasCode="true"` and a ~100-line Java class in
`android/app/src/main/java` that subclasses `NativeActivity`, owns a
`SpeechRecognizer` and a `TextToSpeech`, and calls two `native` methods
(`onSpeechResult(String)`, `onSpeechState(int)`); (2) `RECORD_AUDIO` in the
manifest plus a runtime permission request; (3) the JNI glue in
`meadow-android` (already allowed `unsafe` for `android_main`), feeding text
into the panel's input and reading replies aloud; (4) a mic toggle in the
panel replacing today's disabled 🎤 button, with an on-screen "Listening"
badge. On desktop there is no pure-Rust speech recognizer of usable quality,
so voice would be Android-only. Until then the keyboard's own dictation key
works in the text box.

### 6. Remote connector: Meadow Sculpt in the Claude app's connector list

**Built** (Dec 2026, branch `job/connector`): the relay in `relay/`, the
app side in `crates/oxy-connector` and `crates/oxy-app/src/claude_remote.rs`.
Not yet deployed anywhere; see [Deploying the relay](#deploying-the-relay).

Goal: people use Meadow Sculpt from **their own** Claude, with their own
Claude account and plan: claude.ai on the web, the Claude desktop and mobile
apps (Customize › Connectors › Add custom connector), and Claude Code
(`claude mcp add --transport http …`). The same connector works in all of
them, because they share one connector system.

A tablet can't be reached by Claude's servers (no public address, NAT,
sleeps), so a small **relay** sits in between and the app **dials out** to it:

```
Claude (the user's account) ──HTTPS, MCP Streamable HTTP, OAuth bearer──▶ relay /mcp
                                                                              ▲
Meadow Sculpt on the device ──WSS, outbound only, device token──────────────┘ relay /device
```

#### The relay (`relay/`, Cloudflare Workers + Durable Objects)

A TypeScript Worker, outside the Cargo workspace and never part of the app.
It fits the **Workers Free plan**: SQLite-backed Durable Objects (the only
kind the free plan has), the WebSocket hibernation API (an idle connection
costs nothing), no paid features, no secrets to configure.

- **One `DeviceRelay` Durable Object per device.** It holds the app's
  WebSocket, the device token hash, the device's OAuth grants (hashes only)
  and short-lived authorization codes. It forwards each MCP call down the
  socket and waits up to 120 s for the answer, in memory.
- **One `Directory` Durable Object** for the whole relay: live pairing codes
  (code → device, 10 minutes), the key that signs OAuth client ids, and
  rate-limit counters.
- **MCP** at `POST /mcp`: Streamable HTTP with plain JSON responses
  (protocol versions 2025-11-25, 2025-06-18, 2025-03-26). The relay answers
  `initialize` and `ping` itself (so Claude can connect while the tablet
  sleeps) and forwards `tools/list` and `tools/call`. With the app away,
  `tools/list` offers one `meadow_status` tool and calls return a tool error
  saying "Meadow Sculpt isn't connected right now…". `GET /mcp` answers 405
  (no server-initiated stream). Image content (view snapshots) passes
  through unchanged.
- **OAuth 2.1 authorization server**, per the MCP authorization spec and
  Claude's connector requirements:
  - `401` with `WWW-Authenticate: Bearer resource_metadata="…", scope="meadow"`;
  - protected resource metadata (RFC 9728) at
    `/.well-known/oauth-protected-resource` (and `…/mcp`), `resource` =
    `https://<relay>/mcp`, the relay first in `authorization_servers`;
  - authorization server metadata (RFC 8414) at
    `/.well-known/oauth-authorization-server`: `code` only, `S256` only,
    public clients (`none`), `offline_access` listed so Claude asks for a
    refresh token;
  - dynamic client registration (RFC 7591) at `/register`. Claude registers
    on every fresh connection, so client ids are **stateless**: the redirect
    URIs are signed into the id (HMAC with a key the Directory makes on first
    use). Nothing is stored per client, and registration spam costs nothing.
    Redirects allowed: `https://claude.ai/api/mcp/auth_callback` exactly, and
    loopback `http://localhost/…` / `http://127.0.0.1/…` on any port (Claude
    Code, RFC 8252). More exact URIs can be allowed with `EXTRA_REDIRECT_URIS`;
  - `/authorize` is the **pairing page** (below); PKCE S256 is required;
    `resource` (RFC 8707) must be this relay's `/mcp`;
  - `/token` (form-encoded): authorization code (single use, 60 s, PKCE
    checked, same client, redirect and resource) and refresh. Access tokens
    last **1 hour**; refresh tokens 30 days and **rotate** on every use; a
    replayed (already used) refresh token ends the grant. Errors are
    `invalid_grant` as Claude expects;
  - `/revoke` (RFC 7009).
  - Tokens are bound to **one device and one resource**: every token carries
    its device id in clear (so the Worker routes it with no lookup) plus 256
    random bits; only SHA-256 hashes are stored.
- **The pairing page** (`GET/POST /authorize`): "Connect Claude to Meadow
  Sculpt". It names the client and, prominently, **where access is sent**
  (the redirect host), with a warning for loopback or non-Claude addresses,
  as the MCP spec asks. The user types the 8-character code the app shows
  (alphabet without 0/O/1/I/L; case, spaces and the dash don't matter).
  Strict CSP (`form-action` only itself and the redirect origin,
  `frame-ancestors 'none'`), no-store, no referrer.
- **Its own pages:** `/help` (what the connector is, pairing in the app and
  in Claude or Claude Code, what Claude can do, Share view, troubleshooting),
  `/privacy` (what is stored and for how long, what only passes through,
  Cloudflare and Anthropic, deletion, contact) and the app icon at
  `/icon.png` (the 512 px PNG from `packaging/meadow/`, bundled by
  `npm run icon`) and `/icon.svg`. Same styling and headers as the pairing
  page (no scripts, `default-src 'none'`, no cookies); linked from its
  footer and from the OAuth metadata (`service_documentation`,
  `op_policy_uri`, `resource_documentation`, `resource_policy_uri`).
  Directory readiness: [docs/connector-directory.md](../connector-directory.md).
- **Rate limits:** 10 pairing attempts per address per 10 minutes, 500
  wrong codes relay-wide per 10 minutes, 5 new devices per address per 10
  minutes. Codes are single use and last 10 minutes (31⁸ ≈ 8.5 × 10¹¹
  possibilities).
- **Device socket** at `GET /device` (WebSocket). Without a token the relay
  registers a new device and sends its token once; with `Authorization:
  Bearer msd_…` it checks the hash. One app per device (a newer connection
  closes the older with code 4000). Keep-alive pings are answered by the
  runtime without waking the object. An unpaired device that stays away 30
  days is forgotten.
- **Stored:** device token hashes, grant hashes, pending authorization codes
  (60 s), pairing codes (10 min), rate-limit counters, the client-id key.
  **Not stored or logged:** tool arguments, results, pictures, prompts.
  `observability` is off in `wrangler.toml` and the code logs nothing.

Envelope on the device socket:

```text
relay → app  {"t":"registered","device":ID,"device_token":TOKEN}   first connection only
             {"t":"hello","device":ID,"grants":N,"protocol":1}
             {"t":"pairing","code":"ABCD-EFGH","expires_in":600}   (code null when cancelled)
             {"t":"grants","count":N}                             a Claude app paired or was removed
             {"t":"call","cid":N,"body":{JSON-RPC request}}
app → relay  {"t":"reply","cid":N,"body":{JSON-RPC response}}
             {"t":"pair"} {"t":"unpair"} {"t":"revoke"} {"t":"forget"} {"t":"ping"}
```

The relay always puts Claude's own JSON-RPC id back on the answer, whatever
the app sends.

#### The app (`oxy-connector`, `claude_remote.rs`)

- **Claude panel › Claude app**: *Let my Claude app control Meadow Sculpt*
  (off by default, saved in `claude.txt`, **forced off in automated runs**),
  the relay address, the status, the **pairing code** with its countdown
  (asked for automatically when nothing is paired yet; *Get pairing code*
  after that), *Disconnect all Claude apps* (ends every grant at the relay at
  once) and *Forget this device*. The panel shows the exact URL to add in
  Claude and the `claude mcp add` line.
- **Always-visible indicator**: while connected, a viewport badge says
  "Claude app connected", "Claude app is working" (a call in the last
  minute) or "Remote Claude on, not paired", with **Disconnect**.
- **Same tool layer**: calls go through the Claude panel's own in-process
  inbox and `run_tool`, so a Claude app gets exactly the panel's tools and
  rules: raw-geometry tools hidden, pictures only while *Share view with
  Claude* is on (and scaled the same way), file-chooser and outside-code
  refusals, and every edit an undo step labelled **`Claude:`**. The
  activity feed shows each call.
- **Network**: `oxy-connector` has a small RFC 6455 client over any
  `Read + Write` stream and, behind its `network` feature, a dialer with
  rustls (ring provider, `webpki-roots`), the same stack as the updater and
  the panel. `wss://` only; plain `ws://` only to this machine for testing.
  It reconnects with backoff (1 s doubling to 60 s), pings every 25 s, and
  re-registers once if the relay no longer knows its token. The app feature is
  `connector` (on in `meadow-android`).
- **Device token**: in `claude_connector_device` beside the settings, mode
  0600 (the app's private storage on Android), tied to the relay address it
  came from; never in `settings.txt`, never logged.
- A relay address can be baked into a build with
  `MEADOW_RELAY_URL=https://… cargo build …`; users can still change it.

#### Security notes

- Outbound only from the app: no listening socket, no port forwarding.
- Per-device, revocable grants; the pairing code is the only way to bind a
  Claude account to a device, and it is shown only on the device.
- TLS terminates at the relay, so the relay *could* read traffic in transit
  (Claude itself needs plaintext tool results, so end-to-end encryption to
  Claude isn't possible). The relay's source is in this repository so this
  is checkable, and it keeps nothing.
- The user's own Claude decides what to call; the app-side gates above
  (Share view, badge, undo labels, refusals) apply exactly as in the panel.

#### Deploying the relay

What the owner does once (free; the Workers Free plan asked for no payment method at the time of writing):

1. **Create a Cloudflare account** at dash.cloudflare.com (sign up, verify
   the email). Choose a `workers.dev` subdomain when asked (Workers & Pages ›
   your subdomain), e.g. `dartmeadow` → `*.dartmeadow.workers.dev`.
2. **Install Node.js 20 or later** on any computer (on Android, Termux:
   `pkg install nodejs-lts`).
3. In this repository:
   ```sh
   cd relay
   npm install            # dev tools only (wrangler, vitest)
   npx wrangler login     # opens the browser to authorise wrangler
   npx wrangler deploy
   ```
   Wrangler prints the address, e.g.
   `https://meadow-sculpt-relay.dartmeadow.workers.dev`. The first deploy
   creates both Durable Object classes (migration `v1`).
4. **Check it**: open `https://<relay>/.well-known/oauth-authorization-server`
   in a browser; it shows JSON. `https://<relay>/` says what to add in
   Claude.
5. **Point the app at it**: in Meadow Sculpt, Claude › **Connect my
   Claude account**, open **Good to know** at the bottom, paste the
   address and turn step 1 on. Or bake it into the APK:
   `MEADOW_RELAY_URL=https://meadow-sculpt-relay.dartmeadow.workers.dev cargo ndk … build --release -p meadow-android`.
6. Optional: a custom domain (e.g. `connect.radicaldeepscale.com`) in the
   Cloudflare dashboard (Workers › the worker › Settings › Domains & Routes);
   the domain must use Cloudflare DNS. Then use that address everywhere.

Updating later is `npx wrangler deploy` again. `npx wrangler tail` shows
live request lines (method, path, status) if something goes wrong; the
relay writes no logs of its own.

#### Adding it in Claude

- **claude.ai, Claude desktop or mobile**: Customize › Connectors › **Add
  custom connector** (on Team/Enterprise an owner may have to allow custom
  connectors). Name: Meadow Sculpt. URL: `https://<relay>/mcp`. Leave the
  OAuth client fields empty (Claude registers itself). Click **Connect**: a
  page asks for the code; in Meadow Sculpt open Claude › Claude app, tick
  the switch, and type the code shown. Then enable the connector in a chat
  (the tools menu) and ask, e.g., "What's in my Meadow Sculpt scene?".
- **Claude Code**:
  ```sh
  claude mcp add --transport http meadow-sculpt https://<relay>/mcp
  ```
  then `/mcp` in Claude Code, choose meadow-sculpt › Authenticate; the
  browser opens the same pairing page (its redirect is `localhost`, which
  the page says).
- Each Claude app pairs separately (a new code each time, up to 20 per
  device). *Disconnect all Claude apps* in Meadow Sculpt ends them all.

#### Free-tier limits (Cloudflare, Dec 2026; check before relying on them)

| Limit (Workers Free) | Amount | What it means here |
|---|---|---|
| Worker requests | 100,000 / day | each MCP call, OAuth step or socket connect is one |
| Worker CPU | 10 ms / request | the relay does hashing and JSON only; waiting on the device doesn't count |
| Durable Object requests | 100,000 / day | each forwarded call ≈ 2; incoming WebSocket messages count 20:1 |
| Durable Object duration | 13,000 GB-s / day | hibernating sockets are free; awake time while calls are in flight |
| Durable Object storage | 5 GB, 100,000 rows written / day, 5 M read / day | a few small rows per device and grant |
| WebSocket message size | 32 MiB received | snapshots are capped well below (8 MiB per frame) |

A heavy user making 2,000 tool calls a day uses about 2–3 % of the daily
request allowance, so the free plan covers a small community. Past the
limits, requests fail until 00:00 UTC (they don't bill). The Workers Paid
plan (from $5/month at the time of writing) raises them if ever needed.
Nothing in the relay requires it.

#### What needs the owner

- Create the Cloudflare account and run `wrangler login` / `wrangler deploy`
  (an agent here can't create accounts or deploy).
- Choose the address (workers.dev subdomain or a custom domain) and either
  bake it into the APK or tell users to paste it.
- Try it from claude.ai, the mobile app and Claude Code once deployed (not
  possible from this environment).
- Read the pairing page wording (`relay/src/page.ts`).
- Read and approve `/privacy` and `/help` (`relay/src/pages.ts`), and confirm
  the support contact: the pages point to the GitHub issues page because the
  repository names no support email.

`crates/oxy-relay` remains as a Rust model of the same pairing and token
rules, with tests; it is not deployed.

## Alternatives considered

- **Official Rust SDK:** async and C-toolchain requirements (above).
- **A hosted proxy holding one shared API key:** Meadow Sculpt would pay for
  and see everyone's traffic; rejected. Each user's own key or own Claude
  account instead.
- **Screenshots always on:** rejected; the picture leaves the device, so it
  is an explicit, visible, per-session choice.
- **Per-feature tools only:** wouldn't keep up with new features; the
  command/menu tools reuse the palette and menu model instead.

## Verification

- `oxy-claude`: request shape, headers, SSE parsing, block accumulation
  (thinking signatures, invalid tool JSON, fallback boundaries, stream
  errors), the loop with a mocked transport (tool round trip, invalid input,
  images, retries, 401 text, refusal, stop, dropped connection), key
  validation, masking, 0600 storage, image sizing.
- `oxy-mcp`: control tool parsing and validation, activity log cursors,
  truncation and folding.
- `oxy-app`: commands and menus through the real palette and menu model
  with labelled undo, the snapshot gate, scene summary, activity from real
  edits/undo/remesh jobs, transforms with undo, piece edits, physics
  settings/roles with undo, panel transcript building, Setup gating, and that
  automated runs never start a chat.
- Headless screenshots of the panel (`MEADOW_DEMO_CLAUDE=chat|running|setup|remote|pairing`).
- Remote connector:
  - `relay/`: `npm test` runs 24 tests inside the Workers runtime
    (Miniflare): metadata, 401 challenge, DCR (signed ids, refused
    redirects, tampering), the pairing page (CSP, unregistered redirects,
    non-S256), PKCE, single-use codes and pairing codes, another client or
    resource refused, per-address rate limits, code expiry, refresh rotation
    and replay detection, loopback redirects on any port, forwarding with a
    fake device (ids restored, image content intact, unknown methods kept
    local), offline answers and reconnecting with the saved token, revoke
    and forget from the app, wrong device tokens, one app per device, RFC
    7009 revocation, registration rate limits, and the help, privacy and
    icon routes (headers, no cookies, self-contained). `npx tsc --noEmit`
    clean; `wrangler deploy --dry-run` bundles one file (340 KiB, most of
    it the icon).
  - `oxy-connector`: WebSocket framing against an in-memory socket (RFC 6455
    accept key, frames split 3 bytes at a time, fragmentation, pings, close,
    masked/oversized/invalid frames, refused upgrades, header injection),
    the envelope protocol, the URL rules, the 0600 token store, and the
    reconnect loop (register, save token, pair, answer, reconnect with token,
    forget, re-register after a refused token, prompt stop).
  - `oxy-app`: a scripted relay drives the real `Editor` through the panel's
    inbox (tool list without raw geometry, an edit labelled `Claude:`, the
    snapshot gate, hidden tools refused, revoke, switching off); automated
    runs and bad addresses never connect.
  - **End to end, all local** (`node relay/test/e2e.mjs`): `wrangler dev` +
    the Rust connector with its real network code + a script doing what
    Claude does (401 → metadata → DCR → pairing page → code → PKCE token
    exchange → initialize → tools/list → tools/call → refresh → revoke →
    offline): 23/23. `--tls` serves the relay over https with a throwaway CA
    so the device's `wss://` rustls path connects: 23/23. `--app` uses the
    real app (`Editor`, Claude panel tool layer) as the device: 17/17,
    ending with "Claude: Add Cube" in its undo history.
- **Not verified:** a call to the real API (no key in this environment), the
  panel on an Android tablet, the on-screen keyboard on a device; the relay
  on real Cloudflare (not deployed), and connecting from a real Claude app
  (claude.ai, desktop, mobile or Claude Code), which needs a public
  deployment; the connector on an Android device or behind a mobile network.
