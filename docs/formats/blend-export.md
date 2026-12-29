# Blender `.blend` export

Meadow Sculpt writes Blender files itself (`crates/oxy-io/src/blend_write.rs`, pure Rust, no
Blender needed): **File > Export type > Blender .blend** in the app, or
`oxybrush-cli convert scene.oxb scene.blend`. Blender **4.2 LTS and later** open them with
File > Open. Verified with Blender 4.2.23 LTS and 5.3.1 (the `bpy` packages from PyPI) by
`scripts/blender_blend_check.py`; the Rust tests check the file structure without Blender.

How it was made, without Blender's source: see [CLEAN_ROOM.md](../CLEAN_ROOM.md) (2026-12-29).

## The file

- Classic header `BLENDER-v402` (64-bit pointers, little endian), uncompressed. The file says
  Blender 4.2 (sub-version 68) wrote it and that Blender 3.6.13 or later may open it. Blender
  4.2 reads it as its own; Blender 5.x reads and upgrades it like any 4.2 file (its materials
  get a Principled BSDF node tree, its legacy action becomes a slotted action). Saving it
  again in Blender writes a normal file of that version.
- Its own small structure catalogue (`DNA1`): only the structures and fields Meadow writes,
  named and typed as in Blender 4.2. Blender maps fields by name and fills the rest with zeros,
  so values that must not be zero are written explicitly (scale, display sizes, render
  resolution and time mapping, tool settings for edit and sculpt mode).
- No window, screen or workspace data: Blender keeps its own interface and prints
  "Library file, loading empty scene" in the console (the scene from the file is used).

## What is written

| Meadow | Blender |
|---|---|
| Scene | Scene "Scene", view layer "ViewLayer", metric units; frame rate and range from Physics & animation (else 24 fps, 1–250); gravity (Z up) |
| Visible piece | Mesh object and mesh, same name (names made unique, cut to 63 bytes). Hidden faces are left out, as in every export |
| Point positions | Meadow is Y up, Blender Z up: (x, y, z) becomes (x, −z, y), as Blender's glTF importer turns them. The object's origin is the centre of the piece's bounds; the mesh is stored relative to it |
| Parent piece | Object parent (the child keeps its place: local transform = parent⁻¹ · world, parent inverse = identity) |
| Groups (`ExportPiece`'s group path, outermost first) | Nested collections with the same names under the scene collection; ungrouped pieces in the scene collection |
| Quads (the diagonals Meadow knows, as in OBJ export) | Quad faces; other triangles stay triangles. A UV seam along a diagonal keeps the two triangles |
| UVs | 2D float corner attribute `UVMap` (the active UV map) |
| Vertex colour | Byte colour point attribute `Color` (sRGB), active and default colour |
| Mask | Float point attribute `.sculpt_mask` (Blender's sculpt mask) |
| Face groups | Integer face attribute `.sculpt_face_set` (group + 1; Blender's face sets) |
| Render material | Material "⟨piece⟩ Material": colour (linear), roughness, metallic |
| Living-stroke layers | Shape keys at their weights ("Basis" first) |

### Physics (app export, when the scene has physics)

The same data as the Tessera glTF route ([meadow-tessera-gltf.md](meadow-tessera-gltf.md)),
in the custom properties (ID properties) the Tessera Projection add-on's Meadow importer
writes:

| Where | Key | Value |
|---|---|---|
| Scene | `meadow_tessera_env` | The extension's `environment` object as JSON text (Y up) |
| Every piece with a role | `meadow_role` | `none`, `collider`, `cloth` or `hair` |
| Every piece with a role | `meadow_piece` | The extension's piece row as JSON text, without accessor fields (`pin_weights`, guide arrays, `node`) |
| Baked cloth piece | `meadow_bake_cloth` | `{"start", "step", "fps"}` |
| Hair curves object | `meadow_role` = `hair`, `meadow_bake` | `{"start", "step", "count", "fps"}` |

- **Baked cloth:** one shape key "Frame N" per exported frame after the first (the first is the
  rest pose, the mesh itself), and an action "⟨piece⟩ Bake" on the shape keys with one
  constant F-curve per key: 1 from its frame until the next exported frame, 0 otherwise, so the
  cloth plays in plain Blender (the same frames the glTF export writes: every `frame_step`th
  when the bake is large).
- **Cloth pins:** vertex group `ClothPins` (Tessera's default pin group) with the pin weights.
- **Fur guides:** a hair curves object "⟨piece⟩ Hair" parented to the piece, with the piece as
  its surface; points `position` (the rest pose, piece-local), `radius` 0.004, `meadow_rest`;
  per strand `meadow_root_face` (the root triangle among the piece's exported triangles, −1
  when not exported) and `meadow_root_bary`; and the baked frames as point attributes
  `meadow_bake_00000`, `meadow_bake_00001`, ... (sample 0 is the rest pose), which the
  Tessera add-on's frame handler plays.

## Limits

- Blender 4.1 and older are not supported (the mesh layout is Blender 4.x's).
- No modifiers, subdivision levels (the active level is written), textures, lights, cameras,
  render settings beyond resolution and frame rate, or interface.
- Tessera's own cloth garment, collider and hair settings (its add-on properties and node
  setups) are not created: the file carries the data as custom properties, and Tessera's
  exporter reads `meadow_role` for colliders and finds the hair, but a cloth piece is exported
  by Tessera as cloth only after it is set up as a garment there (for now, use the `.glb`
  route to set the simulation up in Tessera).
- The command line writes geometry, parents and materials only (no physics: that needs the
  app's simulation state).
- Every array must be under 2 GB (the classic block header's limit), about 170 million points
  per piece.
