//! Save / Open on disk (README What next 0, step iv): the document is written with
//! `Project::save_as` (JSON, whole-or-nothing, `forge_core::LoadError` on a bad file) and read back
//! with `Project::open_file`. Ctrl S saves to the current file (a dialog the first time), Ctrl Shift S
//! always asks, Ctrl O opens, Ctrl N starts a new scene. Unsaved changes are only discarded by
//! asking twice (the first press says so).

use crate::prelude::*;
use super::gpu_view::Pick;
use std::path::{Path, PathBuf};

/// `%APPDATA%\Sage\<name>` on Windows, `~/.config/Sage/<name>` elsewhere (None when no such folder is known).
pub(crate) fn config_file(name: &str) -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("Sage").join(name))
}

/// The Open Recent list the last run kept (empty when there is no file or it is unreadable).
pub(crate) fn load_recent() -> RecentFiles {
    config_file("recent.json").and_then(|p| std::fs::read_to_string(p).ok()).map(|t| RecentFiles::from_json(&t)).unwrap_or_default()
}

/// What the open file dialog was asked for.
#[derive(Clone, Copy)]
pub(crate) enum FileJob {
    Save,
    Open,
}

impl Blender {
    /// Anything not on disk: the document changed since the last save / open, or the working copy holds edits.
    pub(crate) fn unsaved(&self) -> bool {
        self.proj.is_dirty() || (self.exists(self.mesh_slot) && self.ed.is_dirty(&self.proj))
    }

    /// `* name.sage.json - Sage` (a `*` in front while there are unsaved changes; `Untitled` before the first save).
    pub(crate) fn window_title(&self) -> String {
        let name = self.file.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Untitled".into());
        format!("{}{} - Sage", if self.unsaved() { "* " } else { "" }, name)
    }

    /// Make the working copy part of the document so a save writes it (and it is an undo step).
    fn flush_edit(&mut self) {
        self.modal_end(true);
        if self.exists(self.mesh_slot) && self.ed.is_dirty(&self.proj) {
            self.commit_edit("Edit", None);
        }
    }

    /// The first press with unsaved changes only warns; a second one soon after, with nothing changed in between,
    /// goes ahead (`forge_core::DiscardGuard`).
    pub(crate) fn discard_confirmed(&mut self, what: &str) -> bool {
        if !self.unsaved() {
            self.discard.clear();
            return true;
        }
        // The working copy is not in the revision until it is committed: fingerprint it too.
        let mut fp = forge_geometry::fast::Fp::new();
        fp.points(&self.ed.mesh.pos);
        fp.faces(&self.ed.mesh.faces);
        let state = (self.proj.uid(), self.proj.revision() ^ fp.finish().rotate_left(17));
        if self.discard.confirm(what, state, Instant::now()) {
            return true;
        }
        self.say(format!("Unsaved changes: press {what} again within 5 s to discard them"));
        false
    }

    /// Ctrl S (`save_as = false`: keep writing to the current file) and Ctrl Shift S / File > Save As.
    pub(crate) fn save_cmd(&mut self, save_as: bool, cx: &mut App) {
        self.flush_edit();
        match self.file.clone() {
            Some(p) if !save_as => self.write_file(&p),
            cur => {
                if self.file_job.is_some() {
                    return;
                }
                let dir = cur.as_deref().and_then(Path::parent).map(Path::to_path_buf).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
                let mut rx = cx.prompt_for_new_path(&dir, Some("scene.sage.json"));
                self.file_job = Some((FileJob::Save, Box::new(move || match rx.try_recv() {
                    Ok(None) => Pick::Waiting,
                    Ok(Some(Ok(Some(p)))) => Pick::Done(Some(p)),
                    _ => Pick::Done(None),
                })));
            }
        }
    }

    /// Best effort, like the clipboard history: a list that cannot be written is only lost at the next start.
    fn save_recent(&self) {
        let Some(p) = config_file("recent.json") else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, self.recent.to_json()).is_ok() {
            let _ = std::fs::rename(&tmp, p);
        }
    }

    /// A file that was just saved or opened goes to the top of File > Open Recent.
    fn remember_file(&mut self, path: &Path) {
        self.recent.push(path);
        self.save_recent();
    }

    /// File > Open Recent, row `i` (0 = newest): like Open, it warns about unsaved changes first. A file that cannot be read
    /// (moved, deleted) is taken off the list.
    pub(crate) fn open_recent(&mut self, i: usize) {
        let Some(path) = self.recent.get(i).cloned() else { return };
        if self.file_job.is_some() || !self.discard_confirmed("Open Recent") {
            return;
        }
        if !self.open_path(&path) {
            self.recent.remove(&path);
            self.save_recent();
        }
    }

    fn write_file(&mut self, path: &Path) {
        match self.proj.save_as(path) {
            Ok(()) => {
                self.discard.clear();
                self.file = Some(path.to_path_buf());
                self.remember_file(path);
                self.say(format!("Saved {}", path.display()));
            }
            Err(e) => self.say(format!("Save failed: {e}")),
        }
    }

    pub(crate) fn open_cmd(&mut self, cx: &mut App) {
        if self.file_job.is_some() || !self.discard_confirmed("Open") {
            return;
        }
        let mut rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Open a Sage scene".into()) });
        self.file_job = Some((FileJob::Open, Box::new(move || match rx.try_recv() {
            Ok(None) => Pick::Waiting,
            Ok(Some(Ok(Some(paths)))) => Pick::Done(paths.into_iter().next()),
            _ => Pick::Done(None),
        })));
    }

    pub(crate) fn new_cmd(&mut self) {
        if self.discard_confirmed("New") {
            self.reset_scene();
            self.say("Scene reset");
        }
    }

    /// Collect the dialog's answer; true while it is still open (keeps the frame loop running).
    pub(crate) fn poll_file(&mut self) -> bool {
        let Some((job, poll)) = self.file_job.as_mut() else { return false };
        let job = *job;
        match poll() {
            Pick::Waiting => true,
            Pick::Done(path) => {
                self.file_job = None;
                if let Some(p) = path {
                    match job {
                        FileJob::Save => self.write_file(&p),
                        FileJob::Open => {
                            self.open_path(&p);
                        }
                    }
                }
                false
            }
        }
    }

    /// Returns whether the file was opened (on a failure nothing was changed).
    fn open_path(&mut self, path: &Path) -> bool {
        match Project::open_file(path) {
            Ok(proj) => {
                self.adopt_project(proj, Some(path.to_path_buf()));
                self.remember_file(path);
                self.say(format!("Opened {}", path.display()));
                true
            }
            Err(e) => {
                self.say(format!("Open failed: {e}"));
                false
            }
        }
    }

    /// Make `proj` the scene. The slots keep their meaning: 0 = the first camera, 1 = the first mesh
    /// (the active one), 2 = the first light, then every other object in id order; a kind the file
    /// lacks gets an id that no object has (an empty slot, as after a delete).
    fn adopt_project(&mut self, mut proj: Project, file: Option<PathBuf>) {
        let ids: Vec<ObjectId> = proj.doc().objects().map(|(id, _)| id).collect();
        let first = |proj: &Project, want: fn(&ObjectKind) -> bool| ids.iter().copied().find(|id| proj.doc().object(*id).is_some_and(|o| want(&o.kind)));
        let cam = first(&proj, |k| matches!(k, ObjectKind::Camera(_)));
        let mesh = first(&proj, |k| matches!(k, ObjectKind::Mesh(_)));
        let light = first(&proj, |k| matches!(k, ObjectKind::Light(_)));
        let [cam, mesh, light] = [cam, mesh, light].map(|o| o.unwrap_or_else(|| proj.new_object_id()));
        let mut objs = vec![cam, mesh, light];
        let rest: Vec<ObjectId> = ids.into_iter().filter(|id| !objs.contains(id)).collect();
        objs.extend(rest);
        let ed = EditSession::open(&proj, mesh).unwrap_or_else(|_| EditSession::detached(EditMesh::from_mesh(&super::scene::cube_mesh())));
        self.tl.clear();
        (self.proj, self.ed, self.objs) = (proj, ed, objs);
        self.mesh_slot = SLOT_CUBE;
        self.sel = self.exists(SLOT_CUBE).then_some(SLOT_CUBE);
        self.edit = false;
        self.sculpt = false;
        self.modal = None;
        self.rename = None;
        self.collapsed.clear();
        self.out_scroll = 0;
        self.ann.clear();
        self.meas.clear();
        self.frame = 1;
        self.playing = 0;
        self.discard.clear();
        self.forget_scene_state();
        self.file = file;
    }
}
