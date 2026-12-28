//! Reciprocal rank fusion. Do not add raw distances to text frequencies.
use crate::{Hit, Ref};
use std::collections::BTreeMap;

pub(crate) fn fuse(words: Vec<Ref>, semantic: Vec<Hit>) -> Vec<Ref> {
    let mut ranked = BTreeMap::new();
    let vectors = semantic
        .into_iter()
        .filter(|hit| hit.score > 0.)
        .map(|hit| hit.reference)
        .collect();
    for (lexical, list) in [(true, words), (false, vectors)] {
        for (rank, r) in list.into_iter().enumerate() {
            let key = (r.address.id.clone(), r.revision);
            ranked.entry(key).or_insert((r, 0f64, lexical)).1 += 1. / (61. + rank as f64);
        }
    }
    let mut rows: Vec<_> = ranked.into_values().collect();
    // Equal reciprocal ranks must not let a semantic-only neighbor beat
    // a literal alias merely because the neighbor has a smaller random id.
    rows.sort_by(|x, y| y.1.total_cmp(&x.1).then(y.2.cmp(&x.2)));
    rows.into_iter().map(|(r, _, _)| r).collect()
}
