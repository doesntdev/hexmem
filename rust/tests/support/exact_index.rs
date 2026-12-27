use hexmem::{CandidateIndex, IndexFactory, Result};
pub struct Exact;
struct Linear(Vec<Vec<f32>>);
impl IndexFactory for Exact {
    fn build(&self, rows: Vec<Vec<f32>>) -> Result<Box<dyn CandidateIndex>> {
        Ok(Box::new(Linear(rows)))
    }
}
impl CandidateIndex for Linear {
    fn search(&self, query: &[f32], limit: usize) -> Result<Vec<(usize, f32)>> {
        let mut scored: Vec<_> = self
            .0
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let cosine = v.iter().zip(query).map(|(x, y)| x * y).sum::<f32>();
                (i, cosine)
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        scored.truncate(limit);
        Ok(scored)
    }
}
