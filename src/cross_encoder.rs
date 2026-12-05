// SPDX-License-Identifier: Apache-2.0

//! Compact cross-encoder rerankers on Candle, CPU, FP32. Experimental.
//!
//! Built only with the opt-in `cross-encoder` cargo feature. Each stage loads
//! from an operator-supplied directory verified against its manifest (see
//! `manifest.rs`), so nothing is downloaded and only verified bytes load.
//! See `docs/design/reranker-eval.md`.
//!
//! One backend serves three published architectures, chosen from the
//! `architectures` entry of the verified `config.json`:
//!
//! - `DebertaV2ForSequenceClassification` (mxbai-rerank-xsmall-v1): Candle's
//!   `DebertaV2SeqClassificationModel` with the checkpoint's `deberta.` prefix
//!   mapped to Candle's names.
//! - `ModernBertForSequenceClassification` (gte-reranker-modernbert-base):
//!   Candle's `ModernBert` encoder with a Lens-owned head (pooling, dense,
//!   GELU, layer norm, one-label classifier). Candle's own classifier applies
//!   a softmax, which is constant for a single label.
//! - `BertForSequenceClassification` (ms-marco-MiniLM-L6-v2): Candle's
//!   `BertModel` with a Lens-owned pooler (dense and tanh over the first
//!   token) and one-label classifier.
//!
//! The score is the raw logit of the single label. It is monotone with
//! relevance and equal to the publisher's pre-activation output, so the order
//! equals that of any sigmoid applied to it. It is not a probability and not
//! comparable across models.
//!
//! Each pair is encoded by the publisher's tokenizer as `[query, document]`,
//! with the publisher's special tokens, and truncated to the model's
//! `max_position_embeddings` by dropping tokens from the longer side first.
//! The token count used for admission is taken after truncation. Cross-encoders
//! take no instruction: Server's rerank instruction must be empty. Each pair
//! runs alone (batch of one, no padding), so a score never depends on the
//! other documents in the request.

use candle_core::{D, DType, Device, Tensor};
use candle_nn::{
    LayerNorm, Linear, Module, VarBuilder, layer_norm_no_bias, linear, linear_no_bias,
};
use candle_transformers::models::{bert, debertav2, modernbert};
use tokenizers::{Tokenizer, TruncationDirection, TruncationParams, TruncationStrategy};

use crate::backend::{BackendError, RerankingBackend, ServedIdentity};
use crate::manifest::{self, ArtifactError, Expected, Verified};

/// Backend family label reported by readiness and discovery.
pub(crate) const BACKEND: &str = "cross-encoder";
/// The precision this build computes in. The manifest must declare it.
pub(crate) const PRECISION: &str = "f32";
/// Files a stage loads. The manifest may list more; those are verified only.
pub(crate) const REQUIRED_FILES: &[&str] = &["config.json", "tokenizer.json", "model.safetensors"];

const RERANKING: Expected<'static> = Expected {
    stage: "reranking",
    backend: BACKEND,
    precision: PRECISION,
    dimensions: None,
    required: REQUIRED_FILES,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Architecture {
    DebertaV2,
    ModernBert,
    Bert,
}

/// The architecture and positional limit of a `config.json`.
fn parse_architecture(bytes: &[u8]) -> Result<(Architecture, usize), ArtifactError> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| ArtifactError::LoadFailed)?;
    let architecture = match value
        .get("architectures")
        .and_then(|list| list.get(0))
        .and_then(serde_json::Value::as_str)
    {
        Some("DebertaV2ForSequenceClassification") => Architecture::DebertaV2,
        Some("ModernBertForSequenceClassification") => Architecture::ModernBert,
        Some("BertForSequenceClassification") => Architecture::Bert,
        _ => return Err(ArtifactError::LoadFailed),
    };
    let positions = value
        .get("max_position_embeddings")
        .and_then(serde_json::Value::as_u64)
        .and_then(|positions| usize::try_from(positions).ok())
        .filter(|&positions| positions > 0)
        .ok_or(ArtifactError::LoadFailed)?;
    Ok((architecture, positions))
}

fn parse_tokenizer(bytes: &[u8], max_length: usize) -> Result<Tokenizer, ArtifactError> {
    let mut tokenizer = Tokenizer::from_bytes(bytes).map_err(|_| ArtifactError::LoadFailed)?;
    // Published tokenizers may carry their own truncation or padding; Lens
    // sets both explicitly so the behaviour is the same for every model.
    tokenizer
        .with_truncation(Some(TruncationParams {
            max_length,
            strategy: TruncationStrategy::LongestFirst,
            stride: 0,
            direction: TruncationDirection::Right,
        }))
        .map_err(|_| ArtifactError::LoadFailed)?;
    tokenizer.with_padding(None);
    Ok(tokenizer)
}

/// Maps the checkpoint's names to the ones Candle's DeBERTa-v2 model
/// requests: the checkpoint nests the encoder under `deberta.`.
fn deberta_name(name: &str) -> String {
    if name.starts_with("embeddings.") || name.starts_with("encoder.") {
        format!("deberta.{name}")
    } else {
        name.to_owned()
    }
}

/// The pooling of a ModernBERT classifier. Candle's own flattened classifier
/// config is dropped silently when `label2id` holds integers, as published,
/// which would turn gte's mean pooling into first-token pooling; so Lens
/// reads it from the raw configuration and refuses an unknown value.
fn pooling(config: &[u8]) -> Option<modernbert::ClassifierPooling> {
    let value: serde_json::Value = serde_json::from_slice(config).ok()?;
    match value
        .get("classifier_pooling")
        .and_then(serde_json::Value::as_str)
    {
        None | Some("cls") => Some(modernbert::ClassifierPooling::CLS),
        Some("mean") => Some(modernbert::ClassifierPooling::MEAN),
        Some(_) => None,
    }
}

struct Pooler {
    dense: Linear,
}

struct ModernBertHead {
    pooling: modernbert::ClassifierPooling,
    dense: Linear,
    norm: LayerNorm,
    classifier: Linear,
}

enum Network {
    DebertaV2(Box<debertav2::DebertaV2SeqClassificationModel>),
    ModernBert {
        encoder: modernbert::ModernBert,
        head: ModernBertHead,
    },
    Bert {
        encoder: bert::BertModel,
        pooler: Pooler,
        classifier: Linear,
    },
}

impl Network {
    /// Build the network from a checkpoint-layout `VarBuilder`.
    fn build(
        architecture: Architecture,
        config: &[u8],
        vb: VarBuilder<'_>,
    ) -> Result<Self, ArtifactError> {
        let failed = |_: candle_core::Error| ArtifactError::LoadFailed;
        let malformed = |_: serde_json::Error| ArtifactError::LoadFailed;
        match architecture {
            Architecture::DebertaV2 => {
                let config: debertav2::Config =
                    serde_json::from_slice(config).map_err(malformed)?;
                let vb = vb.rename_f(deberta_name);
                debertav2::DebertaV2SeqClassificationModel::load(vb, &config, None)
                    .map(|model| Self::DebertaV2(Box::new(model)))
                    .map_err(failed)
            }
            Architecture::ModernBert => {
                let pooling = pooling(config).ok_or(ArtifactError::LoadFailed)?;
                let config: modernbert::Config =
                    serde_json::from_slice(config).map_err(malformed)?;
                let hidden = config.hidden_size;
                let encoder = modernbert::ModernBert::load(vb.clone(), &config).map_err(failed)?;
                let head = ModernBertHead {
                    pooling,
                    dense: linear_no_bias(hidden, hidden, vb.pp("head.dense")).map_err(failed)?,
                    norm: layer_norm_no_bias(hidden, config.layer_norm_eps, vb.pp("head.norm"))
                        .map_err(failed)?,
                    classifier: linear(hidden, 1, vb.pp("classifier")).map_err(failed)?,
                };
                Ok(Self::ModernBert { encoder, head })
            }
            Architecture::Bert => {
                let config: bert::Config = serde_json::from_slice(config).map_err(malformed)?;
                let hidden = config.hidden_size;
                let encoder = bert::BertModel::load(vb.clone(), &config).map_err(failed)?;
                // `BertModel::load` accepts the encoder with or without the
                // `bert.` prefix; the pooler follows the same layout.
                let base = if vb.contains_tensor("bert.embeddings.word_embeddings.weight") {
                    vb.pp("bert")
                } else {
                    vb.clone()
                };
                Ok(Self::Bert {
                    encoder,
                    pooler: Pooler {
                        dense: linear(hidden, hidden, base.pp("pooler.dense")).map_err(failed)?,
                    },
                    classifier: linear(hidden, 1, vb.pp("classifier")).map_err(failed)?,
                })
            }
        }
    }

    /// The raw logit of the single label for one unpadded pair.
    fn logit(&self, ids: &[u32], type_ids: &[u32]) -> candle_core::Result<f32> {
        let device = Device::Cpu;
        let input = Tensor::new(ids, &device)?.unsqueeze(0)?;
        let logits = match self {
            Self::DebertaV2(model) => model.forward(&input, None, None)?,
            Self::ModernBert { encoder, head } => {
                let mask = input.ones_like()?;
                let hidden = encoder.forward(&input, &mask)?;
                let pooled = match head.pooling {
                    modernbert::ClassifierPooling::CLS => hidden.narrow(1, 0, 1)?.squeeze(1)?,
                    modernbert::ClassifierPooling::MEAN => hidden.mean(1)?,
                };
                let pooled = pooled.apply(&head.dense)?.gelu_erf()?.apply(&head.norm)?;
                head.classifier.forward(&pooled)?
            }
            Self::Bert {
                encoder,
                pooler,
                classifier,
            } => {
                let types = Tensor::new(type_ids, &device)?.unsqueeze(0)?;
                let hidden = encoder.forward(&input, &types, None)?;
                let first = hidden.narrow(1, 0, 1)?.squeeze(1)?;
                let pooled = pooler.dense.forward(&first)?.tanh()?;
                classifier.forward(&pooled)?
            }
        };
        logits
            .to_dtype(DType::F32)?
            .flatten_all()?
            .narrow(D::Minus1, 0, 1)?
            .to_vec1::<f32>()
            .map(|values| values[0])
    }
}

pub(crate) struct CrossEncoderReranking {
    identity: ServedIdentity,
    tokenizer: Tokenizer,
    network: Network,
}

impl CrossEncoderReranking {
    /// Verify `directory` against the configured manifest digest, then load.
    pub(crate) fn load(
        directory: &std::path::Path,
        manifest_sha256: &[u8; 32],
        max_input_tokens: usize,
    ) -> Result<Self, ArtifactError> {
        let verified = manifest::verify_directory(directory, manifest_sha256, RERANKING)?;
        Self::from_verified(verified, max_input_tokens)
    }

    #[cfg(test)]
    fn load_verified(
        directory: &std::path::Path,
        manifest: &[u8],
        max_input_tokens: usize,
    ) -> Result<Self, ArtifactError> {
        let digest = manifest::sha256(manifest);
        let verified = manifest::verify(directory, manifest, &digest, RERANKING)?;
        Self::from_verified(verified, max_input_tokens)
    }

    fn from_verified(
        mut verified: Verified,
        max_input_tokens: usize,
    ) -> Result<Self, ArtifactError> {
        let config = verified.take("config.json")?;
        let (architecture, positions) = parse_architecture(&config)?;
        if max_input_tokens > positions {
            return Err(ArtifactError::ManifestProfileMismatch);
        }
        let tokenizer = parse_tokenizer(&verified.take("tokenizer.json")?, positions)?;
        let vb = VarBuilder::from_buffered_safetensors(
            verified.take("model.safetensors")?,
            DType::F32,
            &Device::Cpu,
        )
        .map_err(|_| ArtifactError::LoadFailed)?;
        let network = Network::build(architecture, &config, vb)?;
        Ok(Self {
            identity: ServedIdentity {
                model: verified.served_model,
                backend: BACKEND,
                retrieval_model: true,
                dimensions: None,
                manifest_sha256: Some(verified.manifest_sha256),
            },
            tokenizer,
            network,
        })
    }

    /// Token ids and segment ids of one truncated pair.
    fn encode(&self, query: &str, document: &str) -> Result<(Vec<u32>, Vec<u32>), BackendError> {
        let encoding = self
            .tokenizer
            .encode((query, document), true)
            .map_err(|_| BackendError::Unavailable)?;
        Ok((
            encoding.get_ids().to_vec(),
            encoding.get_type_ids().to_vec(),
        ))
    }

    fn score_one(&self, query: &str, document: &str) -> Result<f32, BackendError> {
        let (ids, type_ids) = self.encode(query, document)?;
        if ids.is_empty() {
            return Err(BackendError::Unavailable);
        }
        self.network
            .logit(&ids, &type_ids)
            .map_err(|_| BackendError::Unavailable)
    }
}

impl RerankingBackend for CrossEncoderReranking {
    fn identity(&self) -> &ServedIdentity {
        &self.identity
    }

    fn count_pair_tokens(&self, query: &str, document: &str) -> usize {
        // A pair that cannot be tokenized counts as over any limit.
        self.encode(query, document)
            .map_or(usize::MAX, |(ids, _)| ids.len())
    }

    fn score(&self, query: &str, documents: &[String]) -> Result<Vec<f32>, BackendError> {
        documents
            .iter()
            .map(|document| self.score_one(query, document))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use candle_nn::VarMap;
    use std::path::{Path, PathBuf};

    /// A model's name, token limit, query, documents, reference scores and
    /// reference pair token counts.
    type Case<'a> = (&'a str, usize, &'a str, Vec<&'a str>, Vec<f32>, Vec<usize>);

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

    fn config_json(architecture: Architecture) -> String {
        match architecture {
            Architecture::DebertaV2 => r#"{"architectures":["DebertaV2ForSequenceClassification"],"vocab_size":16,"hidden_size":16,"num_hidden_layers":2,"num_attention_heads":2,"intermediate_size":32,"hidden_act":"gelu","hidden_dropout_prob":0.1,"attention_probs_dropout_prob":0.1,"max_position_embeddings":24,"type_vocab_size":0,"initializer_range":0.02,"layer_norm_eps":1e-7,"relative_attention":true,"max_relative_positions":-1,"pad_token_id":0,"position_biased_input":false,"pos_att_type":["p2c","c2p"],"position_buckets":8,"share_att_key":true,"norm_rel_ebd":"layer_norm","id2label":{"0":"LABEL_0"},"label2id":{"LABEL_0":0},"pooler_dropout":0,"pooler_hidden_act":"gelu","pooler_hidden_size":16}"#,
            Architecture::ModernBert => r#"{"architectures":["ModernBertForSequenceClassification"],"vocab_size":16,"hidden_size":16,"num_hidden_layers":3,"num_attention_heads":2,"intermediate_size":32,"max_position_embeddings":24,"layer_norm_eps":1e-5,"pad_token_id":0,"global_attn_every_n_layers":3,"global_rope_theta":160000.0,"local_attention":4,"local_rope_theta":10000.0,"classifier_pooling":"mean","id2label":{"0":"LABEL_0"},"label2id":{"LABEL_0":0}}"#,
            Architecture::Bert => r#"{"architectures":["BertForSequenceClassification"],"vocab_size":16,"hidden_size":16,"num_hidden_layers":2,"num_attention_heads":2,"intermediate_size":32,"hidden_act":"gelu","hidden_dropout_prob":0.1,"max_position_embeddings":24,"type_vocab_size":2,"initializer_range":0.02,"layer_norm_eps":1e-12,"pad_token_id":0,"model_type":"bert","classifier_dropout":null}"#,
        }
        .to_owned()
    }

    /// A scratch directory removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "lens-cross-encoder-{label}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Manifest bytes for `directory`, hashing the required files.
    pub(super) fn manifest_for(directory: &Path, served_model: &str) -> Vec<u8> {
        let entries: Vec<String> = REQUIRED_FILES
            .iter()
            .map(|name| {
                let bytes = std::fs::read(directory.join(name)).unwrap();
                format!(
                    r#"{{"path":"{name}","size":{},"sha256":"{}"}}"#,
                    bytes.len(),
                    manifest::tests::hex(&manifest::sha256(&bytes))
                )
            })
            .collect();
        format!(
            r#"{{"format":"{}","stage":"reranking","backend":"{BACKEND}","served_model":"{served_model}","precision":"{PRECISION}","upstream":{{"repository":"local","revision":"test"}},"files":[{}]}}"#,
            manifest::FORMAT,
            entries.join(",")
        )
        .into_bytes()
    }

    /// Random weights for a tiny model, saved in the checkpoint's layout:
    /// the loader asks a `VarMap` for each tensor it needs, then the result
    /// is written as safetensors, so the names are exactly the loader's.
    fn write_tiny_bundle(directory: &Path, architecture: Architecture) {
        let varmap = VarMap::new();
        let vb = VarBuilder::from_varmap(&varmap, DType::F32, &Device::Cpu);
        let config = config_json(architecture);
        Network::build(architecture, config.as_bytes(), vb).unwrap();
        let tensors: std::collections::HashMap<String, Tensor> = varmap
            .data()
            .lock()
            .unwrap()
            .iter()
            .map(|(name, var)| (name.clone(), var.as_tensor().clone()))
            .collect();
        candle_core::safetensors::save(&tensors, directory.join("model.safetensors")).unwrap();
        std::fs::write(directory.join("config.json"), config).unwrap();
        std::fs::write(directory.join("tokenizer.json"), toy_tokenizer_json("null")).unwrap();
    }

    fn load_tiny(
        scratch: &Scratch,
        architecture: Architecture,
        max_input_tokens: usize,
    ) -> Result<CrossEncoderReranking, ArtifactError> {
        write_tiny_bundle(&scratch.0, architecture);
        let manifest = manifest_for(&scratch.0, "tiny-f32");
        CrossEncoderReranking::load_verified(&scratch.0, &manifest, max_input_tokens)
    }

    const ARCHITECTURES: [Architecture; 3] = [
        Architecture::DebertaV2,
        Architecture::ModernBert,
        Architecture::Bert,
    ];

    #[test]
    fn dispatches_on_the_architecture_and_reads_the_position_limit() {
        for architecture in ARCHITECTURES {
            let config = config_json(architecture);
            assert_eq!(
                parse_architecture(config.as_bytes()),
                Ok((architecture, 24))
            );
        }
        for bad in [
            r#"{"architectures":["Qwen3ForCausalLM"],"max_position_embeddings":8}"#,
            r#"{"architectures":[],"max_position_embeddings":8}"#,
            r#"{"architectures":["BertForSequenceClassification"]}"#,
            r#"{"architectures":["BertForSequenceClassification"],"max_position_embeddings":0}"#,
            "[]",
            "not json",
        ] {
            assert_eq!(
                parse_architecture(bad.as_bytes()),
                Err(ArtifactError::LoadFailed),
                "{bad}"
            );
        }
    }

    #[test]
    fn reads_the_classifier_pooling_from_the_raw_configuration() {
        use modernbert::ClassifierPooling::{CLS, MEAN};
        assert_eq!(pooling(br#"{"classifier_pooling":"mean"}"#), Some(MEAN));
        assert_eq!(pooling(br#"{"classifier_pooling":"cls"}"#), Some(CLS));
        assert_eq!(pooling(b"{}"), Some(CLS));
        assert_eq!(pooling(br#"{"classifier_pooling":"max"}"#), None);
        // The published `label2id` holds integers, which Candle's own
        // flattened classifier config would reject silently.
        let config = config_json(Architecture::ModernBert);
        assert_eq!(pooling(config.as_bytes()), Some(MEAN));
        let parsed: modernbert::Config = serde_json::from_str(&config).unwrap();
        assert!(parsed.classifier_config.is_none());
    }

    #[test]
    fn maps_only_the_encoder_names_for_deberta() {
        assert_eq!(
            deberta_name("embeddings.word_embeddings.weight"),
            "deberta.embeddings.word_embeddings.weight"
        );
        assert_eq!(
            deberta_name("encoder.layer.0.output.dense.weight"),
            "deberta.encoder.layer.0.output.dense.weight"
        );
        assert_eq!(deberta_name("pooler.dense.weight"), "pooler.dense.weight");
        assert_eq!(deberta_name("classifier.bias"), "classifier.bias");
    }

    #[test]
    fn encodes_pairs_with_the_publishers_framing() {
        let tokenizer = parse_tokenizer(toy_tokenizer_json("null").as_bytes(), 24).unwrap();
        let encoding = tokenizer.encode(("a b", "c"), true).unwrap();
        assert_eq!(encoding.get_ids(), [1, 3, 4, 2, 5, 2]);
        assert_eq!(encoding.get_type_ids(), [0, 0, 0, 0, 1, 1]);
    }

    #[test]
    fn truncates_the_longer_side_first_and_keeps_the_special_tokens() {
        // A published tokenizer's own truncation setting is replaced.
        let own = r#"{"direction":"Left","max_length":3,"strategy":"OnlyFirst","stride":0}"#;
        let tokenizer = parse_tokenizer(toy_tokenizer_json(own).as_bytes(), 8).unwrap();
        let document = WORDS.join(" ");
        let encoding = tokenizer.encode(("a b", document.as_str()), true).unwrap();
        // 8 positions: [CLS] a b [SEP] + 3 document words + [SEP].
        assert_eq!(encoding.get_ids(), [1, 3, 4, 2, 3, 4, 5, 2]);
        // A long query is cut as well, never below the document's share.
        let long_query = WORDS.join(" ");
        let encoding = tokenizer.encode((long_query.as_str(), "a"), true).unwrap();
        assert_eq!(encoding.get_ids().len(), 8);
        assert_eq!(encoding.get_ids()[0], 1);
        assert_eq!(*encoding.get_ids().last().unwrap(), 2);
        // A short pair is neither cut nor padded.
        let encoding = tokenizer.encode(("a", "b"), true).unwrap();
        assert_eq!(encoding.get_ids().len(), 5);
    }

    #[test]
    fn every_architecture_scores_through_the_verified_bundle() {
        for architecture in ARCHITECTURES {
            let scratch = Scratch::new("score");
            let reranker = load_tiny(&scratch, architecture, 24).unwrap();
            assert_eq!(reranker.identity().backend, BACKEND);
            assert_eq!(reranker.identity().model, "tiny-f32");
            assert_eq!(reranker.identity().dimensions, None);
            let documents: Vec<String> = ["a b c", "d e f g", "h"].map(str::to_owned).into();
            let first = reranker.score("a b", &documents).unwrap();
            assert_eq!(first.len(), 3);
            assert!(first.iter().all(|score| score.is_finite()), "{first:?}");
            // Deterministic, and independent of the other documents.
            assert_eq!(first, reranker.score("a b", &documents).unwrap());
            let reversed: Vec<String> = documents.iter().rev().cloned().collect();
            let mut second = reranker.score("a b", &reversed).unwrap();
            second.reverse();
            assert_eq!(first, second, "{architecture:?}");
            assert_ne!(first[0], first[1], "{architecture:?} ignores its input");
            assert_eq!(reranker.count_pair_tokens("a b", "c"), 6);
        }
    }

    #[test]
    fn counts_tokens_after_truncation_and_still_scores_long_documents() {
        let scratch = Scratch::new("long");
        let reranker = load_tiny(&scratch, Architecture::Bert, 24).unwrap();
        let document = WORDS.repeat(10).join(" ");
        assert_eq!(reranker.count_pair_tokens("a b", &document), 24);
        let scores = reranker.score("a b", &[document]).unwrap();
        assert!(scores[0].is_finite());
    }

    #[test]
    fn refuses_a_token_limit_above_the_models_positions() {
        let scratch = Scratch::new("limit");
        let error = load_tiny(&scratch, Architecture::Bert, 25).err().unwrap();
        assert_eq!(error, ArtifactError::ManifestProfileMismatch);
    }

    #[test]
    fn load_errors_carry_no_content() {
        let scratch = Scratch::new("errors");
        write_tiny_bundle(&scratch.0, Architecture::Bert);
        // Weights that do not fit the configuration.
        let mut config = config_json(Architecture::Bert);
        config = config.replace(r#""hidden_size":16"#, r#""hidden_size":32"#);
        std::fs::write(scratch.0.join("config.json"), config).unwrap();
        let manifest = manifest_for(&scratch.0, "tiny-f32");
        let error = CrossEncoderReranking::load_verified(&scratch.0, &manifest, 24)
            .err()
            .unwrap();
        assert_eq!(error, ArtifactError::LoadFailed);
        // An unsupported architecture, and a tokenizer that is not one.
        std::fs::write(
            scratch.0.join("config.json"),
            r#"{"architectures":["Qwen3ForCausalLM"],"max_position_embeddings":24}"#,
        )
        .unwrap();
        let manifest = manifest_for(&scratch.0, "tiny-f32");
        let error = CrossEncoderReranking::load_verified(&scratch.0, &manifest, 24)
            .err()
            .unwrap();
        assert_eq!(error, ArtifactError::LoadFailed);
        std::fs::write(
            scratch.0.join("config.json"),
            config_json(Architecture::Bert),
        )
        .unwrap();
        std::fs::write(scratch.0.join("tokenizer.json"), "secret-text").unwrap();
        let manifest = manifest_for(&scratch.0, "tiny-f32");
        let error = CrossEncoderReranking::load_verified(&scratch.0, &manifest, 24)
            .err()
            .unwrap();
        assert_eq!(error, ArtifactError::LoadFailed);
        assert!(!error.to_string().contains("secret"));
    }

    #[test]
    fn a_changed_file_fails_the_manifest_check() {
        let scratch = Scratch::new("tamper");
        write_tiny_bundle(&scratch.0, Architecture::Bert);
        let manifest = manifest_for(&scratch.0, "tiny-f32");
        std::fs::write(
            scratch.0.join("tokenizer.json"),
            toy_tokenizer_json("null").replace("\"[UNK]\":0", "\"[UNQ]\":0"),
        )
        .unwrap();
        let error = CrossEncoderReranking::load_verified(&scratch.0, &manifest, 24)
            .err()
            .unwrap();
        assert_eq!(error, ArtifactError::FileDigestMismatch);
    }

    /// Run against the publishers' weights and the reference outputs of
    /// Transformers 5.x (torch 2.x, CPU, FP32), recorded from each model
    /// card's documented example. Opt in with
    /// `LENS_CROSS_ENCODER_TEST_DIR=<dir> cargo test --release --features cross-encoder -- --ignored --nocapture`,
    /// where `<dir>` holds `mxbai-rerank-xsmall-v1/`,
    /// `gte-reranker-modernbert-base/` and `ms-marco-MiniLM-L6-v2/` with the
    /// three required files each. The test writes no file: it builds each
    /// manifest in memory.
    #[test]
    #[ignore = "needs the publishers' weights in LENS_CROSS_ENCODER_TEST_DIR"]
    fn matches_the_reference_outputs_on_real_weights() {
        let Some(root) = std::env::var_os("LENS_CROSS_ENCODER_TEST_DIR") else {
            eprintln!("LENS_CROSS_ENCODER_TEST_DIR is not set; skipping");
            return;
        };
        let root = PathBuf::from(root);
        let mockingbird = "Who wrote 'To Kill a Mockingbird'?";
        let cases: [Case; 3] = [
            (
                "mxbai-rerank-xsmall-v1",
                512,
                mockingbird,
                vec![
                    "'To Kill a Mockingbird' is a novel by Harper Lee published in 1960. It was immediately successful, winning the Pulitzer Prize, and has become a classic of modern American literature.",
                    "The novel 'Moby-Dick' was written by Herman Melville and first published in 1851. It is considered a masterpiece of American literature and deals with complex themes of obsession, revenge, and the conflict between good and evil.",
                ],
                vec![5.222_43, 0.061_659],
                vec![48, 57],
            ),
            (
                "gte-reranker-modernbert-base",
                8192,
                "how to implement quick sort in python?",
                vec!["Introduction of quick sort", "The weather is nice today"],
                vec![2.460_963, -1.677_548],
                vec![15, 16],
            ),
            (
                "ms-marco-MiniLM-L6-v2",
                512,
                "How many people live in Berlin?",
                vec![
                    "Berlin had a population of 3,520,031 registered inhabitants in an area of 891.82 square kilometers.",
                    "Berlin is well known for its museums.",
                ],
                vec![8.607_14, -4.320_08],
                vec![34, 18],
            ),
        ];
        for (name, limit, query, documents, expected, tokens) in cases {
            let directory = root.join(name);
            let started = std::time::Instant::now();
            let manifest = manifest_for(&directory, &format!("{}-f32", name.to_lowercase()));
            let reranker =
                CrossEncoderReranking::load_verified(&directory, &manifest, limit).unwrap();
            eprintln!("{name}: load {:.1?}", started.elapsed());
            let documents: Vec<String> = documents.into_iter().map(str::to_owned).collect();
            let scores = reranker.score(query, &documents).unwrap();
            eprintln!("{name}: scores {scores:?}");
            for (found, reference) in scores.iter().zip(&expected) {
                assert!(
                    (found - reference).abs() < 2e-3,
                    "{name}: {found} vs reference {reference}"
                );
            }
            for (document, tokens) in documents.iter().zip(tokens) {
                assert_eq!(
                    reranker.count_pair_tokens(query, document),
                    tokens,
                    "{name}"
                );
            }
        }
        // The gte card's first two pairs, from the same documented example.
        let directory = root.join("gte-reranker-modernbert-base");
        let manifest = manifest_for(&directory, "gte-reranker-modernbert-base-f32");
        let reranker = CrossEncoderReranking::load_verified(&directory, &manifest, 8192).unwrap();
        let capital = reranker
            .score("what is the capital of China?", &["Beijing".to_owned()])
            .unwrap();
        assert!((capital[0] - 2.138_259).abs() < 2e-3, "{capital:?}");
    }
}
