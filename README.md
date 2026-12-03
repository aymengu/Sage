# Sage

## Handoff: read this first, update it last

This section is the project's memory. Whoever picks the work up reads it instead of being briefed, and **whoever finishes a piece of work updates it in the same PR**.

### Rules for whoever works on this next (person or AI)
1. Read this section before touching code, then work from "What next" unless told otherwise.
2. Before you finish, update this section in the same PR: one progress-log line, "Where things stand" only if behaviour changed, remove finished items from "What next" (add what you discovered), record new known gaps.
3. **Keep it minimal.** The whole Handoff should stay readable in a few minutes (aim: under about 150 lines / 20 KB). When you update it:
   - A log line is one or two sentences: what changed and what was not run. No test counts, no PR-body detail. Keep the newest 10 lines; fold older ones into "Earlier work".
   - Describe a feature once, in "Where things stand", with what a newcomer needs (key / entry point, one gotcha). Do not list what the code or its tests already show.
   - A known gap is one line. Delete it once someone has checked it.
   - Rewrite or delete outdated text instead of adding beside it. Never paste whole PR descriptions.
4. If you changed how to build or test, update "Build and test notes".
5. State plainly what you could not test (for example "app not run"). Never claim a visual result you did not see.
6. **Never write secrets** (GitHub tokens, keys) into the repo, commits, PR text or this file. If someone pastes a token into a chat, use it only for the task and tell them to revoke it.
7. The architecture rules below are enforced by `crates/core/tests/architecture.rs`: never weaken those tests to get green; change the rule here and the test together, deliberately.

### Where things stand (2026-12-03)
**Almost nothing in the app has been seen on screen by an AI session** (no GPU, no display; see Known gaps). Geometry / core logic is headless-tested; app code is compile-checked (`scripts/check-app.sh`).

- **App:** gpui, Windows is the only supported platform. Editable mesh (the default object is a **quad sphere**, #101: `forge_geometry::quad_sphere(1.0, 1)` = cube + one linear subdivision + every point on the radius-1 sphere, 26 points / 24 quads, named "Sphere"; the code still calls the slot `SLOT_CUBE`), GPU solid view for imported OBJ models, **Shift+P** GPU patch surface (`sage-patch`: exact Catmull-Clark limit surface as bicubic patches, adaptive LOD, Hi-Z culling, semi-sharp creases validated against Blender 5.4). Properties > Scene has a Patches section (on/off, Fast Edit Preview, detail, LOD tint); stats show `Polygons` (cage, drawn, theoretical full detail).
- **UI (#90):** laid out in units, painted `Blender.ui` times larger (default 1.3, **Ctrl Alt + / - / 0**); window opens maximized; toolbar column and header buttons show names; `Dl::tip` hover tooltips. Everything that did nothing was removed (fake boxes, no-op tools / brushes, unused render settings). `Cmd::TestWorld` stays without a button (`#[allow(dead_code)]`).
- **Select modes (Edit Mode):** **1 / 2 / 3** vertex / edge / face (`forge_geometry::Selection`, holds all three; modeling ops take it through `Picked`). Click selects on release; drag = box select (`Selection::box_select`, X-ray, camera-facing only); Shift adds / removes. **Click radius (#100):** vertex 20, edge 16 UI units (`PICK_VERT_RADIUS` / `PICK_EDGE_RADIUS`, `consts.rs`), nearest wins. Also: **Shift L** edge loop, **Ctrl Shift L** edge ring / face loop (also from picked faces), **Ctrl L** linked, **Ctrl + / -** more / less (all in `select.rs`, hooks in `tools.rs`; Alt+LMB orbits here, so no Alt-click loop select).
- **Overlay occlusion (#95):** in solid / material view `app/occlude.rs` draws faces into a CPU depth buffer and hides edges, vertex dots, face dots and mostly-hidden face tints behind solid faces; picking uses it. X-ray and wireframe show everything. Face normals come from the winding (`forge_geometry::normals::outward_face_normals`); concave faces are tinted as triangles with the dot inside (`polygon2d`, #94).
- **Modeling (`EditMesh`, `crates/geometry/src/edit_ops.rs`; hooks `app/modeling.rs`):** **E** extrude (+ move, one undo step), **I** inset, **Ctrl B** bevel (wheel = segments, round profile), **Ctrl X** dissolve (face mode merges only picked faces), **M** merge at center, **Shift M** merge by distance (fixed 0.0001), **Shift E** crease toggle, **Ctrl E / Ctrl Shift E** crease +/-0.1 (`Crease 0.40` readout).
- **Loop cut = Blender's Ctrl R (#95):** no selection needed; hover cuts the nearest visible quad edge's whole ring in the middle; wheel / Up / Down = cuts (1..32); click starts the slide (loop follows the mouse), click again / Enter confirms; right-click / Esc in the slide keeps it centred, before it cancels. `EditMesh::loop_cut_ring`. Quads only.
- **Edge / Vertex Slide = Blender's (#99, #100):** **G G**, **T**, Edit > Edge Slide; **Shift V** always Vertex Slide. The amount is where the mouse IS along the active vertex's screen slide line (0 at the vertex, +-1 at the ends; the tool jumps to the mouse's place at the start, as Blender does). Yellow guide + white dot, pill `Edge Slide: 0.3193`. One undo step, selection stays, Esc restores. In vertex mode, picked vertices joined by an edge slide as that edge (like edge mode); lone vertices get Vertex Slide. Geometry: `edge_slide_plan` (Blender's two slide vectors per vertex; a selected face shrinks to its middle one way and runs down the walls the other; borders, triangles, n-gons work), `apply_edge_slide`, `vertex_slide`. **#100 feel fixes**, all in headless-tested `forge_geometry::slide_pick`: the vertex / edge the mouse reads is sticky (changes only when another is 12 units and 25 % nearer, so no popping); end-on slide lines (< 24 units) are skipped; separate chains / far-apart edges are turned to slide the same way on screen (`EditMesh::align_slide_chains`, `SlideVert.chain`); Vertex Slide never slides a picked vertex toward another picked one (no swapping). Not done: Even / Flipped / Clamp, typed value, double-arrow cursor, per-chain ranges (all chains share the active vertex's line).
- **Surface Slide (#101):** the slide tool's second constraint. **Alt** (held) flips the constraint between edges and surface, **Tab** flips it and keeps it for the rest of that slide (`Blender.slide_surface`, reset to edges at every start; `slide_alt` follows the Alt key in `on_move` / `on_key` / `on_key_up`). In surface mode every picked point follows the mouse over the surface of the mesh the tool started with: `EditMesh::surface_slide` (`crates/geometry/src/surface_slide.rs`) solves the tangent step from the screen projection and snaps to the nearest spot of the start mesh (`closest_on_surface`), so it works under any camera, over curves and around corners; a surface seen edge-on holds still. Pill reads `Surface Slide`; no guide line yet.
- **Creases:** per-edge on `Mesh` and the edit mesh, in undo snapshots; Blender cage JSON import (File > Import OBJ / JSON, Z-up).
- **Test world (no UI entry):** endless procedural terrain as a sliding 48x48 window (`forge_geometry::endless`, far land = average of the real land per cell), sky + fog, walk / fly (Z Q S D or W A S D, Space, Shift, F; AZERTY safe), gravity / collision (`Walker`), exact patch fit on a worker thread. Stats read trillions (theoretical count).
- **Document / core (`forge-core`):** `Project` (Document + ops + undo) is the only writer; every op returns its inverse; ids are never reused. The app's `Blender.proj` holds camera / cube / light as document objects; `Blender.ed` is an `EditSession` (working mesh + selection that follows undo; `commit` = one undo step through `Project::edit_mesh`); `Blender.tl` is the one `Timeline` (app-state steps + document steps in order; `begin` / `live` / `seal` groups for drags). Transforms, keyframes (position only), visibility, delete / add, parent, role (`EndlessWorld` flag on the cube) are document ops; the pose is evaluated at a frame, so playback never touches history. Object selection stays session state.
- **Headless-only core commands (the app does not call them yet; each one undo step, tests in `crates/core/tests`):** `reparent_keeping_world`, `duplicate_object` / `duplicate_selected`, `join_objects`, `separate_loose_parts`, `apply_transform`, `set_origin_to_geometry`, `delete_selected`, `add_empty` / `group_objects`, `clear_parent` / `ungroup`, `pick_object` / `Mesh::raycast`, `SceneCache`, `scene_bounds` / `objects_in_rect`, `tree` queries (`outliner_order`, `can_parent`), `is_dirty` / `save_as`, `Document::load_json` + `Project::open_file` (checked, atomic). Common refusals: skew (`CannotKeepWorld`), keyed objects, zero scale.
- **Save / Open** are still an in-memory snapshot (`Saved`), nothing is written to disk.
- **Architecture is enforced:** `architecture.rs` fails the build on secrets in the repo, on `geometry` / `core` depending on gpui / wgpu / render / patch / sage, on `geometry` depending on `core`, on a public `Document` writer, or an `Op` without its inverse. CI: headless tests with software Vulkan + `check-app.sh`.

### What next (priority order; remove an item when done)
0. **Move the app onto `forge_core::Project` (0b-app step 6):** turn the three fixed slots (camera / cube / light, `SLOT_*`, `Blender.objs`, `nslots()`) into a real object list. Order: (i) the viewport draws and picks more than one mesh (`SceneCache` + `pick_object` are ready; the GPU path and drawing still read the working copy `ed.mesh`; **the real blocker**, needs the app run), (ii) Add creates any number of meshes (+ Shift+D via `duplicate_*`), (iii) outliner built with `outliner_order` and drag-to-reparent via `reparent_keeping_world`, then give the Test world its own object, delete `Snap`, (iv) Save / Open on disk (`Project::save_file` / `open_file`, dirty flag, file dialog, `LoadError` toast).
1. **Run on a real GPU and Windows:** Suzanne with Shift+P, an imported creased cage, drag feel with Fast Edit Preview on / off (`PATCH_REST`, 24-quad preview), AZERTY keys, frame times, the Test world (temporarily route `Cmd::TestWorld` to a key: fog vs sky at the horizon, popping while walking, boulders walkable?, ms per frame).
2. **Selection comforts left:** loops through three-valent corners, a loop-select click gesture (Alt+LMB is orbit), box-select rectangle fill.
3. **Crease control left:** typed / dragged value, edge colour by crease.
4. **Modeling left:** bevel profile-shape value and creases on bevel rows, slide options (see above; surface slide has no Even / typed value / guide line and snaps to the start mesh's flat faces, not to a smoothed surface), knife, merge at first / last / cursor, general vertex dissolve; loop cut options (Even, Flip, typed number, preview line, triangles / n-gons).
5. Let imported models use the patch surface (today only the editable object, capped by `MAX_EDIT_FACES`).
6. **Look at the UI pass (#90)** once: 1.3 scale, toolbar, header label breakpoint (760), Properties 3x2 tabs, tooltips at edges. Left: UI scale not remembered, drag speeds in units, image / node editors still decorated.
7. Do **not** drop the unused `forge-core` dependency from `crates/app`. Keep the architecture guards green.

### Known gaps and untested (check by hand when the app can be run)
- **Never run on screen (compile-checked + headless only):** everything in the app since #36. Most important to look at: **slide (#99, #100, #101 surface mode: Alt hold, Tab keep, feel on the sphere and around corners, Alt key release without a mouse move)** (G G on a face, on two separate verts / edges far apart, on two neighbouring verts in vertex mode; any popping, wrong direction, intersections; the constants 24 / 12 / 25 % and the pick radii 20 / 16 are guesses), loop cut and occlusion (#95: flicker at silhouettes, gaps at grazing edges, extrude / move normals), concave face tint (#94), UI pass (#90), object transforms / delete / add / world role / undo cut-over (Esc, Ctrl Z over each, Save / Open round trips), crease stepping, select more / less and Ctrl Shift L (key names for `+` / `-` are guesses; the Edit menu is the fallback), box select.
- **Behaviour changes to know:** a click selects on release; extrude + move is one step; Add after Delete makes a NEW object; dragging an object with keyframes changes only its base (keys still decide where it shows); the displayed rotation is `euler_xyz` of the stored quaternion.
- **Limits:** loop select stops at poles / borders; bevel needs closed manifold edges (refuses borders); loop cut and rings only through quads; occluder is rebuilt every frame (cost grows with faces); partially hidden face tints are drawn whole or not at all; `no_secrets_in_the_repo` is a pattern scan of the working tree only (a token committed and deleted stays in history: revoke it); `Timeline` keeps 64 steps while `Project` history is unbounded; project JSON is pretty-printed (swap the codec at release); meshes are pruned from the saved FILE only; the world flag is a role on the cube slot, not its own object.
- **Headless-only core commands** (see above) ignore a parent's own animation (base transforms only); no linked duplicate; `apply_transform` refuses keyed objects.
- **Test world:** far land is coarse (cells widen x1.45 up to ~215 units, hidden by fog); preview vs exact surface can differ by a few units at sharp peaks for about a second after each re-centre; features thinner than ~5 units are smoothed away; held keys can stay "held" if the window loses focus (Esc clears).
- The sky is painted per pixel on the CPU after read-back. Never run on a real GPU or Windows by an AI session (software Vulkan on Linux only).

### Build and test notes
- Needs **Rust 1.88+ (edition 2024)**. Headless tests: `cargo test -p forge-geometry -p sage-patch -p forge-render -p forge-core`. Renderer tests need a Vulkan adapter: on Linux `mesa-vulkan-drivers` and `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json`. Without one, add `-- --skip renderer::` (9 `sage-patch` renderer tests fail on a GL fallback, the same on untouched `main`) and say so in the PR.
- **`./scripts/check-app.sh` is the UI compile check** (`cargo check -p sage`, with the xattr `ENOATTR` workaround applied automatically; never commit a `Cargo.lock` fix for it). Under 5 minutes in a 1 CPU / 3 GB sandbox.
- **No rustup in a sandbox with a domain allow-list:** install Miniforge from GitHub releases, then `conda create -p ~/rs -c conda-forge "rust>=1.88"` (rustc 1.100 worked); `cc` must exist.
- **Sandbox limits:** background processes (`&`, `nohup`) die when the tool call ends, so run cargo in the foreground with `timeout 280` and repeat (it resumes). A UI `cargo check` target is about 4 GB; with under about 10 GB free a release build of `sage` for Xvfb is not possible.
- **Running the app without GPU or screen (Linux, 10 GB+ free):** apt `xvfb xdotool imagemagick mesa-vulkan-drivers libxkbcommon-dev libxkbcommon-x11-dev libfreetype-dev libxcb1-dev libfontconfig-dev fonts-dejavu`, `cargo build --release -p sage`, `Xvfb :99 -screen 0 1600x900x24`, run with `DISPLAY=:99` and the Vulkan ICD above, drive with `xdotool`, capture with `import -window <id> shot.png`. Patch frames take 0.2-0.4 s in software.
- Workflow: one branch per piece of work, a PR, squash-merge to `main`, headless tests green first. After squash-merging a stack of PRs, run `check-app.sh` on `main` before the next step.

### Progress log (newest first; one or two sentences each; keep 10)
- 2026-12-03 #101 default object is a quad sphere (cube + 1 subdivision, exactly round, "Sphere"); Surface Slide: G G, Alt flips edges / surface while held, Tab keeps the switch for that slide (`surface_slide.rs`). Headless tests + `check-app.sh` green, app NOT run.
- 2026-12-03 #100 slide feel + pick radius: separate chains slide the same way on screen, sticky active vertex / edge, end-on lines skipped, Vertex Slide never swaps picked neighbours, vertex mode with joined verts = Edge Slide; click radius vertex 20 / edge 16; README summarised to this size. Headless tests + `check-app.sh` green, app NOT run.
- 2026-12-03 #99 slide like Blender (from the user's screen recording): absolute mouse mapping, yellow guide, face slide, Vertex Slide edge pick; app NOT run.
- 2026-12-03 #98 slide responds to any mouse direction (superseded by #99's mapping); app NOT run.
- 2026-12-03 #97 Vertex Slide (`EditMesh::vertex_slide`, Shift V, vertex mode G G / T); app NOT run.
- 2026-12-03 #96 G G starts Edge Slide in Edit Mode (`input.rs`); app NOT run.
- 2026-12-03 #95 Blender-like Ctrl R, CPU depth-buffer occlusion of the overlay, normals from winding (root cause of the wrong culling / inside-out look after extrude); app NOT run.
- 2026-12-03 #94 concave face tint + face dot (`polygon2d`); app NOT run.
- 2026-12-02 #93 packages renamed `forge-patch` -> `sage-patch`, `forge-app` -> `sage`; `forge-core` / `-geometry` / `-render` keep their names.
- 2026-12-02 #92 build warnings gone, binary is `sage`.

**Earlier work (#17 - #91), one line per area:** exact Catmull-Clark patches, creases validated against Blender (#17-#21); modeling tools extrude / inset / bevel / loop cut (#23) and later segments, dissolve, merge, merge by distance, dissolve faces, crease stepping / readout (#59-#79); endless Test world, fog, sky, walking (#26-#32); select modes, loop / linked / more-less / rings / face loops / box select (#31-#33, #68-#80); architecture foundation: `EditMesh` bridge, `Project::edit_mesh`, `EditSession`, `Timeline` with groups, animation data, CI + `check-app.sh` (#34-#39); the app moved onto one `Project` step by step (#36, 0b-app steps 1-6g, #45-#56: transforms, keys, visibility, delete / add, world role, outliner rows from the document); project-file core half and dirty flag (#48, #71); the headless object commands listed above (#49, #57-#58, #64-#67, #73, #81-#89); no-secrets architecture guard (#66); UI pass (#90) and names on the view buttons (#91).

---

## Architecture

```
crates/
  geometry/  attributes, Mesh, Curves, GeometrySet, EditMesh, Selection   (no UI, no GPU, no document)
  core/      Document, Ops, Project (undo/redo), Timeline, EditSession, eval (headless, tested)
  render/    headless wgpu renderer (Mesh + Camera -> RGBA)
  patch/     sage-patch: GPU-driven patch rendering (culling, adaptive LOD, Hi-Z)
  app/       gpui UI (package and binary `sage`)
```
`crates/app/src`: `main.rs prelude.rs consts.rs theme.rs math.rs clip.rs actions.rs display_list.rs view.rs`, and `app/` with `mod.rs` (state + `Blender`), `scene.rs`, `commands.rs`, `camera.rs`, `tools.rs`, `modeling.rs`, `draw.rs`, `chrome.rs`, `viewport_panel.rs`, `properties.rs`, `timeline.rs`, `editors.rs`, `input.rs`, `render.rs`, `gpu_view.rs`, `occlude.rs`.

`cargo run --release` launches the app (`target/release/sage.exe`). `cargo test -p forge-geometry -p forge-core -p forge-render` runs the headless tests without compiling gpui.

### The rules that keep this from rotting
1. UI never mutates `Document`. Writes are `pub(crate)`; the only door is `Project::execute(op)`.
2. Every op returns its own inverse, so undo / redo is free for every feature.
3. Ids are never reused: undo of delete is exact, saved files stay valid.
4. Renderer / picking read *evaluated* geometry (`eval.rs`), never raw document data.
5. `geometry` and `core` must never depend on gpui or wgpu.

### Migration status
Done: workspace split, `main.rs` split into modules, the cube as a real `Mesh` in a `Project`, headless wgpu renderer, GPU solid in the app (**Shift+G** toggles), OBJ import (File > Import OBJ, view-only, Y-up -> Z-up, fitted to 2 units; Wireframe hides it), `sage-patch` with GPU cull + adaptive LOD (`auto_lmax`, overlay `Patch <quads> LOD L<lmax>`), modeling tools. Open: finish moving object state onto `Project` (What next 0), show the wgpu frame inside a gpui panel (`cargo run -p sage --example wgpu_panel --release`, needs a real GPU), replace `[f32; 3]` math by `glam` together with removing the CPU renderer, let imported models use patches.
