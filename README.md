<p align="center"><img src="packaging/meadow/meadow-sculpt-512.png" width="160" alt="Meadow Sculpt icon: a chrome DART Meadow M and an orange leaf in front of a sphere draped in matte navy, teal, emerald and violet velvet, on a dark matte glass tile"></p>
<h1 align="center">Meadow Sculpt</h1>
<p align="center">Digital sculpting for Android, Windows, macOS and Linux, by DART Meadow.<br>Built on <a href="https://github.com/crisprintsstuff/OxyBrush">OxyBrush</a>.</p>

Meadow Sculpt is DART Meadow's sculpting app. It is built on OxyBrush 6, the open-source Rust sculpting app by The
OxyBrush Contributors, and keeps all of its tools: 21 sculpting brushes, subdivision levels and dynamic detail, voxel
remesh and booleans, retopology and Poly Edit, fur and cloth, vertex paint and posing, 3D-print checks, WebAssembly
add-ons, the MCP server for AI agents and the Blender bridge.

What Meadow Sculpt adds:

- **Android.** The whole app runs natively on phones and tablets (arm64) and on Chromebooks and emulators (x86_64), drawing
  with Vulkan or OpenGL ES through wgpu, with the touch layout on by default.
- **The DART Meadow look.** Navy glass panels, a gold accent and a navy viewport (Theme window > Looks > Meadow). The
  other OxyBrush looks are all still there.
- **A night-meadow welcome.** Tapping the icon opens on the Dark Meadow backdrop with the icon in the middle (no white
  flash), then goes straight into the app with a start splash over it: a card where the icon's meadow, tree,
  mantis, hummingbird and butterflies come to life under the wordmark and version, with a new sculpt from a base
  shape, Open, Import, recovery of unsaved work, recent files and help links. Tap or click beside it (or press
  Esc / Back) to close it; it comes back each start until you tick **Don't show this again** at its bottom left,
  and **Help > Show splash screen** opens it any time. Switching back to the running app returns straight to it.
- **Built for DART Meadow's tools** (in progress): the Blender side through the Arc Edge and Tessera Projection add-ons.

## Install on Android

1. Open the repository's **Actions** tab, choose the latest **Android APK** run, and download **MeadowSculpt-android-apk**.
   Tagged versions (`v6.0.0-meadow.1` and later) are also on the **Releases** page.
2. Open the `.apk` on the phone or tablet and allow installs from that source when asked.

Projects you save go to **Documents/Meadow Sculpt** (or the app's own files folder if the system doesn't allow that).
To open a mesh or project, copy it into that folder first; the Open window lists what's there.

## Physics from Tessera

The `meadow-sim` crate is a pure-Rust port of the hair and cloth solvers from the Tessera
Projection Blender add-on (XPBD, after Macklin, Müller and Chentanez 2016):

- **Fur → Settle with gravity** simulates each fur guide as a hanging strand that collides with the
  surface, then grooms the coat to where the strands come to rest. The Weight slider runs from
  keeping the current groom (0) to letting long fur hang freely (1). One undo step.
- **Cloth Filter → Fabric** sets stretch and bend resistance from the Tessera garment presets:
  Silk, Cotton, Denim, Leather and Cape.
- **Tools → Drape garment…** runs the full cloth simulation on a real garment: the active piece
  (any imported shirt, skirt, cape or plane) falls under gravity onto the other visible pieces,
  or the ones you tick, as bodies. Choose a fabric preset or your own stretch and bend
  stiffness, quality, gravity direction, contact thickness and friction, a number of frames or
  "until settled", pins (masked vertices, everything above a height, or a face group), wind and
  optional self-collision; **Single piece** simulates the garment alone with gravity and pins.
  It runs in the background with progress, Stop and a live preview; **Apply** keeps the shape
  as one undo step, Cancel leaves the piece as it was. Garments over 60,000 vertices are
  simulated on a decimated proxy whose motion is carried back to every vertex. Only vertices
  collide with the bodies, so keep the thickness at least a third of the garment's edge length
  (the default does this).
- **Tools → Physics & animation…** turns the solvers into animation. Set the scene's
  environment (gravity on or off with strength and direction; wind direction, speed, gusts,
  turbulence and a seed so the same settings always give the same motion, with an optional wind
  zone; air drag; a floor), the frame rate (24, 30 or 60) and the frame range, and give each piece
  a role: **Cloth** (a fabric preset and pins from the mask, a height or a face group, for a
  towel pinned along a clothesline), **Hair / fur** (the piece's fur guides become strands whose
  roots ride the surface; the rest of the coat follows its guides as it does when you comb),
  **Collider** (the default) or **None**. **Bake** simulates the range in the background (Stop
  keeps the frames done), then the play bar at the bottom of the viewport plays it at the scene's
  frame rate: play/pause, step, first/last, stop (back to the rest pose), loop, the current frame,
  the range, and a scrub track showing what is baked. Playback only changes what the viewport
  draws, never the pieces, so it makes no undo steps and saves nothing posed; **Apply frame** keeps
  the shown frame as the new shape in one undo step. Editing a simulated piece or a setting marks
  the bake out of date until you bake again. The settings are saved in the project (`PHYS`),
  and so is the bake (`PBAK`, compact: 16 bits per axis per point a frame for cloth, one heading
  per fur guide a frame, then LZ4), so a reopened project plays straight away. A bake saved
  after edits, or that no longer matches its pieces, opens as out of date.

## Blender: send scenes with physics, open .blend files

- **File → Export type → Blender (Tessera) .glb**, or any glTF/GLB export with **Include
  physics & animation** ticked (on by default), writes standard glTF 2.0 that also carries the
  physics: baked cloth as one morph target per frame and a STEP animation "Meadow physics",
  which Blender's own glTF importer turns into shape keys and an action (the cloth plays in
  plain Blender), plus the `MEADOW_tessera_physics` extension (environment, wind, every piece's
  role and settings, cloth pin weights, fur guides with their baked motion) that the
  **Tessera Projection** add-on (0.7.0 and later, Blender 5.2 LTS and 5.3) reads to set the
  simulation up again, so you can keep going in Blender. The Blender type writes quantized
  meshes instead of meshopt ones, since some Blender builds (the `bpy` package) have no meshopt
  decoder. Very large bakes are written every Nth
  frame to stay under about 256 MB. The format is in
  [docs/formats/meadow-tessera-gltf.md](docs/formats/meadow-tessera-gltf.md).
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
- **Writing `.blend` files is not offered**: a `.blend` must match Blender's internal data
  layout for the exact version that opens it, and a file Blender misreads can crash it or lose
  data. Use the Blender (Tessera) `.glb` export above, which Blender imports reliably.

## Build it yourself

```sh
# Desktop (any OS): the same as OxyBrush
cargo run --release -p oxy-app

# Android: Rust 1.99.1, the NDK, cargo-ndk, Java 17 and Gradle 8.9+
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk
cargo ndk -t arm64-v8a -t x86_64 -P 26 -o android/app/src/main/jniLibs build --release -p meadow-android
gradle -p android assembleRelease        # android/app/build/outputs/apk/release/app-release.apk
```

The Android app is a NativeActivity with no Java code: `crates/meadow-android` exports `android_main`, which starts the
same app as the desktop build (`oxy_app::android_run`). On Android the system file dialogs are replaced by an in-app
Open/Save window (`crates/oxy-app/src/dialogs.rs`), and the app redraws into a fresh surface each time it comes back on
screen.

The `.github/workflows/android.yml` workflow builds the APK on every push. To sign it with a fixed key (so new versions
install over old ones), add the repository secrets `MEADOW_KEYSTORE_B64` (the keystore, base64) and
`MEADOW_KEYSTORE_PASSWORD`; without them it's signed with a debug key.

## Credits and license

Meadow Sculpt is © 2026 Radical Deepscale LLC (DART Meadow) for its changes, and is built on
[OxyBrush](https://github.com/crisprintsstuff/OxyBrush) © 2026 The OxyBrush Contributors. Both are licensed under
either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option. See [NOTICE](NOTICE) for what
was changed. Meadow Sculpt is not made or endorsed by the OxyBrush project. OxyBrush's own README is kept in
[docs/OXYBRUSH_README.md](docs/OXYBRUSH_README.md).
