# Sage

## Handoff: read this first, update it last

This section is the project's memory. A person or an AI picking the work up reads it instead of being briefed, and **whoever finishes a piece of work updates it in the same PR** (rules at the end of this section).

### Where things stand (2026-12-01)
- **Viewport:** gpui app with an editable cube/mesh, GPU solid view for imported models, and **Shift+P** GPU patch surface (`forge-patch`: exact Catmull-Clark limit surface as bicubic patches, adaptive LOD, Hi-Z culling, semi-sharp creases validated against Blender 5.4).
- **Creases:** per-edge storage on `Mesh` and on the editable object (in undo snapshots); **Shift+E** toggles full sharpness on selected edges; Blender cage JSON can be imported (File > Import OBJ / JSON, Z-up) and carried into the editable object.
- **Modeling (Edit Mode):** **E** extrude, **I** inset, **Ctrl B** bevel (flat chamfer), **Ctrl R** loop cut. Logic is `forge_geometry::EditMesh` (`crates/geometry/src/edit_ops.rs`), UI hooks are `crates/app/src/app/modeling.rs`.
- **Patch panel:** Properties > Scene has a **Patches** section (Patch Surface on/off, Fast Edit Preview, Detail in px, LOD heat tint); View menu has Patch Surface too.
- **Fast edit preview:** while the patch cage changes (dragging in Edit Mode) the viewport draws a cheap approximate surface (24-quad cage, no exact limit fit, tile buffer reused: `PatchRenderer::upload_preview`) and builds the exact surface once the cage has rested 200 ms (`PATCH_REST`). The overlay says `(preview)` meanwhile.
- **Stats:** a `Polygons` line under the GPU line: cage faces, and with patches on, polygons drawn this frame and the surface at full detail (patches x 4^L), written short (`1.5 million`, `3 trillion`, `2 sextillion`) by `forge_patch::short_count`. In the Test world L is at least `WORLD_FULL_LEVEL` (15), so it reads trillions without zooming: that is the *theoretical* count of the analytic surface, not geometry that is drawn (the "drawn" number is real, and `TILE_LEVEL` 9 caps what can be drawn).
- **Test world (header "Test" button, also File > Test World):** an **endless** world you walk in. `forge_geometry::endless` holds the terrain (`world_height(x, y, cell)`: hashed noise in `f64`/`i64`, never repeats; plains with dunes, hills, ridged mountains, terraced mesas, lake basins, canyons, spires, craters; 40 units around the start are kept clear) and a sliding **window**: a closed 4800-quad block (48x48 top grid, one-quad-tall walls, flat bottom; `window_points` / `window_faces`). The lattice is 2.5 units wide for 12 cells around you and then widens x1.45 per cell, so the horizon is about 700 units away (`world_horizon()`); the far rim fades flat but is hidden by fog. **The land is one fixed world, seen at different resolutions:** each window vertex gets `world_height_filtered(x, y, cell)`, the *average of the full-detail land over the vertex's cell* (1 sample near, up to 4x4 for the widest cells; exactly `world_height(x, y, 2.5)` for cells <= 5, so walking is unchanged). A far mountain is therefore a broad shape that is really there and sharpens as you approach, and boulders / spires you leave behind blur into the ground instead of switching off (tests: `what_is_far_away_is_still_there_when_you_arrive`, `near_cells_are_the_exact_land`). `world_height`'s own `cell` argument (smooth feature fades) is no longer used by the window; it flipped ridged mountains to a plateau far away (fixed in #29). **Scenery near you:** knolls, boulder fields (9 units clear at the start), hoodoos (18), spires (28), craters. The window is re-centred by whole cells when you are 20 units from its middle (the app subtracts the shift from your position, so coordinates stay small however far you go). **Keys follow the typed letter, so AZERTY works:** **Z Q S D** move (W A S D also), **Space** jump, **Shift** run, **F** walk/fly (fly: Space/E up, C down), arrows look, middle-drag looks, wheel zooms up to 5000x. It starts at zoom 0.5 (`WORLD_ZOOM_START`); the scene camera and light are neither drawn nor pickable there, and leaving it (undo, open) restores the camera you had before. Gravity, jump and collision are `forge_geometry::Walker` (slope limit 50 degrees, ledges up to 0.48, walls block) against `surface_height`, which evaluates the *same* surface that is drawn (on a regular grid the Catmull-Clark limit surface is the uniform bicubic B-spline of the vertex heights; a patch-crate test checks the exact patch against it). Fly/walk keys work in Object Mode only. The cage wireframe is hidden unless you edit. Undo (Ctrl Z) restores the previous object.
- **Sky and fog (Test world):** `PatchParams::fog` (`[r, g, b, distance]`, shader `u.fog`) fades the surface to the horizon colour, exp-squared, 98% at 85% of the way to the rim (`WORLD_FOG_AT` in `gpu_view.rs`). Empty pixels (alpha 0) are filled on the CPU after the read-back by `forge_patch::fill_sky` (`sky.rs`, headless-tested) with a gradient from the same horizon colour to a deeper blue, so the rim, the sagging window edge (the "horizon pinch") and everything past it melt into the sky.
- **Exact fit off the UI thread:** whenever a quick preview is on screen (any cage size), the exact limit patches that replace it are fitted on a worker thread (`ExactJob` in `gpu_view.rs`, `forge_patch::exact_fit` + `PatchRenderer::upload_exact`) and swapped in when done, so resting after a drag never stalls the UI. Still on the UI thread: the first show of a cage of 500 faces or fewer (`PREVIEW_FIRST_FACES`), and every change with Fast Edit Preview off (by design: exact every frame). In the world the preview cage is moved onto the surface's limit points (`make_cage(.., on_limit)`) so it already lies near the exact surface.
- **Select modes (Edit Mode):** **1 / 2 / 3** (or the Vert / Edge / Face header buttons) pick vertex / edge / face select. `forge_geometry::Selection` (`select.rs`, headless-tested) holds all three, so two opposite faces of a cube stay two faces; the modeling ops take it through the `Picked` trait (plain vertex flags still work). The app keeps it in `pick_sel` + `sel_mode`. Shift-click adds or removes; face mode picks the face under the cursor and tints it, edge mode the nearest edge within 7 px. Switching up (vertex -> edge -> face) keeps only complete pieces. A loop cut from face mode drops to edge mode (Esc goes back). In Edit Mode plain 1 and 3 no longer snap the view (7, Ctrl 1/3/7 and the gizmo still do).
- **Modeling through the document (headless, not used by the app yet):** `Project::edit_mesh(object, label, |edit: &mut EditMesh| ..)` (`crates/core/src/project.rs`) runs any modeling tool (extrude, inset, bevel, loop cut, moving vertices, creases) on a mesh object as **one undo step**: all-or-nothing, a refused or invalid edit leaves document, revision and history untouched, a no-op is not a step, and inside `begin_group` it joins the group. It works through the bridge `EditMesh::from_mesh` / `EditMesh::to_mesh(base)` (`crates/geometry/src/edit_bridge.rs`): positions, faces and creases round-trip exactly; an edit that only moved vertices or changed creases keeps the other attributes of the base mesh (a sculpt mask), one that changed topology drops them. Tests: `crates/core/tests/modeling.rs`. **The app still does not use `forge-core`**: it keeps `cv / cf / cc` plus whole-state `Snap` undo (see \"What next\" 1).
- **Architecture is enforced, not just written down:** `crates/core/tests/architecture.rs` fails the build if `geometry` / `core` depend on gpui, wgpu, winit, `forge-render`, `forge-patch` or `forge-app`, if `geometry` depends on `core`, if `Document` gets a public writer, or if an `Op` impl stops returning its inverse. **CI** (`.github/workflows/ci.yml`): headless tests with software Vulkan, and `scripts/check-app.sh` for the UI crate.
- **Loop and linked select (Edit Mode):** **Shift L** grows the picked edges into their full edge loops (switches to edge mode), **Ctrl L** selects everything connected to the selection (also in the Edit menu). Logic is `Selection::edge_loops` / `Selection::select_linked` in `select.rs` (headless-tested); hooks are `select_loops` / `select_linked` in `crates/app/src/app/tools.rs`. A loop runs through vertices with exactly four edges and four faces and stops at anything else (poles, borders), so on a cube an edge does not grow. Alt+LMB orbits in this app, so Alt-click loop select (Blender) is not used.
- **Undo / redo keep the selection:** the `Snap` also stores `pick_sel` and `sel_mode`, so Ctrl Z returns the selection the undone operation started with (clicking to select is still not an undo step).
- **Save / Open** are an in-memory snapshot only (nothing is written to disk yet).

### Progress log (newest first, one line each: date, PR, what)
- 2026-12-01 #PRNUM architecture foundation: `EditMesh` <-> `Mesh` bridge, `Project::edit_mesh` (any modeling tool as one undo step in the document), architecture-guard tests, CI workflow + `scripts/check-app.sh`; the app is not migrated yet (What next 0)
- 2026-12-01 #33 edge-loop select (Shift L) and select linked (Ctrl L) in `Selection` + Edit menu; undo / redo now restore the edit selection and select mode; 6 new headless tests (77 in geometry)
- 2026-12-01 #32 first on-screen run by an AI (Linux, software Vulkan): Test world starts at zoom 0.5 (before, the horizon was above the view), camera / light hidden there, leaving it restores the old view; fixed a stale uniform-size test
- 2026-12-01 #31 vertex / edge / face select modes (1 / 2 / 3); modeling tools work on the picked edges and faces instead of "all corners selected"
- 2026-12-01 #30 exact patch fit after an edit runs on the worker thread for every cage size (a cube, 384 quads, was about 70 ms on the UI thread); toggling Fast Edit Preview now rebuilds the surface instead of leaving a preview up
- 2026-12-01 #29 Test world: far land is the average of the real land over each cell (`world_height_filtered`), so far mountains are really there when you arrive and left-behind scenery blurs instead of vanishing (window rebuild about 20 ms in release)
- 2026-12-01 #28 Test world: sky + fog at the far edge (hides the horizon pinch), horizon 440 -> 700 units (48x48 window), smooth feature fades (no popping), boulders / hoodoos / more spires near the player, full-detail stat in trillions, recentre every 20 units
- 2026-12-01 #27 endless Test world: streamed sliding window of procedural terrain (many element types), AZERTY keys, gravity / jump / collision (`Walker`), exact patch fit on a worker thread, limit-point preview
- 2026-12-01 #26 Test button: procedural test world (1536-quad island) shown as patch surface, WASD fly keys, 5000x zoom, big cages get the quick preview first
- 2026-12-01 #25 patch edit mode speed-up (quick preview while dragging), Patches section in the side panel, short polygon counts in the stats
- 2026-12-01 #23 modeling tools: extrude, inset, bevel, loop cut (+ random-selection stress test)
- 2026-12-01 #22 import Blender crease JSON from the import dialog
- 2026-12-01 #21 creases on the editable object, Shift+E, creases into the patch cage
- 2026-12-01 #20 mesh crease storage, JSON importer, creases through `Cage::from_mesh`
- 2026-12-01 #19 semi-sharp creases, validated against Blender
- 2026-12-01 #18 limit tangent planes at corners (fixes the Y crease at cube corners)
- 2026-12-01 #17 exact Catmull-Clark limit surface as bicubic patches

### What next (in priority order; remove an item when done, add what you discover)
0. **Move the app onto `forge_core::Project`** (README step 3 / 4 below; the foundation is ready, see "Modeling through the document"). Do it in slices, each compiling and runnable, each deleting the prototype state it replaces:
   - **0a. The editable object becomes a document mesh object.** `cv / cf / cc` leave `Blender`; `edit_mesh()` reads the Project mesh, `put_edit_mesh` becomes `Project::edit_mesh`, so extrude / inset / bevel / loop cut get undo from the Project. Vertex selection (`pick_sel`, `sel_mode`) stays **session state in the app**, not in the document. The G / R / S modal in Edit Mode becomes `begin_group` .. `edit_mesh` .. `end_group` / `cancel_group`. Keep `Snap` only for what is not migrated yet.
   - **0b. Object transforms, visibility, selection, delete, add** (`pos / rot / scl / hidden / deleted / sel`, three fixed slots) become `Document` objects; the Test world becomes a mesh object too. Delete `Snap`, `undo`, `redo`.
   - **0c. Save / Open** become `Document::to_json / from_json` on disk (this is item 6); keyframes (`kf`) wait for animation data in `Document`.
   - Watch for: the GPU patch path reads `cv` today (`gpu_view.rs`); it must read the evaluated mesh (`evaluate_object`, rule 4). `Project::revision()` is the cache key for rebuilds.
1. **Check on a real GPU and Windows** (only software Vulkan on Linux so far): Suzanne with Shift+P, an imported creased cage, **how dragging feels with Fast Edit Preview on vs off** (tune `PATCH_REST` / the 24-quad preview cage), AZERTY keys, frame times. Fix whatever looks wrong.
1a. **Look at the endless Test world on a real GPU** (header Test button; the author saw #27 on a real GPU: the horizon pinched and the stats stayed in millions. After #28 / #32 terrain, sky, walking, turning and flying were seen in software, but not on a GPU). Seen in software: flying high up shows almost only fog colour (decide whether fog should thin with height); the far ground meets the sky in a hard edge on flat land: is the horizon pinch gone (fog + sky), does the fog colour match the sky at the horizon, does anything still pop while walking or running (mid-distance cells, the preview -> exact swap about 1.4 s after each re-centre, the window recentre every 20 units), is the 48x48 window's exact fit (about 1.4 s on the worker) fast enough, are the new boulders / hoodoos walkable (50 degree slope limit, jump over small ones), how many ms per frame. Ideas: colour by height or biome (needs a shader change), water in the lake basins, trees / props, a sun in the sky, a smooth held-key look with the mouse, a third-person marker, replacing the generic `exact_fit` of the regular window by the closed-form bicubic B-spline patches (the exact surface appears instantly, no preview swap), true clipmap rings so far land is anchored to the world instead of the player.
2. **Selection comforts**, remaining after edge-loop select, select linked and selection-through-undo: **face loops** and edge rings (need a direction: from two adjacent faces or an edge), loops that continue through the three-valent corners of a cube like Blender's do, loop select by clicking an edge (Alt+LMB is orbit here, so pick another gesture), box select, select more / less; face picking and the face dots ignore occlusion by other front faces (only back faces are culled). Look at Shift L / Ctrl L in the app first (see Known gaps).
3. **Semi-sharp crease control:** Shift+E only toggles 1.0; add a value (typed or dragged), show it on selected edges.
4. **Bevel segments and rounded profile**, then **edge slide** for loop cuts, then knife / merge / dissolve.
5. **Let imported models use the patch surface** (today Shift+P only works on the editable object, capped by `MAX_EDIT_FACES`).
6. **Real project files:** part of 0c above.
7. **Cleanup:** delete stale remote branches (about 30 merged feature branches). Do **not** drop the unused `forge-core` dependency from `crates/app`: item 0 is what will use it. Keep the architecture guards green; if a rule must change, change `README` and `architecture.rs` together.

### Known gaps and untested
- **CI has never run on GitHub** (written without being able to run Actions; the same commands pass locally except where noted): the first run is the PR that adds it, so expect to fix a package name or a missing system library for gpui. `scripts/check-app.sh` was run locally (its xattr fallback triggered and worked). Renderer tests in CI rely on `mesa-vulkan-drivers` (lavapipe) being installable; locally that package was not available.
- `Project::edit_mesh` is tested headless only and **nothing in the app calls it yet**. It stores the whole mesh per edit (an `Arc`, so cheap: undo returns the same pointer), which is fine per tool step but would be wasteful for every mouse-move of a drag; wrap a drag in `begin_group` .. `end_group`, or add a chunk-delta op later. Topology-changing edits drop non-position attributes (see the bridge); a sculpt mask is lost by extrude until attributes are remapped.
- Loop select and select linked (#33): **compile-checked (`cargo check -p forge-app`) and tested headless only; never run in the app**, so the keys, the toast text and the menu entries were not seen. Edge loops stop at any vertex that is not four-edge / four-face, so a cube edge stays one edge and a loop never follows a border; `edge_loops` ignores the select mode (in vertex mode every edge between selected vertices grows, so four corners of a face grow four loops); face mode refuses with a message. Select linked treats faces that only share a corner as connected, and does not pull in loose vertices. Undo now restores the selection from when the undone step began; because clicks are not undo steps, a selection made after the last operation is lost by undo.
- Never run on a real GPU or on Windows by the AI sessions. #32 ran it on Linux with software Vulkan (see Build and test notes): that shows what is drawn and whether input works, not speed or driver behaviour.
- Select modes (#31): seen working in software (#32): 1 / 2 / 3, header buttons, face tint, shift-click, inset on two faces, edge bevel, face-mode loop cut + Esc. Not tried: opposite faces in the app (tested headless), edge picking in X-ray. The AZERTY number row is handled as `& é "` on the assumption that gpui reports the typed character; with Shift held the key may not arrive, so use the header buttons. Drawing tints every selected face on the CPU, which may be slow with the whole Test world (4800 faces) selected.
- The worker-thread fit for small cages (#30): preview -> exact swap seen on the cube in software (#32); toggling Fast Edit Preview during a preview was not tried. Each rest after an edit starts a new thread; a stale one runs to completion and its result is dropped.
- The edit preview uses the old tangent-plane evaluator, so the surface visibly changes shape when the exact one lands (expected, not a bug). Speed gain is not measured (no GPU here).
- The endless world was compile-checked and tested headless only (terrain: deterministic, finite at 1e9, varied, continuous; window: closed, outward, re-centring keeps the ground; `Walker`: gravity, jump height, walls, ledges, slopes, fly, no tunnelling, stays above the real terrain; patch fit of a window takes about 630 ms in release and matches `surface_height`). **Not run on a GPU or a real keyboard**: the AZERTY mapping assumes gpui reports the typed letter in `keystroke.key` (it does for the keys already used), held keys come from key-down / key-up events (a key held while the window loses focus can stay "held" until pressed again; Esc clears them), and Shift (run) is read from key events, not from a modifier-change event.
- The sky is painted on the CPU after the GPU read-back (fine at the current frame size, but it is per-pixel work); the sky gradient has no sun or clouds. The fog is on in the Test world only.
- Far land: the window is still one cage, so mid and far distances are coarse and small features (boulders, spires) are blurred away at distance by the averaging; building a window takes about 20 ms (release) on the UI thread at each re-centre (move it to the worker if it hitches); mid and far distances are coarse (cells widen x1.45 per step up to about 215 units at the rim, hidden by fog); vertices of the widening part move when the window re-centres, which the smooth fades make small but not zero.
- World preview vs exact: while the preview shows (first fraction of a second after each re-centre) the drawn surface can differ from the walking surface by up to a few units at sharp peaks. The window's far cells are up to 215 units wide and sample a smoothed terrain; the rim is a flat edge, hidden by the fog.
- Terrain features thinner than about 2 cells (5 units) near you are smoothed away by the cage; spires are at least about 8 units across for that reason.
- The "full detail" polygon count is theoretical (patches x 4^deepest level, quads), not what is drawn; it grows as you zoom in.
- `upload_preview` and the panel/stats UI were only compile-checked and unit-tested for the count formatting (`forge-patch` `stats::`); not run on a GPU.
- Bevel needs ordinary closed manifold edges and refuses boundary edges (shows a message).
- Loop cut only runs through quads (stops at triangles / n-gons).
- Extrude cancel (Esc) undoes the extrusion; the other tools restore the mesh from when they started.

### Build and test notes
- Needs **Rust 1.88+ (edition 2024)**. Run tests with `cargo test -p forge-geometry -p forge-patch -p forge-render -p forge-core`. The renderer tests need a Vulkan adapter; on Linux without a GPU install `mesa-vulkan-drivers` and set `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json` (all pass). Only without any adapter add `-- --skip renderer::`, and note that this also skips layout tests that need no GPU.
- **Running the app without a GPU or screen** (Linux, for looking at UI changes; Windows stays the only supported platform): apt `xvfb xdotool imagemagick mesa-vulkan-drivers libxkbcommon-dev libxkbcommon-x11-dev libfreetype-dev libxcb1-dev libfontconfig-dev fonts-dejavu`, `cargo build --release -p forge-app` (with the xattr patch below), start `Xvfb :99 -screen 0 1600x900x24`, run the binary with `DISPLAY=:99` and the `VK_ICD_FILENAMES` above, drive it with `xdotool` and capture with `import -window <id> shot.png`. Patch frames take 0.2-0.4 s in software: wait up to 30 s in the Test world, and input stalls while frames are rendering continuously.
- **`./scripts/check-app.sh` is the UI compile check** and applies the xattr workaround below automatically (the same commands CI runs). `cargo check -p forge-app` is what it wraps. If the `xattr` dependency fails with `ENOATTR not found in libc` (new `libc` on Linux), do **not** commit a fix to `Cargo.lock`; patch a throwaway copy instead: copy `xattr-0.2.3` out of the cargo registry, change `::libc::ENOATTR` to `::libc::ENODATA` in its `src/sys/mod.rs`, and run `cargo check -p forge-app --config 'patch.crates-io.xattr.path="/path/to/copy"'`. Then `git checkout Cargo.lock` before committing.
- **No rustup / no `static.rust-lang.org` in a sandbox** (as in an AI session with a domain allow-list): install Miniforge from GitHub releases and then `conda create -p ~/rs -c conda-forge "rust>=1.88"` (worked with rustc 1.100); `cc` must exist. `apt` may lack `mesa-vulkan-drivers`: then wgpu falls back to a GL adapter and **9 `forge-patch` `renderer::` tests fail** (`textureLoad from depth textures is not supported in GLSL`), the same on untouched `main`; run `cargo test --no-fail-fast ... -- --skip renderer::` and say so in the PR.
- Workflow: one branch per piece of work, a PR, squash-merge to `main`, headless tests passing first.

### Rules for whoever works on this next (person or AI)
1. **Read this section before touching code**, then work from "What next" unless told otherwise.
2. **Before you finish, update this section in the same PR as the code:** add a line to the progress log (date, PR number, what), update "Where things stand" if behaviour changed, tick off or remove finished items in "What next" and add what you learned or what should come next, and record new known gaps. Keep it short; the reader should not need the chat history.
3. If you changed how to build or test, update "Build and test notes".
4. State plainly what you could not test (for example "not run on a GPU"). Never claim a visual result you did not see.
5. **Never write secrets** (GitHub tokens, keys) into the repo, commits, PR text or this file. If someone pastes a token into a chat, use it only for the task and tell them to revoke it.
6. The architecture rules below still apply (UI never mutates `Document`, `geometry` and `core` never depend on gpui or wgpu). They are enforced by `crates/core/tests/architecture.rs`: never weaken those tests to get green; change the rule in the README and the test together, deliberately.

---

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
- [x] Modeling tools (Edit Mode): **E** extrude (then moves along the face normal when it lines up with an axis; Esc takes it back), **I** inset, **Ctrl B** bevel (flat chamfer), **Ctrl R** loop cut (wheel / Up / Down for more cuts). Also in the Edit menu. The topology work is `forge_geometry::EditMesh` (headless, tested for closed, consistently wound output on random selections); creases follow the edges that survive. Vertex, edge and face select modes: 1 / 2 / 3. Not yet: bevel segments / rounded profiles, edge slide.
- [ ] 6. `forge-patch`: GPU-driven patch rendering ported from infinimesh (culling, adaptive LOD, Hi-Z). Step 6a (done): quad cage from any mesh via Catmull-Clark, shader buffer layout, shaders validated with naga. Step 6b (done): wgpu 30 pipeline (`PatchRenderer`: GPU cull + adaptive LOD, indirect draws per tile level, Hi-Z, quad-budget controller), rendered offscreen and tested headless (`cargo run -p forge-patch --example render_check` writes a PPM). Step 6c (done, needs a run on a real GPU): **Shift+P** shows the cube as GPU patch surface (the edit cage's quads become smooth patches, culled and subdivided per frame by `forge-patch`), same camera as the GPU solid, overlay shows `Patch <quads> LOD`. Perspective only, no X-ray, and an imported OBJ uses the normal GPU solid instead. Step 7a (done): the deepest level (`lmax`) is automatic in the app (`PatchParams::auto_lmax`, infinimesh's `auto_subdiv`), so zooming in keeps adding detail up to level 24; the overlay shows `L<lmax>`.
