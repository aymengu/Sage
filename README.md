# forge: workspace skeleton (step 1)

```
crates/
  geometry/  attributes, Mesh, Curves, GeometrySet        (no UI, no GPU, no document)
  core/      Document, Ops, Project (undo/redo), eval     (headless, tested)
  app/       gpui UI; today = your original main.rs, unchanged
```

`cargo test`                      -> builds/tests geometry + core only (fast, headless)
`cargo run -p forge-app --release` -> your UI, exactly as before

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

Suggested order: (1) mechanical file split, no behavior change -> (2) glam -> (3) add
`project: Project` to `Blender`, move transforms/selection/visibility + undo onto it ->
(4) cube becomes a real `Mesh` -> (5) wgpu viewport.
