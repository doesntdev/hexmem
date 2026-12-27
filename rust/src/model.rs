use serde::{Deserialize, Serialize};
use std::{ops::Range, path::PathBuf};

#[derive(Clone)]
pub struct Config {
    pub(crate) root: PathBuf,
    pub(crate) index: std::sync::Arc<dyn crate::IndexFactory>,
    pub(crate) sql: std::sync::Arc<dyn crate::sql::Provider>,
}
impl Config {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            index: std::sync::Arc::new(crate::VecStoreIndex),
            sql: std::sync::Arc::new(crate::sql::Turso),
        }
    }
    #[must_use]
    pub fn with_sql(mut self, provider: impl crate::sql::Provider + 'static) -> Self {
        self.sql = std::sync::Arc::new(provider);
        self
    }
    #[must_use]
    pub fn with_index(mut self, provider: impl crate::IndexFactory + 'static) -> Self {
        self.index = std::sync::Arc::new(provider);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Address {
    pub scope: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ref {
    pub address: Address,
    pub revision: i64,
}

/// Every revision has one source, addressed by the same immutable reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub source: Ref,
    pub digest: String,
    pub bytes: Range<usize>,
}

/// The caller supplies a stable key for one intent, including across lost replies.
#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub scope: String,
    pub key: String,
    pub statement: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub origin: String,
    pub source: String,
    /// Explicit evidence, never a guessed reason. Half-open UTF-8 byte offsets.
    pub rationale: Option<Range<usize>>,
    /// Unix microseconds. Defaults to the commit clock; no scheduled edits.
    pub effective_from: Option<i64>,
}
impl Command {
    pub(crate) fn validate(&self) -> crate::Result<()> {
        for (s, max) in [
            (&self.scope, 256),
            (&self.key, 256),
            (&self.statement, 65536),
            (&self.origin, 4096),
            (&self.source, 16 * 1024 * 1024),
        ] {
            if s.trim().is_empty() || s.contains('\0') || s.len() > max {
                return Err(crate::Error::Invalid("invalid text length or embedded NUL"));
            }
        }
        if let Some(range) = &self.rationale
            && self
                .source
                .get(range.clone())
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err(crate::Error::Invalid(
                "expected a nonempty UTF-8 source span",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Receipt {
    pub reference: Ref,
    pub key: String,
    pub indexing: Indexing,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Indexing {
    Pending,
}

/// How this revision entered the record, independent of dispute or validity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    Asserted,
    Observed,
    Inferred,
}
impl Basis {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Asserted => "asserted",
            Self::Observed => "observed",
            Self::Inferred => "inferred",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Record {
    pub basis: Basis,
    pub reference: Ref,
    pub statement: String,
    pub author: String,
    pub recorded_at: i64,
    pub effective_from: i64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Reason {
    Unknown,
    Documented { quote: String, citation: Span },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Packet {
    pub record: Record,
    pub origin: String,
    pub reason: Reason,
}
