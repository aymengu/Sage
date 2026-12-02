//! The README's architecture rules, enforced. These fail the build instead of relying on review.

use std::fs;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Names under `[dependencies]` of a crate's Cargo.toml.
fn dependencies(krate: &str) -> Vec<String> {
    let text = fs::read_to_string(root().join("crates").join(krate).join("Cargo.toml")).unwrap();
    let mut on = false;
    let mut names = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            on = line == "[dependencies]";
        } else if on && !line.is_empty() && !line.starts_with('#') {
            if let Some((name, _)) = line.split_once('=') {
                names.push(name.trim().split('.').next().unwrap().to_string());
            }
        }
    }
    names
}

const UI_OR_GPU: &[&str] = &["gpui", "wgpu", "winit", "forge-render", "forge-patch", "forge-app"];

/// Rule 5: `geometry` and `core` never depend on gpui or wgpu (nor on the crates built on them).
#[test]
fn geometry_and_core_stay_headless() {
    for krate in ["geometry", "core"] {
        let deps = dependencies(krate);
        assert!(!deps.is_empty(), "{krate}: no dependencies parsed, the check itself is broken");
        for bad in UI_OR_GPU {
            assert!(!deps.iter().any(|d| d == bad), "forge-{krate} must not depend on {bad}");
        }
    }
}

/// Layering: geometry knows nothing about the document.
#[test]
fn geometry_does_not_know_the_document() {
    assert!(!dependencies("geometry").iter().any(|d| d == "forge-core"));
}

/// Rule 1: `Document` has no public writers; the only door is `Project::execute`.
#[test]
fn the_document_has_no_public_writers() {
    let src = fs::read_to_string(root().join("crates/core/src/document.rs")).unwrap();
    let writers = ["alloc_", "insert_", "remove_", "set_", "_mut"];
    for line in src.lines().map(str::trim).filter(|l| l.starts_with("pub fn ")) {
        let name = line.trim_start_matches("pub fn ").split(['(', '<']).next().unwrap();
        assert!(!writers.iter().any(|w| name.contains(w)), "Document::{name} is public but looks like a writer: make it pub(crate) and add an Op");
    }
}

/// Rule 2 (shape of it): every op returns its inverse, so each `impl Op` must say so in `apply`.
#[test]
fn every_op_returns_its_inverse() {
    let src = fs::read_to_string(root().join("crates/core/src/ops.rs")).unwrap();
    let impls = src.matches("impl Op for ").count();
    let signatures = src.matches("fn apply(&self, doc: &mut Document) -> Result<Box<dyn Op>, OpError>").count();
    // One extra signature: the trait declaration itself.
    assert_eq!(signatures, impls + 1, "an Op impl has an `apply` that does not return its inverse");
}

/// Handoff rule 5, enforced: no secret is ever committed. Scans the tracked text of the repo for
/// the shapes of GitHub tokens and private keys. The patterns are assembled at run time so this
/// file does not match itself.
#[test]
fn no_secrets_in_the_repo() {
    fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if !matches!(name.as_str(), "target" | ".git" | "node_modules") {
                    walk(&path, out);
                }
            } else if name != "Cargo.lock" {
                out.push(path);
            }
        }
    }
    let needles = [
        ["github", "_pat_"].concat(),
        ["ghp", "_"].concat(),
        ["gho", "_"].concat(),
        ["ghs", "_"].concat(),
        ["-----BEGIN ", "PRIVATE KEY"].concat(),
        ["-----BEGIN RSA ", "PRIVATE KEY"].concat(),
        ["AK", "IA"].concat(),
    ];
    let mut files = Vec::new();
    walk(&root(), &mut files);
    assert!(files.len() > 20, "found only {} files: the walk itself is broken", files.len());
    for file in files {
        let Ok(text) = fs::read_to_string(&file) else { continue }; // binary: skipped
        for needle in &needles {
            let at = text.find(needle.as_str()).filter(|i| {
                // `AKIA` / `ghp_` inside a longer word (a name, a hash) is not a key: need a token-like tail.
                let tail: String = text[*i + needle.len()..].chars().take(16).collect();
                tail.len() == 16 && tail.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || needle.starts_with("-----")
            });
            assert!(at.is_none(), "{} looks like it contains a secret ({}...): remove it and revoke it", file.display(), &needle[..needle.len().min(6)]);
        }
    }
}
