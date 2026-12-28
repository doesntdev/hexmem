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
/// Exact, contiguous windows over normalized vectors. VecStore's SIMD dot
/// product is cosine for unit vectors. Unlike graph traversal, every slot is
/// scored, even when the nearest directions cross a routing bucket boundary.
#[derive(Default)]
pub struct FlatIndex;

struct Packed {
    width: usize,
    values: Box<[f32]>,
}

impl IndexFactory for FlatIndex {
    fn build(&self, rows: Vec<Vec<f32>>) -> Result<Box<dyn CandidateIndex>> {
        let width = rows.first().ok_or(Error::Integrity)?.len();
        if width == 0
            || rows
                .iter()
                .any(|r| r.len() != width || !r.iter().all(|v| v.is_finite()))
        {
            return Err(Error::Integrity);
        }
        Ok(Box::new(Packed {
            width,
            values: rows.concat().into_boxed_slice(),
        }))
    }
}

impl CandidateIndex for Packed {
    fn search(&self, query: &[f32], limit: usize) -> Result<Vec<(usize, f32)>> {
        if query.len() != self.width {
            return Err(Error::Integrity);
        }
        let mut scores = Vec::with_capacity(self.values.len() / self.width);
        for (slot, row) in self.values.chunks_exact(self.width).enumerate() {
            let score = vecstore::dot_product_simd(row, query);
            if !score.is_finite() {
                return Err(Error::Integrity);
            }
            scores.push((slot, score.clamp(-1., 1.)));
        }
        // The engine assigns slots in stable id order within each window.
        let compare = |a: &(usize, f32), b: &(usize, f32)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
        if limit < scores.len() {
            scores.select_nth_unstable_by(limit, compare);
            scores.truncate(limit);
        }
        scores.sort_unstable_by(compare);
        Ok(scores)
    }
}

/// Optional approximate VecStore HNSW adapter for hosts choosing a graph index.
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
