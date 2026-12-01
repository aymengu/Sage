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
