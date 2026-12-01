# Sage

```
crates/
  geometry/  attributes, Mesh, Curves, GeometrySet        (no UI, no GPU, no document)
  core/      Document, Ops, Project (undo/redo), eval     (headless, tested)
  app/       gpui UI (still the original prototype logic, now split into modules)
```

`crates/app/src` layout (mechanical split of the old 3,200-line main.rs, no logic changed):
```
main.rs  prelude.rs  consts.rs  theme.rs  math.rs  clip.rs  actions.rs  display_list.rs  view.rs
app/   mod.rs (state + Blender struct)   scene.rs (undo/save)   commands.rs   camera.rs   tools.rs
       draw.rs   chrome.rs   viewport_panel.rs   properties.rs   timeline.rs   editors.rs   input.rs   render.rs
```

`cargo run --release`             -> launches the app (forge-app is the only binary)
`cargo test -p forge-geometry -p forge-core -p forge-render` -> headless tests, no gpui compile

## The rules that keep this from rotting
1. UI never mutates `Document`. Writes are `pub(crate)`; the only door is `Project::execute(op)`.
2. Every op returns its own inverse -> undo/redo is free for every future feature.
3. Ids are never reused -> undo of delete is exact, saved files stay valid.
4. Renderer/picking read *evaluated* geometry (`eval.rs`), never raw document data.
   The dependency graph / node system plugs in there without touching callers.
5. `geometry` and `core` must never depend on gpui or wgpu.

## Migrating main.rs (each step still compiles and runs)

| Old (main.rs)                                   | Goes to |
|--------------------------------------------------|---------|
| `V3`, `dot/sub/add/mul`, `rotv/rotinv`, `basis`  | delete -> `glam` |
| `c/ca/cf/none`, TABS/BRUSHES/ENGINES... consts   | `app/src/ui/theme.rs`, `ui/consts.rs` |
| `clip_seg/clip_poly`, `Proj`, `draw_*`           | `app/src/viewport/` (dies when wgpu viewport lands) |
| `View` (orbit/zoom/ortho)                        | `app/src/viewport/view.rs` (session state, not document) |
| `Prim/Lbl/Layer/Dl/paint_prims/lbl_div`          | `app/src/ui/display_list.rs` |
| `outliner/props/timeline/image_editor/node_editor/shelf_row` | `app/src/panels/*.rs`, one file each |
| `on_down/on_move/on_up/on_scroll/on_key/do_act/exec(Cmd)`    | `app/src/input/` |
| `Modal` (G/R/S)                                  | `app/src/tools/modal.rs`: `begin_group` -> `SetTransform`* -> `end_group` / `cancel_group` (Esc) |
| `Snap`, `snapshot/apply_snap/push_undo/undo_step/redo_step`  | **delete** -> `Project::undo/redo` |
| `pos/rot/scl/hidden/deleted/sel` arrays          | `Document` objects (`transform`, `visible`, `selection`) |
| `cv: [V3; 8]`                                    | `Mesh` positions (`geometry`) |
| `delete_sel`, `add_obj`                          | `Project::delete_selected`, `add_mesh_object` |
| `save_scene/open_scene`                          | `Document::to_json/from_json` |
| `kf` keyframes                                   | later: animation data in `Document` |
| `sculpt_at`                                      | later: `tools` crate, edits `Mesh::positions_mut` via `SetMesh` |

## Progress
- [x] 1. Workspace: `geometry` + `core` (headless, tested) + `app`
- [x] 2. `main.rs` split into modules (verified: every line of the old file is accounted for)
- [ ] 3. Put a `Project` in `Blender`: transforms / selection / visibility / undo move onto it, delete `Snap`
- [ ] 4. The cube becomes a real `Mesh`
- [x] 5a. `forge-render`: headless wgpu renderer (`Mesh` + `Camera` -> RGBA pixels), tested on software Vulkan
- [ ] 5b. Show the rendered frame inside a gpui panel. Spike written (`cargo run -p forge-app --example wgpu_panel --release`); needs a run on a real GPU to read the timings
- [x] 5c. GPU solid in the app, on by default (**Shift+G** toggles it) (hybrid: `forge-render` draws the cube with the app's exact camera; grid/edges/gizmos stay CPU). Needs a run on a real GPU to confirm it looks right
- [x] OBJ import: `File > Import OBJ...` (native picker) shows a view-only model next to the cube via the GPU solid (Y-up -> Z-up, fitted to 2 units, on the ground). `File > Clear Imported` removes it. Wireframe mode hides it; the cube is still the only editable object
- [ ] `glam` replaces `[f32; 3]` math, done together with 5 (the CPU renderer it lives in gets deleted)

**Platform: Windows only** (DirectX 12 through wgpu). Linux and macOS are not supported or tested.
- [x] Modeling tools (Edit Mode): **E** extrude (then moves along the face normal when it lines up with an axis; Esc takes it back), **I** inset, **Ctrl B** bevel (flat chamfer), **Ctrl R** loop cut (wheel / Up / Down for more cuts). Also in the Edit menu. The topology work is `forge_geometry::EditMesh` (headless, tested for closed, consistently wound output on random selections); creases follow the edges that survive. Selection is by vertex: faces and edges are the ones whose corners are all selected. Not yet: bevel segments / rounded profiles, edge slide, face and edge select modes.
- [ ] 6. `forge-patch`: GPU-driven patch rendering ported from infinimesh (culling, adaptive LOD, Hi-Z). Step 6a (done): quad cage from any mesh via Catmull-Clark, shader buffer layout, shaders validated with naga. Step 6b (done): wgpu 30 pipeline (`PatchRenderer`: GPU cull + adaptive LOD, indirect draws per tile level, Hi-Z, quad-budget controller), rendered offscreen and tested headless (`cargo run -p forge-patch --example render_check` writes a PPM). Step 6c (done, needs a run on a real GPU): **Shift+P** shows the cube as GPU patch surface (the edit cage's quads become smooth patches, culled and subdivided per frame by `forge-patch`), same camera as the GPU solid, overlay shows `Patch <quads> LOD`. Perspective only, no X-ray, and an imported OBJ uses the normal GPU solid instead. Step 7a (done): the deepest level (`lmax`) is automatic in the app (`PatchParams::auto_lmax`, infinimesh's `auto_subdiv`), so zooming in keeps adding detail up to level 24; the overlay shows `L<lmax>`.
