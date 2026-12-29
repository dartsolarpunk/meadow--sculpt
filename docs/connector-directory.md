# Listing Meadow Sculpt in Claude's connector directory: readiness notes

*Written 29 December 2026 against the relay in `relay/` and the app's tool
layer on `meadow-v2`. Nothing here has been submitted; nothing below was run
against a deployed relay or a real Claude account.*

Today people can already use Meadow Sculpt from their own Claude as a
**custom connector** (Settings › Connectors › Add custom connector, URL
`https://<relay>/mcp`; see [RFC 0092 §6](rfcs/0092-claude-connector.md#6-remote-connector-meadow-sculpt-in-the-claude-apps-connector-list)).
A directory listing is the next step: Meadow Sculpt then shows up in Claude's
connector list without anyone pasting a URL. This page lists what Anthropic
asks of a listed connector and, for each, whether the relay and the app meet
it now, and the exact changes where they don't.

## Sources

Read on 29 December 2026 (the fetched copies were dated October 2026, so check
for newer versions before submitting):

- Submit a connector: <https://claude.com/docs/connectors/building/submission>
- Review criteria / pre-submission checklist: <https://claude.com/docs/connectors/building/review-criteria>
- Authentication for connectors: <https://claude.com/docs/connectors/building/authentication.md>
- Anthropic Software Directory Policy: <https://support.claude.com/en/articles/13145358-anthropic-software-directory-policy>

Submission is through the developer portal (claude.ai/directory/manage,
"Submit new" › "MCP connector"), from any paid Claude plan. New listings are
scanned automatically and published as **Community** connectors; some get a
human review, and popular ones may be escalated to **Verified**, where
reviewers run every tool.

## Summary

| Requirement | Status |
|---|---|
| Remote server over HTTPS | **Meets** once deployed (Cloudflare Workers) |
| OAuth 2.0 for authenticated services; Claude's client details (401 + `resource_metadata`, RFC 9728/8414 metadata, DCR, PKCE S256, `claude.ai` callback and port-agnostic loopback for Claude Code, form-encoded `/token`, rotating refresh, `invalid_grant`) | **Meets** (tested locally, RFC 0092) |
| Every tool has a `title` and `readOnlyHint` or `destructiveHint` | **Does not meet**: none of the app's 32 tools has either (only the relay's `meadow_status` does) |
| Tool names ≤ 64 characters | **Meets** (longest exposed: `transform_piece`, 15) |
| Separate read and write tools | **Partly**: `physics` mixes `get` with writes |
| No catch-all request tool | **Likely fails**: `run_command` and `run_menu` are generic command runners |
| Narrow, accurate descriptions that don't tell Claude how to behave | **Partly**: a few phrases to fix, one inaccurate label |
| Every tool succeeds with valid input; actionable errors | **Mostly**; `meadow_status` fixed in this change; needs a live device during review |
| Privacy policy URL (collection, use, storage, sharing, retention, contact) | **Meets**: `https://<relay>/privacy` (new) |
| Documentation URL | **Meets**: `https://<relay>/help` (new) |
| Support contact | **Owner to confirm**: pages point to GitHub issues; the portal likely wants an email |
| Icon | **Meets**: `packaging/meadow/meadow-sculpt-512.png` (also served at `/icon.png`) |
| Test account with sample data for reviewers | **Not possible yet**: pairing needs a code shown only on the device; see [Test account](#test-account-for-reviewers) |
| At least three example prompts | **Ready**, below |
| Server domain matches the service; developer owns or controls it | **Owner decision**: `workers.dev` is controlled by the owner but is a shared domain; a custom domain is safer, and must be chosen **before** launch |
| No conversation data collection, no profiling | **Meets**: the relay keeps no content (see `/privacy`) |
| Unsupported use cases (money transfer, AI media generation) | **Not applicable**: `view_snapshot` is a screenshot of the user's own viewport, not generated media |

## Tools Claude sees through the connector

The connector offers exactly the Claude panel's tools: `oxy_mcp::tool_defs()`
minus `HIDDEN_TOOLS` in `crates/oxy-app/src/claude_host.rs` (`screenshot`,
`scene_state`, `changes`, `get_geometry`, `set_geometry`, `patch_geometry`,
`get_viewport_state`, `set_viewport_image`, `clear_viewport_image`), served
by `claude_host::mcp_tools()`. That is 32 tools, plus the relay's own
`meadow_status` while the app is away.

None of the 32 carries `title` or `annotations` today. The portal's Tools step
groups tools by their annotations and **flags tools missing them**; that alone
blocks a listing.

### Proposed titles and hints

`R` = `readOnlyHint: true`. `W` = `readOnlyHint: false, destructiveHint: false`
(changes state but only adds, or changes view/tool settings). `D` =
`readOnlyHint: false, destructiveHint: true` (changes or removes the user's
sculpt data or files, even if undoable). Set `openWorldHint: false` on all
(they act only inside the app on the user's device).

| Tool | Proposed title | Hint | Notes |
|---|---|---|---|
| `scene_summary` | Get scene summary | R | drop "Read this first." |
| `activity` | Get activity feed | R | drop "Poll it to follow along while the user works." |
| `view_snapshot` | Get viewport picture | R | |
| `scene_info` | Get document info | R | |
| `list_pieces` | List pieces | R | |
| `piece_info` | Get piece details | R | |
| `list_strokes` | List living strokes | R | "(desktop app only)" is wrong for the remote connector (it runs on Android); say "not in oxybrush-cli" |
| `list_commands` | List app commands | R | only if `run_command` stays (see below) |
| `list_menus` | List menus | R | only if `run_menu` stays |
| `select_piece` | Select active piece | W | |
| `select_brush` | Select brush | W | |
| `set_brush` | Set brush size and strength | W | |
| `set_symmetry` | Set symmetry | W | |
| `set_camera` | Set camera view | W | |
| `add_primitive` | Add shape | W | |
| `import` | Import mesh file | W | adds pieces only |
| `stroke` | Sculpt a stroke | D | description says the undo step is "labeled Agent:"; through Claude it is "Claude:". Say "one undo step labelled with the caller" |
| `mask` | Edit mask | D | `clear` loses the mask |
| `remesh` | Voxel remesh piece | D | |
| `decimate` | Reduce piece | D | |
| `subdivide` | Subdivide piece | D | |
| `transform_piece` | Move, rotate or scale piece | D | |
| `undo` | Undo last step | D | can undo the user's own edits |
| `redo` | Redo | D | |
| `open` | Open project or mesh | D | replaces the document when `discard` is true |
| `save` | Save project | D | overwrites the project file |
| `export` | Export mesh file | D | can overwrite an existing file at the path |
| `piece_edit` | Edit piece | D → split | contains `delete` (see below) |
| `edit_strokes` | Edit living strokes | D → split | contains `delete`, `delete_group`, `bake` |
| `physics` | Physics | **mixed** → split | `get` is a read |
| `run_command` | Run app command | D | catch-all (see below) |
| `run_menu` | Choose menu item | D | catch-all (see below) |
| `meadow_status` (relay) | Meadow Sculpt connection status | R | already annotated |

Be aware of the effect in Claude: read-only tools can run without asking, and
**destructive tools always ask the user to confirm each call**. Marking
`stroke` and friends `D` is the honest reading of "modifies data", and means
Claude asks before each such edit unless the user allows the tool. Undoable
edits are still edits, so don't mark them `W` to avoid the prompt.

### Splitting mixed tools

The review rejects a single tool that both reads and writes, and prefers
writes split by kind (create / update / delete). Proposed:

- `physics` → `physics_get` (R: settings, roles, bake/play state);
  `physics_set` (W: `set` settings, `set_role`; undoable);
  `physics_playback` (W: `bake`, `stop_bake`, `play`, `pause`, `frame`);
  `physics_apply` (D: `apply_frame`, `clear_cache`).
- `piece_edit` → `piece_edit` (W: rename, show, hide, solo, duplicate) and
  `delete_piece` (D).
- `edit_strokes` → `edit_strokes` (W: set_strength, solo, show_all, group,
  add_to_group, remove_from_group, group_strength, group_visible,
  rename_group, merge_groups, ungroup, mirror, split_by_side, sculpt_into)
  and `remove_strokes` (D: delete, delete_group, keep_unmasked, bake).

### `run_command` and `run_menu` are generic command runners

`run_command` runs any of the ≈250 command-palette commands by id and
`run_menu` chooses any menu path. Between them they reach view toggles,
sculpting operations, file operations and app lifecycle commands such as
`Quit`, `Revert` ("Revert to saved") and `CloseTab` (those ask the user
before discarding work, but they still act on the app). One tool can't be
honestly annotated as both read-only and destructive, its description can't be
narrow, and it is the "catch-all request tool" shape the review criteria
reject ("Don't ship a catch-all `api_request` tool with a `method`
parameter"; split it into read and write tools by action). A listing would
probably need them split or hidden from the connector.

Proposed, in order of effort:

1. **For the first listing, hide them from the connector.** Add
   `list_commands`, `run_command`, `list_menus` and `run_menu` to a
   connector-only hidden list (the in-app panel and the local MCP server keep
   them). The typed tools already cover sculpting, pieces, transforms,
   physics, camera, files and undo. Add typed tools for any frequently needed
   command that the typed tools lack, each with its own title and hint.
2. **Or split by what the command does**, with the allowed ids in the schema
   (`enum`), so each tool is narrow and its hint is true:
   - `run_view_command` (W): commands that change only what is shown (for
     example View › Shading › X-ray);
   - `run_edit_command` (D): undoable commands that change the scene;
   - nothing else: `Quit`, `CloseTab`, `Revert`, opening or creating
     projects, and anything that needs a file chooser stay out of the
     connector.
   This needs a classification on `Cmd` (for example
   `fn remote_class(self) -> Option<RemoteClass>` next to `Cmd::what()` in
   `crates/oxy-app/src/tips.rs`, with a test that every `Cmd` is classified),
   generated `enum`s in the two tool schemas, and `run_command` refusing ids
   outside the tool's class. Drop `run_menu` from the connector either way:
   menus duplicate the commands and can't be classified as cleanly.

### Description wording to fix

The review rejects descriptions that "tell Claude how to behave" and
descriptions that don't match behaviour:

- `scene_summary`: remove "Read this first."
- `activity`: replace "Poll it to follow along while the user works." with
  "Returns entries newer than the cursor."
- `run_command`: "labelled as yours" → "labelled with the caller in the undo
  history".
- `stroke`: "One undo step labeled Agent:." is wrong through Claude (the label
  is "Claude:"). Use "one undo step labelled with the caller".
- `list_strokes` / `edit_strokes`: "(desktop app only)" → "(not in
  oxybrush-cli)"; they work on Android.
- Relay server instructions (`INSTRUCTIONS` in `relay/src/mcp.ts`): they name
  `list_commands`/`run_command`, which change with the split above, and say
  "ask the user to open it". Instructions are allowed, but keep them factual:
  what the server is, that every change is an undo step labelled "Claude:",
  that `view_snapshot` needs Share view. Update them in the same change as
  the tool split.

### Exact code changes (Rust; not made here)

1. `crates/oxy-mcp/src/tools.rs`: give `tool()` (and every call site,
   including `control::tool_defs`) a title and a hint, emitting
   `"title": …` and `"annotations": {"title": …, "readOnlyHint": …,
   "destructiveHint": …, "openWorldHint": false}`. `oxy_claude::api::api_tool`
   already copies only name, description and schema to the Messages API, so
   the in-app panel is unaffected.
2. A test in `oxy-mcp` that every tool in `tool_defs()` has a non-empty
   `title`, `readOnlyHint` equal to `is_read_only(name)`, `destructiveHint`
   set on every non-read-only tool, and a name of at most 64 characters.
3. Split `physics`, `piece_edit` and `edit_strokes` as above in
   `oxy-mcp/src/control.rs` / `tools.rs` (parsing) and
   `oxy-app/src/agent_control.rs` / `agent.rs` (execution); keep the old names
   working for the local MCP server if anyone scripts them (or note the
   change in RFC 0003 and the release notes).
4. Hide or split `run_command` / `run_menu` / `list_commands` / `list_menus`
   for the connector as above (`claude_host::mcp_tools` and `run_tool`).
5. The description fixes above.
6. `crates/oxy-app/src/claude_remote.rs` tests: assert the connector's
   `tools/list` has annotations on every tool and none of the hidden ones.

## Other requirements

### Authentication

Meets. The relay is its own OAuth 2.1 authorization server with dynamic
client registration and PKCE S256; it answers `401` with
`WWW-Authenticate: Bearer resource_metadata="…", scope="meadow"`, serves RFC
9728 and RFC 8414 metadata, accepts `https://claude.ai/api/mcp/auth_callback`
and loopback redirects on any port for `localhost` and `127.0.0.1`, takes
form-encoded `/token`, rotates refresh tokens and answers `invalid_grant`. In
the portal choose **OAuth sign-in**, **Always required**, with Claude
registering itself (DCR); no Anthropic-held client is needed.

The docs suggest CIMD or an Anthropic-held client for high-traffic servers
because DCR registers a new client on every fresh connection. The relay's
client ids are stateless (signed, nothing stored), so DCR costs nothing here.
CIMD support (`client_id_metadata_document_supported`) is optional later.

The "sign-in" is the pairing code the app shows, which reviewers can't see
without a device: see [Test account](#test-account-for-reviewers).

### Privacy policy and documentation

`https://<relay>/privacy` and `https://<relay>/help`, served by the Worker
itself (`relay/src/pages.ts`), cover collection, use, storage and retention,
third parties (Cloudflare, Anthropic), deletion and contact. The OAuth
metadata links them too. **The owner should read and approve both**, and
confirm the operator name used there ("DART Meadow (Radical Deepscale LLC)",
from `NOTICE`).

### Support contact

The repository names no support email. The pages point to
`https://github.com/dartsolarpunk/meadow--sculpt/issues`. The portal's
"support contact" field may need an email address; the owner should choose
one and it should then replace the issues link in `relay/src/pages.ts`
(`ISSUES_URL`).

### Domain: `workers.dev` or a custom domain

Neither page says whether a `*.workers.dev` address is accepted. The policy
requires that the developer "own or control any API endpoint, domain, or user
interface their Software connects to" (§3F), and the review checklist says
"the MCP server domain should match your service". A workers.dev subdomain on
the owner's own Cloudflare account is under their control, but the
registrable domain is Cloudflare's shared one and doesn't name the service,
so a reviewer may question it. **Recommendation: list it on a custom domain
the owner owns** (for example a `connect.` or `mcp.` subdomain of a DART
Meadow domain whose DNS is on Cloudflare; Workers › the worker › Settings ›
Domains & Routes).

Choose the address **before** telling people about it: every OAuth grant is
bound to `https://<address>/mcp`, and each device's token is tied to the
relay address it registered with. Moving later means every Claude app must
connect again and every device re-registers. After moving, set
`workers_dev = false` in `wrangler.toml` so only one address answers.
`PUBLIC_URL` is only needed if the relay sits behind another proxy.

### Test account for reviewers

The policy asks for "a standard testing account with sample data" (§3D) and
the portal for "every link, credential, and step". Here the credential is a
pairing code, which is single-use, lasts 10 minutes, and is shown only on the
paired device. A reviewer can't get one, so as built a reviewer can't
connect. What would work (nothing set up, no account opened):

- **A demo device:** the desktop build (Linux, under `xvfb-run` on an
  always-on machine, or a spare tablet left on charge) running Meadow Sculpt
  with *Let my Claude app control Meadow Sculpt* on, a sample scene with a
  few pieces (a bust, a sphere with cloth, a hair piece), and *Share view
  with Claude* on so `view_snapshot` works. Its files confined to a demo
  folder, and its scene reset regularly (for example on restart).
- **A reviewer code for that device only:** a relay setting (a Cloudflare
  secret such as `DEMO_PAIRING_CODE` plus `DEMO_DEVICE_ID`) that makes one
  fixed code pair with the demo device, reusable, still rate-limited, never
  valid for any other device, and removable after review. This is a relay
  change (in `Directory.claim`) with tests; it is not in this build.
- In the portal: the relay URL, the reviewer code, and steps: add the
  connector, type the code, try the example prompts.

Without that, the only option is pairing live with a reviewer, which the
portal's written process doesn't offer.

### Example prompts (the policy asks for at least three)

1. "What's in my Meadow Sculpt scene?"
2. "Add a sphere, smooth it, and add a cube next to it scaled to half its
   size."
3. "Drape the cloth piece over the sphere and bake the simulation, then tell
   me when it's done."
4. "Look at my viewport and inflate the left cheek a little." (with Share
   view on)
5. "Export the visible pieces as an OBJ to my exports folder."

### Listing fields (portal step 3 onward)

- Name: Meadow Sculpt. One-liner (≤ 200 characters), e.g. "Sculpt in Meadow
  Sculpt on your own device: shape, paint, simulate cloth and export, with
  every change an undo step."
- Categories: design / 3D.
- Documentation URL `https://<relay>/help`; privacy policy URL
  `https://<relay>/privacy`; support contact (owner); icon
  `packaging/meadow/meadow-sculpt-512.png` (or the 1024 px one).
- Use cases: reads and writes. What users need first: Meadow Sculpt
  installed, the switch on, a pairing code.
- Company: Radical Deepscale LLC (DART Meadow), website (owner).
- Data handling: the connector talks to the developer's own app (first
  party); no health data; no sponsored content.
- Compliance: seven acknowledgements, the owner's to make.
- Test & launch: the owner confirms every tool was run, through the MCP
  Inspector or as a custom connector in Claude; nobody has done this against
  a deployed relay yet.

### Functional quality

- `meadow_status` used to come back as a tool error when called; the relay
  now answers it itself as a normal result (this change).
- With the app away, every other tool returns a tool error saying "Meadow
  Sculpt isn't connected right now…", and `tools/list` offers only
  `meadow_status`. Claude reads the tool list when a chat starts
  (`listChanged` is false), so a chat started before the app connected keeps
  seeing only the status tool; the text says to start a new chat. Reviewers
  will see this unless the demo device is online.
- Errors from the app are specific (unknown command, disabled item, missing
  argument, Share view off) rather than generic.
- Response sizes: `list_commands` (≈250 entries) and `list_menus` are the
  largest text answers; `view_snapshot` is scaled to ≤ 2576 px on the long
  edge.

### Security

Per-device, revocable grants; only SHA-256 hashes stored; PKCE; single-use
codes; rotating refresh tokens with replay detection; rate limits on pairing
and registration; strict CSP and no scripts on every page; outbound-only
connection from the app; no logging. The relay terminates TLS and so could
read traffic in transit (Claude needs plaintext tool results); the privacy
page says so.
