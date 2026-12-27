//! A replacement index receives normalized vectors, never database handles or source text.
use crate::{Error, Result};
use vecstore::{Distance, store::hnsw_backend::HnswBackend};

pub trait IndexFactory: Send + Sync {
    /// Build one disjoint window. Slots are zero-based indexes in the input order.
    fn build(&self, rows: Vec<Vec<f32>>) -> Result<Box<dyn CandidateIndex>>;
}
pub trait CandidateIndex: Send + Sync {
    /// Return unique window slots with cosine similarity in [-1,1], larger first.
    fn search(&self, query: &[f32], limit: usize) -> Result<Vec<(usize, f32)>>;
}
#[derive(Default)]
pub struct VecStoreIndex;
struct Hnsw(HnswBackend);
impl IndexFactory for VecStoreIndex {
    fn build(&self, rows: Vec<Vec<f32>>) -> Result<Box<dyn CandidateIndex>> {
        let dimensions = rows.first().ok_or(Error::Integrity)?.len();
        let mut index =
            HnswBackend::new(dimensions, Distance::Cosine).map_err(|_| Error::Unavailable)?;
        for (i, row) in rows.iter().enumerate() {
            index
                .insert(i.to_string(), row)
                .map_err(|_| Error::Unavailable)?;
        }
        Ok(Box::new(Hnsw(index)))
    }
}
impl CandidateIndex for Hnsw {
    fn search(&self, query: &[f32], limit: usize) -> Result<Vec<(usize, f32)>> {
        self.0
            .search(query, limit)
            .into_iter()
            .map(|(key, distance)| {
                if !distance.is_finite() {
                    return Err(Error::Integrity);
                }
                let slot = key.parse::<usize>().map_err(|_| Error::Integrity)?;
                Ok((slot, (1. - distance).clamp(-1., 1.)))
            })
            .collect()
    }
}
