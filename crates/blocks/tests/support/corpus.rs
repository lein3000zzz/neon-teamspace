//! The markdown round-trip corpus in `tests/corpus`: plain markdown files and the manifest
//! that lists them, which another project can copy as they are.

#![allow(dead_code, reason = "each test binary uses a part of it")]

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// `tests/corpus/manifest.json`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The markdown dialect the files are written in.
    pub dialect: u32,
    pub cases: Vec<Case>,
}

/// One case: markdown in the dialect's own form, which reads and writes back exactly, and,
/// when given, other markdown that reads as the same and so writes as it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub name: String,
    pub markdown: String,
    #[serde(default)]
    pub input: Option<String>,
    pub about: String,
}

pub fn directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
}

pub fn manifest() -> Manifest {
    let path = directory().join("manifest.json");
    let json = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_slice(&json).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A file of the corpus, as text.
pub fn read(file: &str) -> String {
    let path = directory().join(file);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}
