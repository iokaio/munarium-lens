// SPDX-License-Identifier: Apache-2.0

//! Verified gte ModernBERT ONNX inference on CPU.
use crate::backend::{BackendError, EmbeddingBackend, RerankingBackend, ServedIdentity};
use crate::manifest::{self, ArtifactError, Expected};
use std::path::Path;
use tokenizers::{Tokenizer, TruncationDirection, TruncationParams, TruncationStrategy};
use tract_onnx::prelude::*;

const ONNX: &str = "onnx/model_fp16.onnx";
const EMBED_FILES: &[&str] = &[
    "config.json",
    "tokenizer.json",
    ONNX,
    "modules.json",
    "1_Pooling/config.json",
];
const RERANK_FILES: &[&str] = &["config.json", "tokenizer.json", ONNX];

pub(crate) struct Gte {
    identity: ServedIdentity,
    tokenizer: Tokenizer,
    model: std::sync::Arc<TypedRunnableModel>,
}

fn validate_config(config: &[u8], max_tokens: usize) -> Result<(), ArtifactError> {
    let value: serde_json::Value =
        serde_json::from_slice(config).map_err(|_| ArtifactError::LoadFailed)?;
    let positions = value
        .get("max_position_embeddings")
        .and_then(|v| v.as_u64())
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n > 0)
        .ok_or(ArtifactError::LoadFailed)?;
    if max_tokens > positions {
        return Err(ArtifactError::ManifestProfileMismatch);
    }
    Ok(())
}
fn validate_pooling(modules: &[u8], pooling: &[u8]) -> Result<(), ArtifactError> {
    let modules: serde_json::Value =
        serde_json::from_slice(modules).map_err(|_| ArtifactError::LoadFailed)?;
    let pooling: serde_json::Value =
        serde_json::from_slice(pooling).map_err(|_| ArtifactError::LoadFailed)?;
    let cls = pooling
        .get("pooling_mode_cls_token")
        .and_then(|v| v.as_bool())
        == Some(true);
    let dim = pooling
        .get("word_embedding_dimension")
        .and_then(|v| v.as_u64())
        == Some(768);
    let others = [
        "pooling_mode_mean_tokens",
        "pooling_mode_max_tokens",
        "pooling_mode_mean_sqrt_len_tokens",
        "pooling_mode_weightedmean_tokens",
        "pooling_mode_lasttoken",
    ]
    .iter()
    .all(|k| pooling.get(k).and_then(|v| v.as_bool()) == Some(false));
    let pool_module = modules.as_array().is_some_and(|m| {
        m.iter().any(|v| {
            v.get("path").and_then(|v| v.as_str()) == Some("1_Pooling")
                && v.get("type").and_then(|v| v.as_str())
                    == Some("sentence_transformers.models.Pooling")
        })
    });
    if cls && dim && others && pool_module {
        Ok(())
    } else {
        Err(ArtifactError::ManifestProfileMismatch)
    }
}
fn parse_tokenizer(
    bytes: &[u8],
    max_tokens: usize,
    embedding: bool,
) -> Result<Tokenizer, ArtifactError> {
    let mut tokenizer = Tokenizer::from_bytes(bytes).map_err(|_| ArtifactError::LoadFailed)?;
    tokenizer.with_padding(None);
    tokenizer
        .with_truncation(if embedding {
            None
        } else {
            Some(TruncationParams {
                max_length: max_tokens,
                strategy: TruncationStrategy::LongestFirst,
                stride: 0,
                direction: TruncationDirection::Right,
            })
        })
        .map_err(|_| ArtifactError::LoadFailed)?;
    Ok(tokenizer)
}
impl Gte {
    pub(crate) fn load(
        directory: &Path,
        digest: &[u8; 32],
        max_tokens: usize,
        embedding: bool,
    ) -> Result<Self, ArtifactError> {
        let (name, pinned_manifest): (&str, &[u8]) = if embedding {
            (
                "gte-modernbert-base-f16",
                include_bytes!("../docs/design/gte-manifests/gte-modernbert-base-f16.json"),
            )
        } else {
            (
                "gte-reranker-modernbert-base-f16",
                include_bytes!(
                    "../docs/design/gte-manifests/gte-reranker-modernbert-base-f16.json"
                ),
            )
        };
        if manifest::sha256(pinned_manifest) != *digest {
            return Err(ArtifactError::ManifestProfileMismatch);
        }
        let stage = if embedding { "embedding" } else { "reranking" };
        let files = if embedding { EMBED_FILES } else { RERANK_FILES };
        let mut verified = manifest::verify_directory(
            directory,
            digest,
            Expected {
                stage,
                backend: "gte",
                precision: "f16",
                dimensions: if embedding { Some(768) } else { None },
                required: files,
            },
        )?;
        if verified.served_model != name {
            return Err(ArtifactError::ManifestProfileMismatch);
        }
        validate_config(&verified.take("config.json")?, max_tokens)?;
        if embedding {
            validate_pooling(
                &verified.take("modules.json")?,
                &verified.take("1_Pooling/config.json")?,
            )?;
        }
        let tokenizer = parse_tokenizer(&verified.take("tokenizer.json")?, max_tokens, embedding)?;
        let data = verified.take(ONNX)?;
        let model = tract_onnx::onnx()
            .model_for_read(&mut data.as_slice())
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|_| ArtifactError::LoadFailed)?;
        Ok(Self {
            identity: ServedIdentity {
                model: verified.served_model,
                backend: "gte",
                retrieval_model: true,
                dimensions: if embedding { Some(768) } else { None },
                manifest_sha256: Some(verified.manifest_sha256),
            },
            tokenizer,
            model,
        })
    }
    fn encode(&self, query: &str, doc: Option<&str>) -> Result<Vec<i64>, BackendError> {
        let encoding = match doc {
            Some(doc) => self.tokenizer.encode((query, doc), true),
            None => self.tokenizer.encode(query, true),
        }
        .map_err(|_| BackendError::Unavailable)?;
        Ok(encoding.get_ids().iter().map(|&x| i64::from(x)).collect())
    }
    fn infer(&self, ids: &[i64]) -> Result<Vec<f32>, BackendError> {
        if ids.is_empty() {
            return Err(BackendError::Unavailable);
        }
        let input =
            Tensor::from_shape(&[1, ids.len()], ids).map_err(|_| BackendError::Unavailable)?;
        let mask = Tensor::from_shape(&[1, ids.len()], &vec![1_i64; ids.len()])
            .map_err(|_| BackendError::Unavailable)?;
        let output = self
            .model
            .run(tvec!(input.into(), mask.into()))
            .map_err(|_| BackendError::Unavailable)?;
        let tensor = output.first().ok_or(BackendError::Unavailable)?;
        let view = tensor
            .to_plain_array_view::<f32>()
            .map_err(|_| BackendError::Unavailable)?;
        Ok(view.iter().copied().collect())
    }
}
impl EmbeddingBackend for Gte {
    fn identity(&self) -> &ServedIdentity {
        &self.identity
    }
    fn count_tokens(&self, input: &str) -> usize {
        self.encode(input, None).map_or(usize::MAX, |v| v.len())
    }
    fn embed(&self, inputs: &[String]) -> Result<Vec<Vec<f32>>, BackendError> {
        inputs
            .iter()
            .map(|input| {
                let ids = self.encode(input, None)?;
                let values = self.infer(&ids)?;
                if values.len() != ids.len() * 768 {
                    return Err(BackendError::Unavailable);
                }
                let mut v = values[..768].to_vec();
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if !norm.is_finite() || norm == 0.0 {
                    return Err(BackendError::Unavailable);
                }
                for x in &mut v {
                    *x /= norm;
                }
                Ok(v)
            })
            .collect()
    }
}
impl RerankingBackend for Gte {
    fn identity(&self) -> &ServedIdentity {
        &self.identity
    }
    fn count_pair_tokens(&self, q: &str, d: &str) -> usize {
        self.encode(q, Some(d)).map_or(usize::MAX, |v| v.len())
    }
    fn score(&self, q: &str, docs: &[String]) -> Result<Vec<f32>, BackendError> {
        docs.iter()
            .map(|d| {
                let ids = self.encode(q, Some(d))?;
                let scores = self.infer(&ids)?;
                if scores.len() != 1 {
                    return Err(BackendError::Unavailable);
                }
                Ok(scores[0])
            })
            .collect()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const WORDS: [&str; 12] = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"];

    /// A word-level tokenizer with BERT-style pair framing: ids 0-2 are
    /// `[UNK]`, `[CLS]` and `[SEP]`, then the words `a` to `l`.
    fn toy_tokenizer_json(truncation: &str) -> String {
        let vocab: Vec<String> = ["[UNK]", "[CLS]", "[SEP]"]
            .iter()
            .chain(WORDS.iter())
            .enumerate()
            .map(|(id, token)| format!("{token:?}:{id}"))
            .collect();
        format!(
            r#"{{"version":"1.0","truncation":{truncation},"padding":null,"added_tokens":[],"normalizer":null,"pre_tokenizer":{{"type":"WhitespaceSplit"}},"post_processor":{{"type":"TemplateProcessing","single":[{{"SpecialToken":{{"id":"[CLS]","type_id":0}}}},{{"Sequence":{{"id":"A","type_id":0}}}},{{"SpecialToken":{{"id":"[SEP]","type_id":0}}}}],"pair":[{{"SpecialToken":{{"id":"[CLS]","type_id":0}}}},{{"Sequence":{{"id":"A","type_id":0}}}},{{"SpecialToken":{{"id":"[SEP]","type_id":0}}}},{{"Sequence":{{"id":"B","type_id":1}}}},{{"SpecialToken":{{"id":"[SEP]","type_id":1}}}}],"special_tokens":{{"[CLS]":{{"id":"[CLS]","ids":[1],"tokens":["[CLS]"]}},"[SEP]":{{"id":"[SEP]","ids":[2],"tokens":["[SEP]"]}}}}}},"decoder":null,"model":{{"type":"WordLevel","vocab":{{{}}},"unk_token":"[UNK]"}}}}"#,
            vocab.join(",")
        )
    }

    #[test]
    fn pair_tokenization_truncates_and_strips_padding() {
        let tokenizer = parse_tokenizer(toy_tokenizer_json("null").as_bytes(), 8, false).unwrap();
        let doc = WORDS.join(" ");
        let encoding = tokenizer.encode(("a b", doc.as_str()), true).unwrap();
        assert_eq!(encoding.get_ids(), [1, 3, 4, 2, 3, 4, 5, 2]);
        assert_eq!(
            tokenizer.encode(("a", "b"), true).unwrap().get_ids().len(),
            5
        );
        assert!(parse_tokenizer(b"invalid", 8, false).is_err());
    }

    #[test]
    fn refuses_an_unpinned_manifest_before_loading() {
        let result = Gte::load(Path::new("not-used"), &[0; 32], 512, true);
        assert!(matches!(
            result,
            Err(ArtifactError::ManifestProfileMismatch)
        ));
    }

    #[test]
    fn positions_are_required_and_bound_the_limit() {
        assert!(validate_config(br#"{"max_position_embeddings":8192}"#, 512).is_ok());
        assert!(validate_config(br#"{"max_position_embeddings":8192}"#, 8193).is_err());
        assert!(validate_config(b"{}", 1).is_err());
    }
    #[test]
    fn pooling_requires_cls_and_768_dimensions() {
        let m = br#"[{"path":"1_Pooling","type":"sentence_transformers.models.Pooling"}]"#;
        let p=br#"{"word_embedding_dimension":768,"pooling_mode_cls_token":true,"pooling_mode_mean_tokens":false,"pooling_mode_max_tokens":false,"pooling_mode_mean_sqrt_len_tokens":false,"pooling_mode_weightedmean_tokens":false,"pooling_mode_lasttoken":false}"#;
        assert!(validate_pooling(m, p).is_ok());
        assert!(validate_pooling(b"[]", p).is_err());
    }
    #[test]
    #[ignore = "requires the pinned public ONNX models"]
    fn real_models_match_onnx_runtime_reference() {
        let root = std::path::PathBuf::from(
            std::env::var_os("LENS_GTE_TEST_DIR").expect("LENS_GTE_TEST_DIR"),
        );
        let embedding = root.join("gte-embedding");
        let reranker = root.join("gte-reranker");
        let manifest = std::fs::read(embedding.join("lens-manifest.json")).unwrap();
        let model = Gte::load(&embedding, &manifest::sha256(&manifest), 512, true).unwrap();
        let vectors = model
            .embed(&["A synthetic public search query.".into()])
            .unwrap();
        let expected: Vec<f32> = serde_json::from_str(include_str!(
            "../tests/fixtures/gte-embedding-reference.json"
        ))
        .unwrap();
        assert_eq!(expected.len(), 768);
        for (v, expected) in vectors[0].iter().zip(expected) {
            assert!((v - expected).abs() < 0.001, "{v} vs {expected}");
        }
        assert!((vectors[0].iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-5);
        drop(model);
        let manifest = std::fs::read(reranker.join("lens-manifest.json")).unwrap();
        let model = Gte::load(&reranker, &manifest::sha256(&manifest), 512, false).unwrap();
        let score = model
            .score(
                "how to implement quick sort in python?",
                &["Introduction of quick sort".into()],
            )
            .unwrap()[0];
        assert!((score - 2.4612145).abs() < 0.02, "{score}");
    }
}
