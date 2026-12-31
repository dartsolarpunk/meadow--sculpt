<p align="center"><img src="packaging/meadow/meadow-sculpt-512.png" width="160" alt="Meadow Sculpt icon: the DART Meadow M in brushed silver with a gold leaf, over a sculpted meadow of green hills, purple and gold flowers and a winding path under a teal and violet sky"></p>
<h1 align="center">Meadow Sculpt</h1>
<p align="center">Digital sculpting for Android, Windows, macOS and Linux, by DART Meadow.<br>Built on <a href="https://github.com/crisprintsstuff/OxyBrush">OxyBrush</a>.</p>

Meadow Sculpt is DART Meadow's sculpting app. It is built on OxyBrush 6, the open-source Rust sculpting app by The
OxyBrush Contributors, and keeps all of its tools: 21 sculpting brushes, subdivision levels and dynamic detail, voxel
remesh and booleans, retopology and Poly Edit, fur and cloth, vertex paint and posing, 3D-print checks, WebAssembly
add-ons, the MCP server for AI agents and the Blender bridge.

What Meadow Sculpt adds:

- **Android.** The whole app runs natively on phones and tablets (arm64) and on Chromebooks and emulators (x86_64), drawing
  with Vulkan or OpenGL ES through wgpu, with the touch layout on by default.
- **Built for a finger.** The right side has **Tools** (Transform, Select) apart from **View** (Turn, Slide, Zoom, Fit),
  each with its name. Transform and Select open their settings as a pane in the right sidebar. Panels and windows fit
  the screen and scroll only up and down.
- **The Midnight Meadow look (default).** Deep navy panels with soft gradients, gold for whatever is active or
  selected, silver-blue on hover and a navy viewport, with its own icon set: sculpted silver with gold details for
  the tools, shapes, workspace and play bar, and every brush shown as what it does to a piece of clay. Chosen buttons
  are polished gold, on/off settings are switches, and sliders have a slim gold track with a sculpted handle.
  **Settings > Appearance > Colors > Icons** switches back to the painted icons (flat line icons and clay brush
  balls). Dark Meadow, Meadow Steel, Meadow Bronze, Meadow Navy and the other OxyBrush looks are all still there
  (Theme window > Looks); an install still on the old Dark Meadow default moves to Midnight Meadow once.
- **Slim on a tablet.** In the Touch layout the top bar, side strips, buttons and rows are about a third smaller than
  they were, so the model gets the room; a tap just beside a small control still counts. Settings > Appearance >
  Interface scale makes everything bigger or smaller together.
- **The app icon.** The DART Meadow M in brushed silver with its gold leaf, over a sculpted flower meadow, on the
  desktop, the Android launcher (adaptive, with a one-color layer for themed icons) and the launch splash, plus a wordmark
  (`packaging/meadow/meadow-sculpt-wordmark.png`). It is drawn as vectors by
  `python3 packaging/meadow/make-icon.py`; the icons inside the app come from
  `python3 packaging/meadow/make-icons.py` (numpy, Pillow and librsvg; no other renderer). The two figures in the set
  are renders of Blender's Human Base Meshes (CC0), which the app also ships as starting shapes.
- **A night-meadow welcome.** Tapping the icon opens on the Midnight Meadow backdrop with the icon in the middle (no white
  flash), then goes straight into the app with a start splash over it: a card where the icon's meadow, tree,
  mantis, hummingbird (its wings beating in a fast figure-eight blur, like the studio site's) and butterflies come
  to life under the wordmark and version, with a new sculpt from a base
  shape, Open, Import, recovery of unsaved work, recent files and help links. Tap or click beside it (or press
  Esc / Back) to close it; it comes back each start until you tick **Don't show this again** at its bottom left,
  and **Help > Show splash screen** opens it any time. Switching back to the running app returns straight to it.
- **Built for DART Meadow's tools** (in progress): the Blender side through the Arc Edge and Tessera Projection add-ons.

## Install on Android

1. Open the [latest release](https://github.com/dartsolarpunk/meadow--sculpt/releases/latest) and download the `.apk`.
2. Open the `.apk` on the phone or tablet and allow installs from that source when asked.

Projects you save go to **Documents/Meadow Sculpt** (or the app's own files folder if the system doesn't allow that).
To open a mesh, project or plugin, tap **Browse this device…** in the Open window: Android's file picker reaches
Downloads, Drive and other apps. You can also open a file with Meadow Sculpt, or share it to Meadow Sculpt, from another
app. Such a file is copied into the app first; a project is copied into the Meadow Sculpt folder.

## Move, turn, scale and select

- **Transform** (the four-way arrow on the right) shows the handles on the piece and opens their pane in the sidebar:
  Move, Rotate, Scale or all three, exact numbers, snapping, handle size. A tap on another piece picks it; a drag
  beside the handles turns the view. **Done** closes it.
- **Select** picks part of the piece with a **Rectangle, Lasso, Circle, Ellipse or Curve**. The selection shows in
  blue. **New, Add** and **Remove** say what the next shape does; **Through the model** also takes the far side, and
  **Both sides** follows symmetry. Then invert, grow, shrink, soften, move, split off, hide or delete it. **Done** keeps
  the selection, and only that part can be sculpted until you clear it.

## Remesh and Booleans from Tessera

Projection Remesh and Boolean Projection are Rust ports of the two topology tools of the
Tessera Projection Blender add-on (`oxy_topo::tessera`), so they run on the tablet without Blender:

- **Mesh → Projection Remesh (Tessera)…** (also next to OxyRemesh in the retopology panel) opens
  the Tessera window. Projection Remesh turns the active piece into quads and projects every new
  vertex back onto the original surface, so the shape doesn't drift: triangles are paired into
  quads, then the vertices are relaxed toward creases, small features and tight curves (the Arc
  Edge curvature scale) and put back on the surface. **Resolution** 1 keeps about the same
  detail, below 1 reduces (the piece is decimated first), above 1 adds detail in whole
  subdivision steps; **All quads** leaves no triangles. **Keep sharp edges** and **Keep open
  borders** hold those vertices in place. **Symmetry** can find the mirror plane on its own (any
  position or rotation) or use X, Y or Z, then make the untrusted side match the trusted one.
  Vertex color, mask and face groups follow; UVs are not carried over yet. One undo step.
- **Boolean Projection** (same window, or **Boolean Projection…** next to the Boolean buttons in
  the Pieces panel) adds, subtracts or keeps the overlap of the active piece and another one
  through a volume, then projects every vertex back onto the exact surfaces of both pieces, with
  the vertices along the seam pulled onto the line where the surfaces cross, so the seam is
  crisp instead of rounded. **Retessellate** runs Projection Remesh on the result. The other
  piece is used up unless **Keep the other piece** is ticked. One undo step.
- Measured on a 200,000-triangle sculpt (4 shared desktop cores; a tablet will be slower):
  Projection Remesh about 1.2 s at resolution 1, 0.7 s at 0.25, 2.3 s at 2; a Boolean
  Projection union of two 100,000-triangle pieces about 1.5 s, 4 s with retessellation.
  `cargo run --release -p oxy-topo --example tessera_timing` repeats it.

## The Coral demo

**☰ > File > Open the Coral demo** (also on the start screen) opens a finished character to take
apart: Coral, the panther from DART Meadow's game, as an untitled copy of a project built into the
app (`crates/oxy-app/assets/demo/coral.oxb`). Her fur is live strands colored by the paint under
them (Fur > Coat color > **Color from the painted surface**), her laser headset is 11 named pieces
in their own folder, and a hidden second sculpt has subdivision levels, which a piece with fur
can't have. `packaging/demo/make-demo.py` rebuilds the file from the game's own model.

## Physics from Tessera

The `meadow-sim` crate is a pure-Rust port of the hair and cloth solvers from the Tessera
Projection Blender add-on (XPBD, after Macklin, Müller and Chentanez 2016):

- **Fur → Settle with gravity** simulates each fur guide as a hanging strand that collides with the
  surface, then grooms the coat to where the strands come to rest. The Weight slider runs from
  keeping the current groom (0) to letting long fur hang freely (1). One undo step.
- **Cloth Filter → Fabric** sets stretch and bend resistance from the Tessera garment presets:
  Silk, Cotton, Denim, Leather and Cape.
- **Tools → Drape garment…** is the quick way into the cloth simulation, with the play bar. It lists
  every visible object with **Cloth**, **Solid** and **Ignore**: whatever is added or imported is solid
  from the start, so cloth lands on it and never passes through. Objects picked with **Select → Whole
  objects** come first. Choose a fabric preset (with its stiffness and friction, or your own), contact
  thickness and self-collision. The scene part of the window (frame range, frame rate, quality, gravity,
  wind and floor) is the same setting as in Physics & animation. **Simulate** bakes the frame range onto
  the timeline in the background, the viewport following the bake; the play bar plays and scrubs it.
  **Apply frame** keeps the frame on screen as the cloth's shape (one undo step). After a change, the
  bake is marked **Settings changed** and an orange **Rebake** button is one tap away. Cloth over 60,000
  vertices is simulated on a decimated proxy whose motion is carried back to every vertex, and cloth
  under 600 on a finer mesh.
- **Pins you paint.** In Drape garment, **Pin to** names the object that holds the cloth and **Paint
  pins…** paints how strongly: red is fully pinned, then yellow, green and blue, down to the object's own
  color where the cloth is free. A belt painted on a character's waist holds jeans or a skirt while the
  rest hangs, folds and collides. With **Live** on, the pins go along when the object is moved or posed.
  Masked vertices, everything above a height or a face group of the cloth can be pinned too.
- **Tools → Physics & animation…** turns the solvers into animation. Set the scene's
  environment (gravity on or off with strength and direction; wind direction, speed, gusts,
  turbulence and a seed so the same settings always give the same motion, with an optional wind
  zone; air drag; a floor), the frame rate (24, 30 or 60) and the frame range, and give each piece
  a role: **Cloth** (a fabric preset and pins from the mask, a height or a face group, for a
  towel pinned along a clothesline), **Hair / fur** (the piece's fur guides become strands whose
  roots ride the surface; the rest of the coat follows its guides as it does when you comb),
  **Collider** (the default) or **None**. **Bake** simulates the range in the background (Stop
  keeps the frames done), then the play bar at the bottom of the viewport plays it at the scene's
  frame rate. Like Blender's timeline, the play bar always plays, steps and scrubs the whole range
  (1–120 at 30 fps by default), baked or not; frames with no baked data show the rest pose. Its
  controls: play/pause, step, first/last, stop (back to the rest pose), loop, the current frame,
  the range, and a scrub track showing what is baked. Playback only changes what the viewport
  draws, never the pieces, so it makes no undo steps and saves nothing posed; **Apply frame** keeps
  the shown frame as the new shape in one undo step. Editing a simulated piece or a setting marks
  the bake out of date (**Settings changed** or **Pieces changed**, with an orange **Rebake**) and
  the rest pose shows until you rebake. The settings are saved in the project (`PHYS`),
  and so is the bake (`PBAK`, compact: 16 bits per axis per point a frame for cloth, one heading
  per fur guide a frame, then LZ4), so a reopened project plays straight away. A bake saved
  after edits, or that no longer matches its pieces, opens as out of date.
- **Live physics:** the **Live** switch on the play bar makes play simulate cloth and hair in real
  time instead of playing a bake. The solver runs a few frames ahead of the playhead on its own
  thread, and every frame it makes is kept, so you can scrub back, **Apply frame**, save the
  project or export to Blender exactly as with a bake. Change a setting, move or sculpt a
  collider while it plays (or while paused on a frame) and the simulation carries on from the
  frame on screen with the change: earlier frames stay, later ones are simulated again. Scrubbing
  ahead of the solver makes it catch up to the playhead. Playback waits for the solver rather than
  skipping frames (the dot on the switch turns amber and the bar says **Simulating…**), and on a
  slow device the solve gets lighter in steps to keep up (**Lighter**); a **Bake** still gives the
  full quality. Turning Live off keeps the frames simulated so far.

## Blender: send scenes with physics, open and save .blend files
## Groups, the transform gimbal and Boolean tools

- **Groups in the Pieces list.** **+ Group** (next to **+ Add**) makes a group holding the active piece and the pieces
  you Ctrl/Cmd+clicked; with nothing picked it makes an empty one. Drag pieces onto a group row (or right-click a
  piece > **Move to group…**) to put them in; drag a group onto another to nest it. Each group row folds open or shut,
  hides or shows everything in it (eye), and locks it (padlock: nothing inside can be sculpted, moved, typed into,
  used by a Boolean or deleted). Double-click the name to rename it. Right-click a group for **New group inside**,
  **Put this group in…**, **Ungroup (keep the pieces)**, **Delete group and its pieces** and the Boolean tools on
  the group. Every change is one undo step (folding is not). A piece parented under another piece is in its
  parent's group. Groups are saved in projects (a new `GRPS` section that older versions skip).
- **Move a group as one.** Click a group's name: its pieces become the pick, and the transform gizmo (**T**) moves,
  turns and scales them together, as one undo step per drag. The Transform pane then shows **Move / Rotate / Scale**
  fields for all of them (world axes, about their middle); **Apply** or Enter applies them as one undo step.
- **The gimbal on each object** is the combined gizmo: arrows move along an axis, squares move in a plane, the centre
  dot moves in the view, the coloured rings turn about an axis and the dashed outer ring about the view, the cubes scale
  along an axis and the brown ring round them, always facing you, scales evenly. The pane has the typed values for the piece.
- **Pick whole objects.** **Select → Whole objects** is a plain pointer: tap an object, drag a box over several, add or
  remove more, pick a whole group with one tap, or put the picked objects in a new group. They show in amber, and can
  then be moved together or opened in the cloth window.
- **Snapping.** **Snap** in the Transform pane, then **Move**, **Rotate** and **Scale** next to it switch each kind on or
  off on its own. **Steps** sets the move step and the scale step (any decimal, e.g. 0.25 or 0.1), the angle
  (e.g. 15°), the decimal places the fields show, and the **Handle size** (Large for fingers on a tablet; the
  Android build starts at Large). Holding Shift while dragging snaps all three. All of it is kept in your settings.
- **Boolean tools** under the Pieces buttons work on the pick or a picked group: **Join** (as they are),
  **Union**, **Difference** (the others cut out of the active piece), **Intersection**, and **Join & retessellate**,
  which joins them and rebuilds one clean, even surface (Tessera Projection Remesh; until that port is merged it
  uses the voxel remesh). Each runs in the background and lands as one undo step; the active piece keeps the result,
  its name and its group.
- **Exports keep the groups.** GLB/glTF write each group as a node holding its pieces and subgroups (Blender's importer
  shows them as empties with the pieces under them), OBJ writes a `g Body/Arms` line before each piece's `o` line, and
  importing those files back makes the same groups.

## Blender: send scenes with physics, open .blend files

- **File → Export everything (.glb)…** (Ctrl+E) writes one standard glTF 2.0 file with all the
  scene has: pieces with paint, UVs, materials and textures, groups and parents, sculpt layers
  as shape keys, fur as ribbons in its colors, copies on surfaces, saved cameras, the viewport
  lights when they are on, and the physics. What a scene doesn't have is left out. Baked cloth
  goes as one morph target per frame and a STEP animation "Meadow physics", which Blender's own
  glTF importer turns into shape keys and an action (the cloth plays in plain Blender), plus the
  `MEADOW_tessera_physics` extension (environment, wind, every piece's role and settings, cloth
  pin weights, fur guides with their baked motion) that the **Tessera Projection** add-on (0.7.0
  and later, Blender 5.2 LTS and 5.3) reads to set the simulation up again, so you can keep
  going in Blender. Very large bakes are written every Nth frame to stay under about 256 MB. The
  format is in [docs/formats/meadow-tessera-gltf.md](docs/formats/meadow-tessera-gltf.md).
- **File → Export as** has the other types; each asks where to save it. Exports run in the
  background, and a window says where the file is and what is in it, or what went wrong. On
  Android its **Save a copy…** puts the file in Downloads, Drive or another app.
- **Importing** a `.glb`/`.gltf` with that extension (from Meadow or from Tessera's "Export for
  Meadow Sculpt") restores the roles and settings (one undo step after the import), grows fur
  combed along the file's guides on hair pieces that have none, turns cloth pins into the mask,
  and puts the baked frames on the play bar. If the import was resized to fit the scene, the
  frames are left out (bake again).
- **File → Import** (or Open) reads Blender **`.blend`** files without Blender: every mesh
  object, placed as in Blender (location, rotation, scale, parents) and turned from Blender's
  Z-up to Meadow's Y-up, with its faces and first UV map, compressed (zstd or the older gzip) or
  not, with the classic headers or the larger ones of Blender 5.0+. Tested on files saved by
  Blender 3.0, 5.1 and 5.3. Modifiers,
  shape keys, materials, curves and linked libraries are not applied.
- **File → Export as → Blender .blend** (and `oxybrush-cli convert in.oxb out.blend`) writes
  a Blender file that Blender **4.2 LTS and later** opens directly (verified with Blender 4.2.23
  LTS and 5.3.1): one mesh object per visible piece with its name, origin at the centre of its
  bounds, parents, groups as nested collections, quads where Meadow has them, UVs, vertex
  colour, the sculpting mask and face groups (as Blender's sculpt mask and face sets), a
  material per piece (base colour, roughness, metallic; Blender 5 shows it as a Principled
  BSDF) and living-stroke layers as shape keys. With physics in the scene it also writes the
  roles and settings as custom properties in the keys the **Tessera Projection** add-on uses
  (`meadow_role`, `meadow_piece`, `meadow_tessera_env`), a baked cloth as one shape key per
  frame stepped by an action (it plays in plain Blender), cloth pins as the `ClothPins` vertex
  group, and fur guides as hair curves on their piece with the baked frames stored on them
  (Tessera plays them). The app's export adds the physics; the command line writes the
  geometry, parents and materials. Details and limits:
  [docs/formats/blend-export.md](docs/formats/blend-export.md).

## Claude in the app

**Claude** (top bar, or **☰ > Claude…** under Plugins) shows both ways to work with Claude, step by step. **Chat here with an API key** opens a chat with Claude, who can run the app for you: menus and commands, brushes, pieces,
transforms, physics (roles, settings, bake, play), export, the camera and strokes in the viewport, and the buttons and
sliders inside every panel and window (fur, Tessera, cloth, garments, lights, plugin panels) and the tools worked by
hand in the view. Every change is one undo step labelled **Claude:**, and each tool call shows in the chat as it runs.
Type with the keyboard, or on a tablet tap the box to bring up the on-screen keyboard; its microphone works too (a
hands-free voice mode is designed but not in this build). Installing or running outside code, updates, web pages, file
choosers and questions about unsaved work stay with you.

- **Attach** pictures, and on Android video clips. Claude's API takes no video, so a clip goes as up to 16 still frames
  without sound. **Claude app** beside an attachment hands it to the Claude app through Android's share.

- **Your own key, off by default.** On the first visit, tick *Let Claude use the internet* and paste an API key
  from the [Anthropic Console](https://platform.claude.com) (API keys). The key stays on this device, in its own file
  beside the settings, readable only by you; usage is billed to your Console account. Claude.ai subscriptions can't
  sign in to other apps. Pick the model (Claude Opus 5.6 by default) and how hard it thinks.
- **Let Claude see the model** is a switch in the panel, off at every launch. While it's on, a red-dot badge sits on the
  viewport and each message carries a picture of it; with it off, Claude follows along from the scene summary and the
  activity feed (what's loaded, operations as they run, their results).
- Nothing goes to Meadow Sculpt's servers. Automated runs never connect.

### From your own Claude app (remote connector)

You can also drive Meadow Sculpt from the Claude you already use (claude.ai, the Claude desktop and mobile apps, or
Claude Code) with your own Claude account, no API key needed. It goes through a small relay that whoever builds the
app deploys for free on Cloudflare ([relay/](relay/README.md)).

1. In Meadow Sculpt: **Claude > Connect my Claude account**, then follow the four steps: turn it on, copy the address, get a
   code.
2. In Claude: **Customize > Connectors > + > Add custom connector**, URL `https://<relay>/mcp`, then **Connect** and type the
   code. In Claude Code: `claude mcp add --transport http meadow-sculpt https://<relay>/mcp`, then authenticate from
   `/mcp`.

Meadow Sculpt has to stay on screen while Claude works. On one tablet, put the two apps side by side (split screen), or
use Claude on another device.

While a Claude app is connected a badge on the viewport says so, with **Disconnect**. Claude gets the same tools and
limits as the panel (pictures only while Share view is on), every change is an undo step labelled **Claude:**, and the
app only ever connects out. The switch is off by default and never on in automated runs.

The same tools are on the local MCP server for Claude Desktop, Claude Code and other agents on your computer
([docs/mcp.md](docs/mcp.md)). Design, voice, the relay and its free-tier limits:
[RFC 0092](docs/rfcs/0092-claude-connector.md).

## Build it yourself

```sh
# Desktop (any OS): the same as OxyBrush; add --features claude,connector for the Claude panel's and the remote
# connector's network access (MEADOW_RELAY_URL=https://… bakes in a relay address)
cargo run --release -p oxy-app

# Android: Rust 1.99.1, the NDK, cargo-ndk, Java 17 and Gradle 8.9+
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk
cargo ndk -t arm64-v8a -t x86_64 -P 26 -o android/app/src/main/jniLibs build --release -p meadow-android
gradle -p android assembleRelease        # android/app/build/outputs/apk/release/app-release.apk
```

The Android app is one small Java class around the Rust library: `MeadowActivity` (a NativeActivity) asks Android for
the file picker, opened and shared files and the clipboard, and `crates/meadow-android` exports `android_main`, which
starts the same app as the desktop build (`oxy_app::android_run`). The Open/Save window
(`crates/oxy-app/src/dialogs.rs`) lists the Meadow Sculpt folder and opens the system picker for everything else, and the app redraws into a fresh surface each time it comes back on
screen.

The `.github/workflows/android.yml` workflow builds the APK on every push. To sign it with a fixed key (so new versions
install over old ones), add the repository secrets `MEADOW_KEYSTORE_B64` (the keystore, base64) and
`MEADOW_KEYSTORE_PASSWORD`; without them it's signed with a debug key.

The same run also builds the **Google Play bundle** (`MeadowSculpt-google-play-bundle`, an `.aab`), signed with the same
key, which is then the *upload key* in Play Console. It is only on the run's page, not on the public release. A bundle
signed with the debug key is refused by Google Play, so the two secrets are needed.

## Credits and license

Meadow Sculpt is © 2026 Radical Deepscale LLC (DART Meadow). **Meadow Sculpt's own code is not open source**: it is
proprietary, all rights reserved, under [LICENSE-MEADOW](LICENSE-MEADOW). The source is published so it can be read
for reference; copying, modifying, redistributing or selling it needs written permission.

Meadow Sculpt is built on [OxyBrush](https://github.com/crisprintsstuff/OxyBrush) © 2026 The OxyBrush Contributors.
The OxyBrush code, including the OxyBrush parts of files that Meadow Sculpt changed, stays licensed under either of
[Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option. [docs/LICENSING.md](docs/LICENSING.md)
lists, file by file, which files are Meadow Sculpt's own, which are OxyBrush, and which mix the two (regenerate it
with `python3 scripts/license_record.py`), and [NOTICE](NOTICE) says what Meadow Sculpt changed. Meadow Sculpt is not
made or endorsed by the OxyBrush project. OxyBrush's own README is kept in
[docs/OXYBRUSH_README.md](docs/OXYBRUSH_README.md).

Third-party parts keep their own licenses: the Inter interface font (SIL Open Font License 1.1), the human base meshes
from Blender's Human Base Meshes bundle (CC0 1.0), the vendored winit crate in `third_party/` (Apache-2.0), and the
Rust crates compiled into the app. **Help > Licenses & credits** in the app shows all of them, offline, including the
license text of every crate in the Android build (regenerate that list with `python3 scripts/third_party_notices.py`).
