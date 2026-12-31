# Meadow Sculpt ⇄ Blender (Tessera Projection): physics in glTF

Status: version 1, implemented in Meadow Sculpt (`crates/oxy-io/src/tessera.rs`, app side in
`crates/oxy-app/src/physics_interop.rs`) and in Tessera Projection 0.7.0 (`arc_flow/meadow_io.py`,
`arc_flow/core/meadow_gltf.py`). This file is the reference: where the two disagree, this file
wins and the other side adapts.

## Changes from the draft contract (read first)

These differ from the draft both sides started from; all match what Tessera 0.7.0 already does
unless marked **Tessera: adapt**.

1. **Samples include the first frame.** Baked samples are at `frame_start + k·frame_step`,
   k = 0, 1, … up to `frame_end`; sample 0 is the rest pose (zero morph deltas, `baked_points`
   equal to `rest_points`). `frame_end` is the frame of the last sample. (Same as Tessera's
   `baked_frames()`.)
2. **`pins.above_height` is a fraction**, 0..1 of the piece's extent along "up" (minus gravity),
   not a height in metres: everything at or above `lo + above_height·(hi − lo)` is pinned
   (Meadow's rule; Tessera's `pins_above()` already does this).
3. **Extra fields**, all optional for readers: `units` ("meter"), `up` ("+Y"), per piece
   `name`; cloth `shear`, `density`, `damping`, `drag`, `lift`, `morph_targets` (count);
   hair `solver` (the strand-solver values Meadow derives from the role, see below) and
   `guides.baked_frames` (sample count).
4. **Wind `on`** (bool) is written; a reader without it should treat wind as on.
5. **Pin weights are also a mesh attribute**: the same accessor is the primitive attribute
   `_MEADOW_PIN_WEIGHT` (glTF allows application-specific attribute names starting with `_`).
6. **Meadow writes real fabric values** for `stretch`, `bend`, `friction` (the preset's), and
   `thickness` 0 means "pick from the piece's size". Readers: 0 or missing = use the preset.
7. **Hair baked motion is straight guide polylines.** Meadow keeps a baked fur frame as one
   tangent-space heading per simulated guide (that is what its renderer and its `.oxb` bake
   store), so its `baked_points` are each guide as a straight line from its root along that
   heading, `points_per_guide` (8) points. Tessera's curved strands survive a round trip through
   Meadow only as their root-to-tip direction. **Tessera: nothing to change**, but don't expect
   curl back.
8. **Meadow re-grooms imported hair**: Meadow's fur is a generated coat with guides, not free
   curves. Importing a hair piece grows a coat on it (when it has none) with the guides' mean
   length, combed so each Meadow guide follows the nearest file guide; the bake becomes headings
   the same way. Imported curve shapes beyond direction are not kept.

## Container

A standard glTF 2.0 binary (`.glb`, or a self-contained `.gltf`). It loads in any glTF viewer
and in Blender's stock importer without the add-on.

1. **Meshes.** One node and mesh per Meadow piece (hidden faces left out), in its rest pose, Y-up,
   metres, node name = piece name. Meadow's compression setting applies to the meshes: none,
   `KHR_mesh_quantization` (then the node has a translation and uniform scale) or
   `EXT_meshopt_compression`.
2. **Cloth bakes.** A baked cloth piece's mesh has one morph target per sample (POSITION deltas
   from the rest pose, node space; no NORMAL), named `Frame <n>` in `extras.targetNames`.
   The default weights are 0, except 1 on the frame the play bar shows, so a viewer that doesn't
   play animations shows that pose. One animation, **"Meadow physics"**, has a channel per cloth
   node on `weights`, with STEP interpolation: keyframe k at time `k·frame_step / fps` has weight 1 on
   target k and 0 elsewhere. Blender's importer makes shape keys and an action (Tessera moves the
   action so time 0 is `frame_start`). A cloth piece's other shape keys (living stroke groups) come
   after its frames (`morph_targets` counts only the frames). Each frame is the whole surface, so
   they are 0 while the frames play, and frame 0 has them at their strengths. A cloth piece with
   too few points to fold is written with the finer mesh it was simulated on.
3. **Large bakes.** If samples × (cloth points + hair points) × 12 bytes would pass 256 MiB,
   every Nth frame is written (`frame_step` = N = ⌈bytes / 256 MiB⌉). A reader holds each
   sample until the next.
   **Fur** is also there for programs without the add-on: a mesh of ribbons named `<piece> fur`, a
   child of its piece, with `extras.meadow_fur` = the piece's node. Baked fur has its own frames
   as morph targets with LINEAR interpolation in the same animation, at a wider step to stay under
   64 MiB. Readers that grow the hair from the extension should leave that node out.
4. **Extension.** `MEADOW_tessera_physics`, at the document root (`extensions`), listed in
   `extensionsUsed`, never in `extensionsRequired`. Its own accessors (`pin_weights`,
   `rest_points`, `root_face`, `root_bary`, `baked_points`) are always plain, uncompressed
   buffer data in buffer 0 (no meshopt, Draco or sparse), even when the meshes are compressed.

```json
{
  "version": 1,
  "generator": "Meadow Sculpt 6.0.0",
  "units": "meter", "up": "+Y",
  "fps": 30, "frame_start": 1, "frame_end": 90, "frame_step": 1,
  "environment": {
    "gravity": [0, -9.81, 0], "gravity_on": true, "air_drag": 0.05,
    "wind": { "on": true, "direction": [0.15, 0.05, 1.0], "speed": 3.5, "gust": 0.7,
              "gust_rate": 0.6, "turbulence": 0.35, "swirl_size": 0.4, "seed": 3,
              "zone": null },
    "floor": { "on": true, "height": 0.0 },
    "quality": "balanced", "substeps": 2
  },
  "pieces": [
    { "node": 3, "name": "Towel", "role": "cloth",
      "cloth": { "preset": "denim", "stretch": 80000, "bend": 180, "shear": 35000,
                 "density": 0.42, "damping": 0.24, "friction": 0.35, "drag": 0.9, "lift": 0.22,
                 "thickness": 0.0, "self_collision": false,
                 "pins": { "mask": false, "above_height": 0.985, "face_group": null },
                 "pin_weights": 12, "baked_morph_targets": true, "morph_targets": 90 } },
    { "node": 0, "name": "Furry ball", "role": "hair",
      "hair": { "stiffness": 0.12, "damping": 0.08, "wind_response": 1.0, "collisions": true,
                "solver": { "damping": 0.96, "rest_shape": 0.0076, "rest_shape_root": 1.0,
                            "rest_shape_tip": 0.15, "bend_compliance": 0.0090,
                            "collision_radius": 0.0066, "wind_drag": 0.8, "air_drag": 0.05,
                            "substeps": 2 },
                "guides": { "count": 812, "points_per_guide": 8, "baked_frames": 90,
                            "rest_points": 20, "root_face": 21, "root_bary": 22,
                            "baked_points": 23 } } },
    { "node": 1, "name": "Post left", "role": "collider" }
  ]
}
```

### Fields

* `fps`: the scene rate. Meadow only uses 24, 30 or 60 and snaps others to the nearest.
* `environment.gravity`: acceleration vector (direction × strength, m/s²), used when
  `gravity_on`. `air_drag`: fraction of velocity lost per second. `wind.turbulence`: swirl
  strength as a fraction of `speed`; `swirl_size`: swirl size in metres; `gust` 0 (steady) to 1;
  `gust_rate` gusts per second; `zone`: `null` or `{center, radius, inner}` (wind fades from
  full strength inside `inner·radius` to nothing at `radius`). `quality`: `"fast"`,
  `"balanced"` or `"high"` (readers may also accept 0/1/2). `substeps`: 1..16 per frame.
* `pieces[].node`: the node index. `role`: `"cloth"`, `"hair"`, `"collider"` or `"none"`.
  Meadow writes a row for every exported piece; pieces without a row are colliders.
* `cloth.preset`: lowercase `silk`, `cotton`, `denim`, `leather`, `cape` (or `custom`, read as
  cotton by Meadow). `pins`: Meadow's three pin rules (the mask, `above_height` fraction, a face
  group); `pin_weights` (accessor, FLOAT SCALAR, one per vertex of the mesh, primitives' vertices
  in order) is their result and is what a reader should use. Meadow reads pin weights back into
  the piece's mask.
* `hair.guides`: `rest_points` (FLOAT VEC3, `count × points_per_guide`, root first) and
  `baked_points` (FLOAT VEC3, `samples × count × points_per_guide`, or `null`) are in the
  **node's local space** (the same space as the mesh's POSITION; with quantized meshes that is
  the quantization grid the node's transform scales back). `root_face` (UNSIGNED_INT SCALAR):
  each guide's root triangle among the mesh's triangles (primitives in order, index / 3;
  4294967295 if the root is on a hidden face). `root_bary` (FLOAT VEC2): (b1, b2), the weights
  of the triangle's 2nd and 3rd corners; b0 = 1 − b1 − b2.
* `hair.solver`: what Meadow's strand solver runs with for this role (velocity kept per step
  `damping`, `rest_shape` pull toward the groom per substep with `rest_shape_root`/`_tip`,
  `bend_compliance`, `collision_radius` in metres, `wind_drag`, `air_drag`, `substeps`). The
  names follow Tessera's hair settings.

## Readers

* Meadow (`oxy_io::import_gltf_with_physics`): reads the extension, maps morph targets and pin
  weights through its importer's vertex welding to the imported pieces, turns node-space points
  into scene space, expands `frame_step` samples to every frame (held), and drops sample 0. The
  app restores roles and settings (one undo step), grows and combs fur on hair pieces, puts pin
  weights in the mask, and installs the bake on the timeline. A newer `version` is ignored.
* Tessera: see its `meadow_io.py`. It simulates one hair groom at a time (extra hair pieces still
  import), resamples Blender hair to a fixed points-per-guide count on export, and leaves a baked
  cloth mesh's other shape keys out.

## Not covered

Skinned/armature animation, materials beyond what Meadow's glTF export already writes,
collider thickness, per-guide stiffness maps, and Blender's own cloth/hair modifiers (Tessera's
solvers are the target).
