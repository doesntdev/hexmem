//! Agent assets are part of each executable; installation never fetches instructions.
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

macro_rules! assets {
    ($($name:literal),+ $(,)?) => {
        &[$(($name, include_bytes!(concat!("../../agents/project/",$name)) as &[u8])),+]
    };
}

pub(super) fn files() -> &'static [(&'static str, &'static [u8])] {
    assets!(
        "AGENTS.md",
        ".agents/skills/hexmem-recall/SKILL.md",
        ".agents/skills/hexmem-recall/references/lookups.md",
        ".agents/skills/hexmem-remember/SKILL.md",
        ".agents/skills/hexmem-remember/references/changes.md",
    )
}

pub(super) fn digests() -> BTreeMap<&'static str, String> {
    files()
        .iter()
        .map(|&(path, bytes)| (path, format!("{:x}", Sha256::digest(bytes))))
        .collect()
}
