//! Local, deterministic embedding adapters. A shape alone is not an embedding space.
use crate::{Error, Result, store::digest};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Space {
    pub provider: String,
    pub model: String,
    pub revision: String,
    pub dimensions: usize,
    pub preprocessing: String,
    pub metric: String,
}
impl Space {
    pub fn cosine(provider: &str, model: &str, revision: &str, dimensions: usize) -> Self {
        Self {
            provider: provider.into(),
            model: model.into(),
            revision: revision.into(),
            dimensions,
            metric: "cosine".into(),
            preprocessing: "statement-v1/l2".into(),
        }
    }
    pub(crate) fn spec(&self) -> Result<String> {
        if self.metric != "cosine"
            || self.preprocessing != "statement-v1/l2"
            || !(1..=16384).contains(&self.dimensions)
            || [&self.provider, &self.model, &self.revision]
                .iter()
                .any(|s| s.len() > 256 || s.trim().is_empty() || s.contains('\0'))
        {
            return Err(Error::Invalid("invalid embedding space"));
        }
        serde_json::to_string(self).map_err(|_| Error::Integrity)
    }
    pub(crate) fn normalize(&self, mut values: Vec<f32>) -> Result<Vec<f32>> {
        let norm = values
            .iter()
            .map(|&v| f64::from(v).powi(2))
            .sum::<f64>()
            .sqrt();
        if values.len() != self.dimensions || !norm.is_finite() || norm == 0. {
            return Err(Error::Invalid(
                "expected finite nonzero vector of the declared width",
            ));
        }
        for v in &mut values {
            *v = (f64::from(*v) / norm) as f32;
        }
        Ok(values)
    }
}

/// Host-selected, local side-effect-free adapter. No billing or network effects here.
pub trait Embedding: Send + Sync {
    fn space(&self) -> Space;
    fn embed(&self, text: &str) -> Result<Vec<f32>>;
}

/// Headerless whitespace-separated `token v1 ... vN` file. Pool known words only.
pub struct WordVectors {
    space: Space,
    words: HashMap<String, Vec<f32>>,
}
impl WordVectors {
    pub fn load(bytes: &[u8]) -> Result<Self> {
        let data = std::str::from_utf8(bytes)
            .map_err(|_| Error::Invalid("expected UTF-8 word vectors"))?;
        let mut words = HashMap::new();
        let mut space = Space::cosine("local", "mean-words-v1", &digest(bytes), 0);
        for line in data.lines() {
            let mut tokens = line.split_whitespace();
            let Some(word) = tokens.next() else { continue };
            let v = tokens
                .map(str::parse)
                .collect::<std::result::Result<Vec<f32>, _>>()
                .map_err(|_| Error::Invalid("invalid vector file"))?;
            if words.is_empty() {
                space.dimensions = v.len();
                space.spec()?;
            }
            if words
                .insert(word.to_lowercase(), space.normalize(v)?)
                .is_some()
            {
                return Err(Error::Invalid("duplicate word"));
            }
        }
        space.spec()?;
        Ok(Self { space, words })
    }
}
impl Embedding for WordVectors {
    fn space(&self) -> Space {
        self.space.clone()
    }
    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let mut sum = vec![0.; self.space.dimensions];
        for word in text.split(|c: char| !c.is_alphanumeric()) {
            if let Some(vector) = self.words.get(&word.to_lowercase()) {
                for (v, n) in sum.iter_mut().zip(vector) {
                    *v += n;
                }
            }
        }
        self.space.normalize(sum)
    }
}
