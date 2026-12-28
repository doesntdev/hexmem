//! Content-pinned, CPU-only embeddings. Only the store owner loads these bytes.
use hexmem::{Embedding, Error, Result, Space};
use model2vec_rs::model::StaticModel;
use sha2::{Digest, Sha256};

const TOKENIZER: &[u8] = include_bytes!("../models/blink-8M-int8/tokenizer.json");
const WEIGHTS: &[u8] = include_bytes!("../models/blink-8M-int8/model.safetensors");
const CONFIG: &[u8] = include_bytes!("../models/blink-8M-int8/config.json");
pub(crate) const NOTICE: &str = include_str!("../models/blink-8M-int8/NOTICE.txt");
const DIMENSIONS: usize = 256;

/// The pinned revision covers the tokenizer and configuration, not just weights.
pub(crate) fn descriptor() -> Space {
    Space::cosine(
        "model2vec-rs/0.6.1",
        "minishlab/blink-8M-int8",
        "77b76fc18377f652b55eced0e361fe17f72ea71d",
        DIMENSIONS,
    )
}

struct Blink(StaticModel);

impl Blink {
    fn load() -> Result<Self> {
        Self::from_assets(TOKENIZER, WEIGHTS, CONFIG)
    }

    fn from_assets(tokenizer: &[u8], weights: &[u8], config: &[u8]) -> Result<Self> {
        for (bytes, expected) in [
            (
                tokenizer,
                "37cd76732f3877bd1863b9dbc209984ebd70f8361e4e322f8d06426848e0ced1",
            ),
            (
                weights,
                "3d6747b061a4997f761821afeb3557432d4427bd7905390ebf2da58a1d31af36",
            ),
            (
                config,
                "62ab74f172a3f39c4810a3baa0c82513b68fa5fa4efdc53fa94a8285b28447f7",
            ),
        ] {
            if format!("{:x}", Sha256::digest(bytes)) != expected {
                return Err(Error::Integrity);
            }
        }
        let model = StaticModel::from_bytes(tokenizer, weights, config, None)
            .map_err(|_| Error::Integrity)?;
        if model.dim() != DIMENSIONS || !model.normalize() {
            return Err(Error::Integrity);
        }
        Ok(Self(model))
    }
}

impl Embedding for Blink {
    fn space(&self) -> Space {
        descriptor()
    }

    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let values = self.0.encode_single(text);
        // Unknown-only input yields a zero vector, not a valid cosine direction.
        if values.len() != DIMENSIONS || !values.iter().all(|x| x.is_finite()) {
            return Err(Error::Integrity);
        }
        if values.iter().all(|&x| x == 0.) {
            return Err(Error::Invalid("no encodable tokens"));
        }
        Ok(values)
    }
}

/// Decode once outside the single-thread runtime; never contact a model hub.
pub(crate) async fn bundled() -> Option<Box<dyn Embedding>> {
    match tokio::task::spawn_blocking(Blink::load).await {
        Ok(Ok(model)) => Some(Box::new(model)),
        _ => {
            eprintln!("hexmem: bundled model unavailable; using lexical search only");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_encoder_distinguishes_paraphrases_without_shared_keywords() {
        let model = Blink::load().unwrap();
        let car = model.embed("automobile").unwrap();
        assert_eq!(car.len(), 256);
        assert!((car.iter().map(|x| x * x).sum::<f32>() - 1.).abs() < 1e-5);
        let similarity = |text| {
            car.iter()
                .zip(model.embed(text).unwrap())
                .map(|(a, b)| a * b)
                .sum::<f32>()
        };
        assert!(similarity("car") > similarity("cabbage"));
        assert!(similarity("car") > 0.);
        assert!(model.embed("   ").is_err());
        assert!(model.embed("[UNK]").is_err());
    }

    #[test]
    fn mismatched_assets_are_rejected_before_loading() {
        assert!(matches!(
            Blink::from_assets(TOKENIZER, WEIGHTS, b"{}"),
            Err(Error::Integrity)
        ));
        assert!(matches!(
            Blink::from_assets(TOKENIZER, &WEIGHTS[1..], CONFIG),
            Err(Error::Integrity)
        ));
        assert!(matches!(
            Blink::from_assets(b"{}", WEIGHTS, CONFIG),
            Err(Error::Integrity)
        ));
    }
}
