//! Animation data in the document: keys are ops (undo, redo, save), and the pose at a frame is an
//! evaluated value that never touches the history.

use forge_core::geometry::glam::Vec3;
use forge_core::geometry::Mesh;
use forge_core::ops::{Batch, RemoveObject, SetKey, SetSelection, SetTransform};
use forge_core::{Animation, Document, EditSession, ObjectId, OpError, Project, Timeline, Transform, evaluate_object_at, evaluate_scene_at};
use std::collections::BTreeMap;

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).abs().max_element() < 1e-5
}

/// A copy of the app's `eval_keys` interpolation (`crates/app/src/app/commands.rs`), so parity is pinned.
fn app_eval(k: &BTreeMap<i32, [f32; 3]>, f: i32) -> Option<[f32; 3]> {
    let (first, last) = (k.iter().next()?, k.iter().next_back()?);
    Some(if f <= *first.0 {
        *first.1
    } else if f >= *last.0 {
        *last.1
    } else {
        match (k.range(..=f).next_back(), k.range(f..).next()) {
            (Some(a), Some(b)) if a.0 != b.0 => {
                let t = (f - *a.0) as f32 / (*b.0 - *a.0) as f32;
                [0, 1, 2].map(|n: usize| a.1[n] + (b.1[n] - a.1[n]) * t)
            }
            (Some(a), _) => *a.1,
            _ => return None,
        }
    })
}

fn scene() -> (Project, ObjectId) {
    let mut p = Project::new();
    let id = p.add_mesh_object("Cube", Mesh::cube(1.0)).unwrap();
    p.clear_history();
    (p, id)
}

fn key(p: &mut Project, id: ObjectId, frame: i32, at: Option<Vec3>) {
    p.execute("Key", SetKey { id, frame, value: at }).unwrap();
}

#[test]
fn sampling_matches_the_prototype_everywhere() {
    let raw: BTreeMap<i32, [f32; 3]> = [(5, [0.0, 0.0, 0.0]), (20, [3.0, -1.5, 6.0]), (21, [3.0, 2.0, 0.0]), (60, [-4.0, 0.0, 1.0])].into();
    let (mut p, id) = scene();
    for (f, a) in &raw {
        key(&mut p, id, *f, Some(Vec3::from(*a)));
    }
    let anim = p.doc().animation(id).unwrap();
    for f in -10..80 {
        let want = Vec3::from(app_eval(&raw, f).unwrap());
        assert!(near(anim.sample_position(f).unwrap(), want), "frame {f}");
    }
    assert!(Animation::default().sample_position(3).is_none(), "no keys: the base position stays");
}

#[test]
fn keys_undo_and_redo_and_an_empty_track_leaves_no_entry() {
    let (mut p, id) = scene();
    key(&mut p, id, 1, Some(v(1.0, 0.0, 0.0)));
    key(&mut p, id, 10, Some(v(2.0, 0.0, 0.0)));
    key(&mut p, id, 10, Some(v(9.0, 0.0, 0.0))); // overwrite
    assert_eq!(p.doc().animation(id).unwrap().sample_position(10), Some(v(9.0, 0.0, 0.0)));
    assert!(p.undo());
    assert_eq!(p.doc().animation(id).unwrap().sample_position(10), Some(v(2.0, 0.0, 0.0)), "undo restores the old key value");
    assert!(p.undo());
    assert!(!p.doc().animation(id).unwrap().has_position_key(10));
    assert!(p.undo());
    assert!(p.doc().animation(id).is_none(), "the last key gone: no empty entry is kept");
    assert!(p.redo() && p.redo() && p.redo());
    assert_eq!(p.doc().animation(id).unwrap().position_keys().count(), 2);
    // Removing a key that is there, and one that is not (a no-op that still undoes cleanly).
    key(&mut p, id, 1, None);
    assert!(!p.doc().animation(id).unwrap().has_position_key(1));
    key(&mut p, id, 77, None);
    assert!(p.undo() && p.undo());
    assert!(p.doc().animation(id).unwrap().has_position_key(1));
}

#[test]
fn a_key_on_a_missing_object_is_refused() {
    let (mut p, _) = scene();
    let ghost = ObjectId(404);
    let rev = p.revision();
    assert_eq!(p.execute("Key", SetKey { id: ghost, frame: 1, value: Some(Vec3::ONE) }), Err(OpError::MissingObject(ghost)));
    assert_eq!(p.revision(), rev);
}

#[test]
fn deleting_an_object_and_undoing_brings_its_keys_back() {
    let (mut p, id) = scene();
    key(&mut p, id, 1, Some(v(1.0, 2.0, 3.0)));
    key(&mut p, id, 9, Some(v(4.0, 5.0, 6.0)));
    let keys = p.doc().animation(id).cloned().unwrap();
    p.execute("Select", SetSelection { ids: vec![id] }).unwrap();
    p.execute("Delete", RemoveObject { id }).unwrap();
    assert!(p.doc().animation(id).is_none(), "no keys of a deleted object are left in the document");
    assert!(p.undo());
    assert_eq!(p.doc().animation(id), Some(&keys));
    assert_eq!(p.doc().selection(), &[id]);
}

#[test]
fn the_pose_is_evaluated_and_playing_never_writes_the_document() {
    let (mut p, id) = scene();
    p.execute("Base", SetTransform { id, transform: Transform::from_translation(v(0.0, 7.0, 0.0)) }).unwrap();
    key(&mut p, id, 1, Some(v(0.0, 0.0, 0.0)));
    key(&mut p, id, 11, Some(v(10.0, 0.0, 0.0)));
    let (rev, depth_before) = (p.revision(), p.undo_label().map(str::to_owned));

    for f in 1..=11 {
        let e = evaluate_object_at(p.doc(), id, f).unwrap();
        let at = e.world.w_axis.truncate();
        assert!(near(at, v((f - 1) as f32, 0.0, 0.0)), "frame {f}: {at:?}");
    }
    assert_eq!(evaluate_scene_at(p.doc(), 6).len(), 1);
    assert_eq!((p.revision(), p.undo_label().map(str::to_owned)), (rev, depth_before), "evaluation changed nothing");
    // The base transform is untouched: it is what a drag edits and what the file keeps.
    assert_eq!(p.doc().object(id).unwrap().transform.translation, v(0.0, 7.0, 0.0));
    // An object with no keys keeps its base position at every frame.
    let other = p.add_mesh_object("Other", Mesh::cube(1.0)).unwrap();
    assert_eq!(evaluate_object_at(p.doc(), other, 50).unwrap().world.w_axis.truncate(), Vec3::ZERO);
}

#[test]
fn a_child_follows_its_animated_parent() {
    use forge_core::ops::AddObject;
    use forge_core::{Object, ObjectKind};
    let (mut p, parent) = scene();
    let child = p.new_object_id();
    let mut o = Object::new("Child", ObjectKind::Empty);
    o.parent = Some(parent);
    o.transform = Transform::from_translation(v(0.0, 1.0, 0.0));
    p.execute("Add", AddObject { id: child, object: o }).unwrap();
    key(&mut p, parent, 1, Some(v(0.0, 0.0, 0.0)));
    key(&mut p, parent, 5, Some(v(8.0, 0.0, 0.0)));
    let at = |f| evaluate_object_at(p.doc(), child, f).unwrap().world.w_axis.truncate();
    assert!(near(at(1), v(0.0, 1.0, 0.0)));
    assert!(near(at(5), v(8.0, 1.0, 0.0)));
}

#[test]
fn keys_round_trip_through_json_and_old_files_still_load() {
    let (mut p, id) = scene();
    key(&mut p, id, 3, Some(v(1.0, 2.0, 3.0)));
    key(&mut p, id, 30, Some(v(-1.0, 0.5, 0.0)));
    let json = p.doc().to_json().unwrap();
    let back = Document::from_json(&json).unwrap();
    assert_eq!(&back, p.doc());
    assert_eq!(back.animation(id).unwrap().position_keys().count(), 2);

    // A file written before animation existed has no "animation" field.
    let mut val: serde_json::Value = serde_json::from_str(&json).unwrap();
    val.as_object_mut().unwrap().remove("animation").unwrap();
    let old = Document::from_json(&val.to_string()).unwrap();
    assert!(old.animation(id).is_none());
    assert_eq!(old.object(id), p.doc().object(id));
}

#[test]
fn a_key_is_one_timeline_step_in_order_with_everything_else() {
    let (mut p, id) = scene();
    let mut ed = EditSession::open(&p, id).unwrap();
    let mut tl: Timeline<()> = Timeline::new(64);
    tl.execute(&mut p, "Key", Box::new(SetKey { id, frame: 1, value: Some(Vec3::X) }), None).unwrap();
    // Key and move together, as "Insert keyframe while moving" would: one step.
    let both: Vec<Box<dyn forge_core::Op>> = vec![
        Box::new(SetKey { id, frame: 8, value: Some(Vec3::Y) }),
        Box::new(SetTransform { id, transform: Transform::from_translation(Vec3::Z) }),
    ];
    tl.execute(&mut p, "Key + move", Box::new(Batch::new(both)), None).unwrap();
    assert_eq!(tl.len(), 2);
    tl.undo(&mut p, &mut ed, || ()).unwrap();
    assert_eq!(p.doc().animation(id).unwrap().position_keys().count(), 1);
    assert_eq!(p.doc().object(id).unwrap().transform.translation, Vec3::ZERO);
    tl.undo(&mut p, &mut ed, || ()).unwrap();
    assert!(p.doc().animation(id).is_none());
}
