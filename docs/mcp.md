# Controlling OxyBrush from an AI agent (MCP)

OxyBrush can speak the [Model Context Protocol](https://modelcontextprotocol.io)
so an agent on **this computer** can sculpt in tandem with you: list pieces,
stroke, remesh, undo, and look at a viewport screenshot. It is **off by
default**. Nothing is sent off the machine. The design is
[RFC 0003](rfcs/0003-mcp.md).

## Turn it on

1. Settings > **Local AI agent**.
2. **Copy connection**. That copies the address (`http://127.0.0.1:<port>/mcp`)
   and a session token.
3. Paste those into your MCP client (below). Use `127.0.0.1`, not a LAN
   address. `localhost` is accepted only when it resolves to loopback; some
   systems try IPv6 first, and this server is IPv4 loopback only.
4. While the agent is talking to OxyBrush, the status bar says **Agent
   connected — Disconnect**. Disconnect (or **New token** in Settings)
   invalidates the token immediately. Unchecking the setting stops the
   listener. A new launch always uses a new token.

The agent and you share one undo history. Agent steps are labeled
`Agent: …`. Python plugins use the same tools on a listener of their own
(a new port and token for each run, 127.0.0.1 only), so they don't need
this setting and their steps are labeled `Plugin: <name>: …`. Don't ask it to open another project over unsaved work unless
you mean it: it has to pass `discard: true`.

Screenshots and automated runs never start the listener.

## Headless, on a file

`oxybrush-cli mcp` speaks MCP on stdin/stdout and does not open a socket.
Give it a project or a mesh, or omit the path to start from a sphere.
Screen-space strokes use an 800×600 virtual view. `screenshot` only works
in the desktop app.

```bash
oxybrush-cli mcp sculpt.oxb
```

The process does not save unless the agent calls `save` or `export`. It
will not overwrite the file it was given except by an explicit `save` of
that project.

## Attach a stdio client to the live app

Clients that can only launch a command still reach the running app:

```bash
oxybrush-cli mcp --attach 127.0.0.1:PORT --token TOKEN
```

`--attach` refuses any host other than `127.0.0.1` or `localhost`. The
port and token are what **Copy connection** shows. The CLI has to be the
one shipped with this version of OxyBrush (`oxybrush-cli` next to the app,
or `cargo run -p oxy-cli -- mcp …`).

## Client setup

Replace `PORT` and `TOKEN` with the values from Settings. The token is a
secret for this session; don't commit it.

### Cursor

`.cursor/mcp.json` in the project, or Cursor Settings > MCP. Either the
running app:

```json
{
  "mcpServers": {
    "oxybrush": {
      "url": "http://127.0.0.1:PORT/mcp",
      "headers": { "Authorization": "Bearer TOKEN" }
    }
  }
}
```

or a stdio launch that attaches to it (works even if the client has no
header field):

```json
{
  "mcpServers": {
    "oxybrush": {
      "command": "oxybrush-cli",
      "args": ["mcp", "--attach", "127.0.0.1:PORT", "--token", "TOKEN"]
    }
  }
}
```

To edit a file with no window at all, drop `--attach` and `--token` and
pass the file path instead: `"args": ["mcp", "/absolute/path/sculpt.oxb"]`.

### Claude Desktop

Claude Desktop launches stdio servers. In
`claude_desktop_config.json` (Settings > Developer > Edit Config):

```json
{
  "mcpServers": {
    "oxybrush": {
      "command": "oxybrush-cli",
      "args": ["mcp", "--attach", "127.0.0.1:PORT", "--token", "TOKEN"]
    }
  }
}
```

Use the full path to `oxybrush-cli` if it is not on `PATH`. Restart Claude
Desktop after saving. For a headless file, use `"args": ["mcp", "C:\\path\\sculpt.oxb"]`
(or the POSIX path).

### Claude Code

```bash
claude mcp add oxybrush -- oxybrush-cli mcp --attach 127.0.0.1:PORT --token TOKEN
```

Or a project `.mcp.json` with the same `command` / `args` shape as Cursor.

### VS Code (Copilot)

`.vscode/mcp.json`:

```json
{
  "servers": {
    "oxybrush": {
      "type": "stdio",
      "command": "oxybrush-cli",
      "args": ["mcp", "--attach", "127.0.0.1:PORT", "--token", "TOKEN"]
    }
  }
}
```

A URL entry (`"type": "http"`, `"url"`, `"headers"`) works too when the
client build speaks Streamable HTTP. OxyBrush's listener accepts POST
`/mcp` with a bearer token and answers JSON. It does not open a
server-sent-events stream; use `--attach` for clients that require one.

## Tools

| Tool | What it does |
|---|---|
| `scene_info` | Document path, modified flag, active piece, brush, symmetry, camera, viewport size, next undo |
| `list_pieces` / `piece_info` / `select_piece` | Pieces by index, id or name |
| `open` | Open an `.oxb` (needs `discard: true` if the document is dirty) or import a mesh |
| `save` | Atomic project save. Path optional once the document has one |
| `import` | Add meshes as pieces (one undo step) |
| `export` | glTF/GLB, OBJ, STL, PLY or 3MF. Refuses to overwrite the project or an opened input. glTF/GLB follow the glTF compression setting (File menu, Preferences > General); 3MF uses the scene unit size in millimetres |
| `add_primitive` | `sphere`, `cube` or `plane` |
| `select_brush` | Any built-in brush, by name or key (`draw`, `clay_strips`, …) |
| `set_brush` | `size` (same units as the size slider) and `strength` (0–1) |
| `set_symmetry` | Mirror `x`/`y`/`z`, and `radial` copies around `radial_axis` |
| `stroke` | `space` `world` or `screen`, `points`, optional `invert` and `pressure` |
| `mask` | `clear`, `fill`, `invert`, `blur`, `sharpen`, `grow`, `shrink`, `cavities`, `peaks` |
| `remesh` | Voxel remesh; optional `resolution` 8–320 |
| `decimate` | `keep_percent` or `triangles` |
| `subdivide` | Optional `smooth` (default true) |
| `undo` / `redo` | The shared history, including your own steps |
| `set_camera` | `view` (`front`, `back`, `left`, `right`, `top`, `bottom`), angles, or `frame: true` |
| `screenshot` | PNG of the viewport in the desktop app. Screen points match its pixels |
| `scene_state` | The document as JSON for programs: pieces with bounds and `topology_version` / `edit_version` / `face_version`, visible bounds, and the camera as data (eye, target, up, field of view, column-major view and projection matrices) |
| `changes` | Events since a cursor (`piece_added`, `geometry_changed`, `camera_changed`, …). Call without `since` to get a cursor; `timeout_ms` (≤ 10000) waits for the next change |
| `get_geometry` | Writes a piece's arrays (positions, normals, indices, and on request colors, mask, groups, hidden) to a binary `OXYG` file in a temporary folder and returns its path and layout |
| `set_geometry` | Applies positions, vertex colors, or mask from an `OXYG` file. Counts must match. Optional `topology_version` checks for stale writes. |
| `patch_geometry` | Writes absolute positions, colors, or mask at selected vertex indices. Pass `patch.indices` in the vertex order from `get_geometry`, the corresponding arrays, and `topology_version`. |
| `get_viewport_state` | Returns physical pixel dimensions, camera, and a `view_token` for the current view. Single desktop viewport only. |
| `set_viewport_image` / `clear_viewport_image` | Shows or removes a temporary image over that viewport. Set uses a local raw RGBA8 file and the matching `view_token`. |
| `list_strokes` | The active piece's living strokes and stroke groups (ids, brush, strength, group), or `enabled: false` while Living strokes is off. Desktop app only |
| `scene_summary` | Everything loaded and running as JSON: tabs and files, pieces (bounds, subdivision levels, fur, parent, physics role), brush, symmetry, physics and bake state, the running operation, recent undo steps, the status line, whether the view is shared. Desktop app only |
| `activity` | The live feed since a cursor: operations started and finished (with timings and results), undo steps by the user or agents, undo, tabs opened/closed/saved, status messages, tool calls. `{since, limit}` → `{cursor, entries, truncated, more}`. Desktop app only |
| `view_snapshot` | The viewport as PNG **only while the user has switched on "Let Claude see the model"** (a badge shows on the viewport); an error otherwise. Desktop app only |
| `list_commands` / `run_command` | Every command-palette command (id, name, what it does, menu path, shortcut), optional `query`; run one by id exactly as the palette does. Commands that open a file chooser refuse (use `open`/`import`/`save`/`export`). Desktop app only |
| `list_menus` / `run_menu` | The menus as paths (`View › Shading › X-ray`) with enabled and checked state; choose one by path (`>` works too). Items that open web pages, the file manager or the clipboard, or run or install outside code, refuse. Desktop app only |
| `screen_controls` | The windows, panels and controls on the screen now: id, kind, name, window, value, range, on. `window` and `query` narrow it. Desktop and Android app only |
| `use_control` | Works one of them, by `id` or `name` (and `window`): press it, set its `value`, or `drag` across it. Replies with its new state, what appeared, and windows opened or closed. Desktop and Android app only |
| `viewport_gesture` | Presses and drags along `points` in the viewport with the tool in hand, with `shift`/`ctrl`/`alt`, `clicks` and `button`: transform handles, selection shapes, cut lines, tubes, combing. Desktop and Android app only |
| `transform_piece` | `translate`, `rotate_deg`, `scale` (number or `[x, y, z]`) about the gizmo pivot, one undo step. Desktop app only |
| `piece_edit` | `op` rename (`new_name`), show, hide, solo, duplicate. Rename and visibility aren't undo steps, as in the Pieces list. Desktop app only |
| `delete_piece` | Deletes a piece (by id, index or name; the active piece by default), one undo step. Desktop app only |
| `select_pieces` | Picks whole objects: `pieces` (names or ids) and/or a `group` by name, `mode` new/add/remove; `make_group` puts them in a new group (one undo step). Desktop app only |
| `cloth_pins` | Paints how strongly an object holds the cloth on it: `center` + `radius`, `low` + `high` heights, or `everywhere`; `fade`, `strength` 0–1 (0 erases), `cloth` the piece pinned to it. One undo step. Desktop app only |
| `physics_get` | Physics settings, piece roles and the bake/play state as JSON. Desktop app only |
| `physics_set` | `settings` (the fields to change) or `role` none/collider/cloth/hair for a piece with `options`; one undo step. Desktop app only |
| `physics_playback` | `op` play, pause, frame (`frame`), stop_bake (keeps the frames finished so far). Desktop app only |
| `physics_bake` | `op` bake (in the background, replacing earlier baked frames) or clear_cache. Desktop app only |
| `physics_apply_frame` | Keeps the frame on screen as the pieces' shape, one undo step. Desktop app only |
| `edit_strokes` | One Strokes window action that removes nothing, by `op`: `set_strength`, `solo`, `show_all`, `group`, `add_to_group`, `remove_from_group`, `group_strength`, `group_visible`, `rename_group`, `merge_groups`, `ungroup`, `mirror`, `split_by_side`, `sculpt_into`. Same JSON as the plugin API's [`stroke_command`](plugins/api-reference.md#living-strokes-read_scene-edit_strokes-4). Desktop app only |
| `remove_strokes` | The Strokes window actions that remove: `delete`, `delete_group`, `keep_unmasked`, `bake`. Same JSON as `edit_strokes`. Desktop app only |

`stroke` points are `[x, y]` in viewport pixels (top-left origin) or
`[x, y, z]` in world units. Take a screenshot first when working in the
app: the image is the viewport, and a point in the image is a screen point.

### For plugins: following the document

`scene_state`, `changes` and `get_geometry` are for programs that keep their
own copy of the scene, such as an external renderer ([RFC 0007](rfcs/0007-plugin-api-read-access.md)).

- **Is a piece different from last time?** Compare its three versions with
  the ones you saw. They change whenever the triangles, the surface (positions,
  mask, color) or the face groups and hidden faces do. Compare for equality:
  undo can bring back an older piece with older numbers.
- **What changed?** `changes {}` returns `{"cursor": n, "events": []}`. Pass
  that cursor back with `timeout_ms` and the call returns as soon as
  something changes. Repeated events of one kind (a camera being dragged) are
  merged, so you see one `camera_changed`, not one per frame. If `truncated`
  is true, more than 1024 changes happened since your cursor: read
  `scene_state` again.
- **Geometry:** the `OXYG` file is little-endian. A 24-byte header (`OXYG`,
  format version, vertex count, triangle count, a bit set of the sections,
  reserved), then each section 4-byte aligned. The reply's `layout` gives
  every section's offset, element type (`f32`, `u32`, `u8`), components and
  whether it is per vertex or per triangle, so a client needs no other
  description. Colors are sRGB 0–1 (white means unpainted). The folder keeps
  only the newest few files, so read yours right away.
- In `oxybrush-cli mcp` only your own calls change the document, so
  `changes` never waits there.

### Writing geometry and displaying a render

Pass the same `undo_group` to consecutive `set_geometry` and
`patch_geometry` calls on one piece to undo them together. Each geometry
event from those tools includes an `origin`. Compare it with the
`session_origin` in your `changes` reply to recognize your own writes.

To match the desktop lighting rig, read `lighting` from `scene_state`.
To show your render, send a local file containing exactly
`width * height * 4` bytes of straight-alpha sRGB RGBA8 pixels, from the
top row down. The limit is 64 MiB. Use the token from before rendering.
The image clears when the view or scene changes. [RFC 0053](rfcs/0053-mcp-geometry-write.md)

The [Python SDK](../python/README.md) wraps these tools, reads OXYG files
into arrays, and provides `follow_changes()` to iterate over events.

`list_commands` and `list_menus` read the app's own command palette and
menu model, so new features are reachable without new tools. What has no
command (the buttons, sliders and lists inside panels and windows, and tools
worked by hand in the view) is reached with `screen_controls`, `use_control`
and `viewport_gesture`, which go through the interface's accessibility tree:
a control added to the app is covered as soon as it has a name, and a test
opens every window to check that they do. Calls that
watch or stop a running operation (`activity`, `scene_summary`,
`physics_get`, `physics_playback` `stop_bake`) run during it; other edits wait for it.

Every tool in `tools/list` has a `title` and `annotations`: `readOnlyHint`
(true for the reads above), `destructiveHint` (true for tools that change or
remove the user's sculpt data or files, even undoably: `stroke`, `mask`,
`remesh`, `decimate`, `subdivide`, `transform_piece`, `delete_piece`,
`remove_strokes`, `physics_bake`, `physics_apply_frame`, `undo`, `redo`,
`open`, `save`, `export`, `set_geometry`, `patch_geometry`, `run_command`,
`run_menu`, `use_control`, `viewport_gesture`), `idempotentHint`, and `openWorldHint: false`. Clients such as
Claude may ask before running a destructive tool.

**Changed in this version:** `physics` was split into `physics_get`,
`physics_set`, `physics_playback`, `physics_bake` and
`physics_apply_frame`; deleting a piece moved from `piece_edit` to
`delete_piece`; and `delete`, `delete_group`, `keep_unmasked` and `bake`
moved from `edit_strokes` to `remove_strokes`. The old forms answer with an
error naming the new tool.

## Claude inside the app

**Claude** (top bar or main menu) uses these same tools from a chat panel in the app,
in-process (no socket), with the user's own Anthropic API key. Its edits are
labelled `Claude:`. It doesn't offer `screenshot` (it has the gated
`view_snapshot`), the raw geometry-file tools, or `changes`/`scene_state`
(it has `activity`/`scene_summary`). See the README and
[RFC 0092](rfcs/0092-claude-connector.md).

## What the agent cannot do

- Reach any host but this machine's loopback, or any port you did not opt into.
- See the token from inside a tool. You paste it into the client yourself.
- Bypass undo. If a stroke was wrong, `undo` (or Ctrl+Z) removes it.
- See the viewport through `view_snapshot` unless the user has switched on
  Let Claude see the model.
- Open a file chooser, a web page or the file manager, use the clipboard, or
  run or install Python plugins and add-ons, through `run_command`,
  `run_menu` or `use_control`. An add-on the user installed can be used.
- Work the Claude window (the key, the switches, the connection), the
  Plugins, AI agent and Updates pages of Preferences, or the app's own
  questions about unsaved work. A Python plugin can't work the app's controls.
