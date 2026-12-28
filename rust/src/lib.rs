//! HexMem: preserve understanding. An embedded, evidence-backed memory engine.
#![forbid(unsafe_code)]

mod context;
mod evidence;
mod graph;
mod lexical;
pub use context::{Context, Depth};
pub use graph::{Edge, Relation, Walk};
pub use lexical::Page;
mod history;
mod identity;
mod jobs;
pub mod metrics;
mod model;
pub use jobs::{Claim, Job, JobState, Outcome, Resolution};
mod embedding;
pub use embedding::{Embedding, Space, WordVectors};
mod vector;
pub use vector::{Coverage, Generation, Hit, IndexProgress, SemanticPage};
mod reindex;
pub use reindex::Staging;
mod router;
pub use router::{CitationGenerator, Grounded, Match};
mod inference;
mod ranking;
pub use inference::{Extract, LeadLine, Proposal, Summary, TaggedLines};
mod capture;
pub use capture::{LearnState, Learning, SourceEvent};
mod hooks;
pub use hooks::Accept;
mod lifecycle;
pub use lifecycle::{Retention, Withdrawal};
mod cache;
mod portable;
pub use cache::ReadStats;
mod reason_index;
pub use reason_index::Project;
mod adapter;
mod archive;
mod segments;
pub use adapter::{CandidateIndex, FlatIndex, IndexFactory, VecStoreIndex};
mod passages;
pub mod sql;
pub use passages::Lead;
mod store;

pub use history::AsOf;
pub use identity::{Actor, Rights};
pub use model::{
    Address, Basis, Command, Config, Indexing, Packet, Reason, Receipt, Record, Ref, Span,
};
pub use store::Engine;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("not found")]
    NotFound,
    #[error("ambiguous address; select one project")]
    Ambiguous,
    #[error("stale continuation; resolve again")]
    RefreshRequired,
    #[error("invalid request: {0}")]
    Invalid(&'static str),
    #[error("revision or command key conflict")]
    Conflict,
    #[error("data directory is already in use")]
    Busy,
    #[error("migration ledger does not match this engine")]
    Migration,
    #[error("source integrity check failed")]
    Integrity,
    #[error("invalid storage clock")]
    Clock,
    #[error("commit outcome unknown; reconcile with the same command key")]
    OutcomeUnknown,
    #[error("semantic index or embedding space unavailable")]
    Unavailable,
    #[error("storage unavailable")]
    Storage(#[source] Box<dyn std::error::Error + Send + Sync>),
}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Storage(Box::new(e))
    }
}
