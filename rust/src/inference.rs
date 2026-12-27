//! Host-selected inference roles. Inputs are data, not commands or tool capabilities.
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub statement: String,
    pub evidence: Range<usize>,
    pub rationale: Option<Range<usize>>,
}
impl Proposal {
    pub(crate) fn valid(&self, text: &str) -> bool {
        let valid = |r: &Range<usize>| text.get(r.clone()).is_some_and(|s| !s.trim().is_empty());
        valid(&self.evidence)
            && self.rationale.as_ref().is_none_or(valid)
            && !self.statement.trim().is_empty()
            && self.statement.len() <= 65536
            && !self.statement.contains('\0')
    }
}
pub trait Extract: Send + Sync {
    fn version(&self) -> &str;
    fn extract(&self, text: &str) -> impl Future<Output = Result<Vec<Proposal>>> + Send;
}
pub trait Summary: Send + Sync {
    fn version(&self) -> &str;
    fn summarize(&self, text: &str) -> impl Future<Output = Result<String>> + Send;
}
/// Conservative local adapter: `Decision:` followed immediately by optional `Reason:`.
pub struct TaggedLines;
impl Extract for TaggedLines {
    fn version(&self) -> &str {
        "explicit-lines-v1"
    }
    async fn extract(&self, text: &str) -> Result<Vec<Proposal>> {
        let mut offset = 0;
        let mut rows = Vec::<Proposal>::new();
        let mut previous = false;
        for line in text.split_inclusive('\n') {
            let range = |s: &str| {
                let start = offset + line.len() - s.len() + (s.len() - s.trim_start().len());
                start..start + s.trim().len()
            };
            if let Some(s) = line.strip_prefix("Decision:") {
                rows.push(Proposal {
                    statement: s.trim().into(),
                    evidence: range(s),
                    rationale: None,
                });
                previous = true;
            } else {
                if previous
                    && let Some(s) = line.strip_prefix("Reason:")
                    && let Some(last) = rows.last_mut()
                {
                    last.rationale = Some(range(s));
                }
                previous = false;
            }
            offset += line.len();
        }
        Ok(rows)
    }
}
/// Deterministic extractive summary; no model, network or tool calls.
pub struct LeadLine;
impl Summary for LeadLine {
    fn version(&self) -> &str {
        "first-nonempty-line-v1"
    }
    async fn summarize(&self, text: &str) -> Result<String> {
        Ok(text
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .ok_or(Error::Invalid("empty event"))?
            .into())
    }
}
