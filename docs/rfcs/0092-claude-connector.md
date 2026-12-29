# RFC 0092: Claude in Meadow Sculpt — chat panel, full app control, and a remote connector

- **Status:** Phase 1 (in-app panel, tool layer, activity feed, gated snapshots) implemented; voice and the remote connector designed, not built
- **Requested by:** Justin (DART Meadow), Dec 2026
- **Changes:** AGENTS.md "No network calls" list gains a third opt-in feature (the Claude panel)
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
| A future remote connector (below) | the app dials out to a relay | `Claude:` |

New **control tools** (`oxy-mcp/src/control.rs`, executed in
`oxy-app/src/agent_control.rs`):

| Tool | What it does |
|---|---|
| `list_commands` / `run_command` | Every command-palette command (≈250) by stable id, with its menu path, shortcut and description; runs exactly as the palette does. Built on `palette::entries` / `palette::run_cmd`, so **new features are covered with no change here**. |
| `list_menus` / `run_menu` | The menu bar as a tree of paths (`View › Shading › X-ray`) with enabled and checked state; choosing one is `menu_model::activate`, like a click. Same automatic coverage. |
| `scene_summary` | Tabs, files, pieces (bounds, levels, fur, parent, physics role), brush, symmetry, physics, running operation, recent undo steps, status, sharing state. |
| `activity` | The live feed (below). |
| `view_snapshot` | The viewport as PNG, **only while the user's Share view switch is on**. |
| `transform_piece` | Move / rotate / scale about the gizmo pivot (`apply_gizmo_transform`), one undo step. |
| `piece_edit` | Rename, show, hide, solo, duplicate, delete. |
| `physics` | Get/set scene physics settings, set a piece's role (cloth/hair/collider/none with options), bake, stop, play, pause, frame, apply frame, clear cache. |

Plus the existing typed tools (strokes in screen or world space, brushes,
symmetry, masks, remesh, decimate, subdivide, camera, open/save/import/
export, undo/redo, living strokes).

Rules carried over from RFC 0003: every edit is an ordinary undo step
labelled with the caller; mutating calls wait while the user is mid-stroke
or an operation runs (watching or stopping a bake still works); long work
runs in the editor's background jobs. Commands that need a **file chooser**
refuse and point to the path-based tools. Menu items that open web pages,
the file manager or the clipboard, or run or install outside code (Python
plugins, add-on install), are refused: those stay the user's.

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

- **Share view with Claude** is a switch in the Claude panel. It is **off at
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
(desktop keyboard, or the on-screen keyboard: focusing the box raises it on
Android via the vendored winit's `show_soft_input`), Enter to send,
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

#### Accounts: API keys, not claude.ai sign-in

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

Nothing goes to Meadow Sculpt's servers; there are none in this phase.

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

Goal: in the user's Claude app (claude.ai, desktop, mobile), **Settings ›
Connectors › Add custom connector**, paste a URL, sign in, and Claude can
drive Meadow Sculpt on their tablet with **their own Claude subscription**.

A tablet app can't be reached by Claude's servers (no public address, NAT,
sleeps). So a small **relay** sits in between and the app **dials out** to it.

```
Claude (user's account) ──HTTPS MCP (Streamable HTTP, OAuth bearer)──▶ Relay
                                                                         ▲
Meadow Sculpt on the tablet ──WSS, outbound only, device token────────────┘
```

**Relay** (a small stateless-ish service):

- `POST /mcp` — Streamable HTTP MCP endpoint. `tools/list` and `tools/call`
  are forwarded over the paired device's socket and answered with its reply
  (time-out 120 s; long operations return "started" and Claude polls
  `activity`). If no device is online: a clear tool error ("Meadow Sculpt
  isn't open").
- OAuth 2.1 authorization server per the MCP authorization spec:
  `/.well-known/oauth-protected-resource`, `/.well-known/oauth-authorization-server`,
  dynamic client registration (`/register`), `/authorize` with PKCE (S256),
  `/token` with short-lived access tokens (1 h) and rotating refresh tokens.
- `/authorize` doesn't need user accounts of its own: it **is** the pairing
  step. It shows "Enter the code shown in Meadow Sculpt", and the access
  token it issues is bound to that device.
- `GET /device` (WebSocket): the app connects with its device token.

**Pairing:** in the app, Claude panel › Connect to Claude app → the app
generates a device key pair, registers with the relay (gets a device id and
token), and shows a 8-character one-time code (10 min). The user adds the
connector in Claude, the OAuth window asks for that code, and the relay binds
the OAuth grant to the device. The app lists paired connectors and can revoke
each (the relay drops the grant at once).

**Security:**

- Outbound only from the app (no listening socket, no port forwarding).
- Per-device, revocable grants; tokens stored hashed on the relay; the
  device token lives in the app's private storage like the API key.
- The relay stores **no** scene data, prompts, tool arguments or images:
  messages pass through memory only; logs carry ids, sizes and timings, never
  bodies. (TLS terminates at the relay, so it *could* read traffic in
  transit; Claude itself needs plaintext tool results, so end-to-end
  encryption to Claude isn't possible. Publish the relay's source so this is
  checkable.)
- The same app-side gates apply: the Share view switch, the badge, undo
  labels, file-chooser and outside-code refusals. The app shows "Claude app
  connected" while a remote session is active, with Disconnect.
- Rate limits per device and per grant; message size caps (snapshots ≤ 5 MB).
- Origin/redirect allow-list for OAuth (Claude's documented callback URLs).

**Hosting (estimates, Dec 2026 list prices; verify before choosing):**

| Option | Fit | Cost |
|---|---|---|
| Cloudflare Workers + one Durable Object per device (WebSocket hibernation) | Best fit: holds sockets cheaply, global, no server to patch | Workers Paid plan ≈ $5/month base covers a small user base |
| Fly.io / Railway small VM running a Rust binary (axum or tiny-http + tungstenite) | Simple, same language as the app | ≈ $2–7/month for one shared-CPU VM |
| GitHub Pages | Can't: static files only, no WebSocket or server code | — |

A custom domain (e.g. `connect.radicaldeepscale.com`) needs TLS, which both
options provide. Traffic is small (JSON plus occasional snapshots).

**What it needs from Justin:** pick a host and create the account; a domain
or subdomain; review the OAuth consent wording; confirm current requirements
for custom connectors in the Claude apps (plans that allow them, required
OAuth endpoints, callback URLs) against Anthropic's connector docs at build
time — they change.

`crates/oxy-relay` holds the relay's protocol core (pairing codes, PKCE
check, grant binding, request routing) as a plain library with tests; it is
not a dependency of the app or the APK, has no network code, and is not
deployed.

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
- Headless screenshots of the panel (`MEADOW_DEMO_CLAUDE=chat|running|setup`).
- **Not verified:** a call to the real API (no key in this environment), the
  panel on an Android tablet, the on-screen keyboard on a device.
