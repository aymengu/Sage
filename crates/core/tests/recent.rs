//! The Open Recent list (README What next 0, last step): order, repeats, the cap and a damaged file.

use forge_core::{RECENT_MAX, RecentFiles};
use std::path::{Path, PathBuf};

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

#[test]
fn newest_first_and_a_repeat_moves_to_the_front() {
    let mut r = RecentFiles::new();
    assert!(r.is_empty());
    r.push(Path::new("a.sage.json"));
    r.push(Path::new("b.sage.json"));
    r.push(Path::new("c.sage.json"));
    assert_eq!(r.paths(), [p("c.sage.json"), p("b.sage.json"), p("a.sage.json")]);
    r.push(Path::new("a.sage.json"));
    assert_eq!(r.paths(), [p("a.sage.json"), p("c.sage.json"), p("b.sage.json")], "one entry per path, moved to the front");
    assert_eq!(r.len(), 3);
    assert_eq!(r.get(1), Some(&p("c.sage.json")));
    assert_eq!(r.get(3), None);
}

#[test]
fn the_oldest_fall_off_past_the_cap() {
    let mut r = RecentFiles::new();
    for i in 0..RECENT_MAX + 5 {
        r.push(Path::new(&format!("f{i}.sage.json")));
    }
    assert_eq!(r.len(), RECENT_MAX);
    assert_eq!(r.get(0), Some(&p(&format!("f{}.sage.json", RECENT_MAX + 4))));
    assert_eq!(r.get(RECENT_MAX - 1), Some(&p("f5.sage.json")));
}

#[test]
fn remove_forgets_one_path_and_says_whether_it_was_there() {
    let mut r = RecentFiles::new();
    r.push(Path::new("a"));
    r.push(Path::new("b"));
    assert!(r.remove(Path::new("a")));
    assert!(!r.remove(Path::new("a")));
    assert!(!r.remove(Path::new("never")));
    assert_eq!(r.paths(), [p("b")]);
}

#[test]
fn json_round_trip_keeps_the_order() {
    let mut r = RecentFiles::new();
    r.push(Path::new("/home/me/one.sage.json"));
    r.push(Path::new("C:\\Users\\me\\two.sage.json"));
    assert_eq!(RecentFiles::from_json(&r.to_json()), r);
    assert_eq!(RecentFiles::from_json(&RecentFiles::new().to_json()), RecentFiles::new());
}

#[test]
fn a_damaged_file_gives_a_usable_list_and_never_panics() {
    for bad in ["", "not json", "{}", "42", "null", "{\"a\": 1}", "[1, 2, null, {}]", "[\"a\""] {
        assert!(RecentFiles::from_json(bad).is_empty(), "{bad:?}");
    }
    // Good entries survive next to bad ones; empty strings and repeats are dropped; the first of a repeat stays.
    let r = RecentFiles::from_json(r#"["a", 7, "", "b", "a", null, "c"]"#);
    assert_eq!(r.paths(), [p("a"), p("b"), p("c")]);
    // A file with too many entries is cut to the cap (newest = first).
    let many: Vec<String> = (0..50).map(|i| format!("f{i}")).collect();
    let r = RecentFiles::from_json(&serde_json::to_string(&many).unwrap());
    assert_eq!(r.len(), RECENT_MAX);
    assert_eq!(r.get(0), Some(&p("f0")));
}
