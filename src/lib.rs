// SPDX-License-Identifier: Apache-2.0

//! Munarium Lens HTTP service: readiness, model discovery, embeddings and
//! reranking behind per-stage backends. See `docs/design/endpoint-profile.md`.

use std::future::Future;
use std::io;
use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

mod admission;
mod backend;
mod config;
#[cfg(feature = "fetch")]
pub mod fetch;
#[cfg(feature = "gte")]
mod gte;
#[cfg(any(feature = "gte", feature = "fetch"))]
mod manifest;
mod reference;
mod service_auth;

use admission::Admission;
use backend::{BackendError, EmbeddingBackend, RerankHit, RerankingBackend, ServedIdentity};
pub use config::{
    Config, ConfigError, DEFAULT_FILE_TIMEOUT, Device, FetchProxy, Limits, ModelCache,
    StageArtifacts, StageBackend, StageBundle, valid_bundle_name, valid_revision,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmbedRequest {
    model: String,
    input: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RerankRequest {
    model: String,
    query: String,
    documents: Vec<String>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Embedding,
    Reranking,
}

#[derive(Serialize)]
struct Problem {
    code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<Stage>,
}

fn problem(status: StatusCode, code: &'static str, stage: Option<Stage>) -> Response {
    (status, Json(Problem { code, stage })).into_response()
}

fn invalid_json(rejection: JsonRejection, stage: Stage) -> Response {
    let (status, code) = match rejection.status() {
        StatusCode::PAYLOAD_TOO_LARGE => (StatusCode::PAYLOAD_TOO_LARGE, "body_too_large"),
        StatusCode::UNSUPPORTED_MEDIA_TYPE => {
            (StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type")
        }
        _ => (StatusCode::BAD_REQUEST, "invalid_request"),
    };
    problem(status, code, Some(stage))
}

fn overloaded(stage: Stage) -> Response {
    let mut response = problem(StatusCode::SERVICE_UNAVAILABLE, "overloaded", Some(stage));
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, header::HeaderValue::from_static("1"));
    response
}

/// A stage's state after startup. Only `Ready` stages accept work.
enum StageState<B: ?Sized> {
    Disabled,
    /// Configured, but loading or the startup probe failed.
    Failed,
    Ready {
        backend: Arc<B>,
        admission: Admission,
    },
}

impl<B: ?Sized> StageState<B> {
    fn label(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Failed => "failed",
            Self::Ready { .. } => "ready",
        }
    }
}

struct AppState {
    embedding: StageState<dyn EmbeddingBackend>,
    reranking: StageState<dyn RerankingBackend>,
    limits: Limits,
}

/// Content-free startup probe of a loaded embedding backend.
fn probe_embedding(backend: &dyn EmbeddingBackend) -> bool {
    let Some(dimensions) = backend.identity().dimensions else {
        return false;
    };
    let inputs = ["Lens readiness probe".to_owned(), String::new()];
    matches!(backend.embed(&inputs), Ok(vectors) if valid_vectors(&vectors, inputs.len(), dimensions))
}

/// Content-free startup probe of a loaded reranking backend.
fn probe_reranking(backend: &dyn RerankingBackend) -> bool {
    let documents = ["readiness probe".to_owned(), "unrelated".to_owned()];
    matches!(backend.score("readiness probe", &documents), Ok(scores) if valid_scores(&scores, documents.len()))
}

fn valid_vectors(vectors: &[Vec<f32>], count: usize, dimensions: usize) -> bool {
    vectors.len() == count
        && vectors.iter().all(|vector| {
            vector.len() == dimensions && vector.iter().all(|value| value.is_finite())
        })
}

fn valid_scores(scores: &[f32], count: usize) -> bool {
    scores.len() == count && scores.iter().all(|score| score.is_finite())
}

/// Log a content-free load failure category for a stage.
#[cfg(feature = "gte")]
fn load_failed(stage: &str, error: manifest::ArtifactError) {
    eprintln!("Lens {stage} stage did not load: {error}");
}

/// Whether a load failure means the local bundle is missing or damaged,
/// so a configured startup fetch can repair it.
#[cfg(all(feature = "gte", feature = "fetch"))]
fn refetchable(error: manifest::ArtifactError) -> bool {
    use manifest::ArtifactError as E;
    matches!(
        error,
        E::ManifestUnreadable
            | E::ManifestDigestMismatch
            | E::FileUnreadable
            | E::FileDigestMismatch
    )
}

/// Load a model-backed stage. With a configured bundle whose local copy is
/// missing or damaged, fetch it first; the fetched directory then passes the
/// same verification as an operator-supplied one. Runs only at startup.
#[cfg(feature = "gte")]
fn load_stage<T>(
    stage: &str,
    config: &Config,
    bundle: Option<&StageBundle>,
    artifacts: &StageArtifacts,
    load: impl Fn() -> Result<T, manifest::ArtifactError>,
) -> Option<T> {
    let result = load();
    #[cfg(feature = "fetch")]
    let result = match (result, bundle, config.model_cache.as_ref()) {
        (Err(error), Some(bundle), Some(cache)) if refetchable(error) => {
            eprintln!("Lens {stage} stage: fetching its pinned bundle");
            let pin = fetch::Pin {
                bundle: bundle.bundle.clone(),
                revision: bundle.revision.clone(),
                manifest_sha256: artifacts.manifest_sha256,
            };
            match fetch::fetch_bundle(
                &cache.directory,
                &pin,
                cache.file_timeout,
                cache.proxy.as_ref(),
            ) {
                Ok(_) => load(),
                Err(error) => {
                    eprintln!("Lens {stage} stage bundle was not fetched: {error}");
                    return None;
                }
            }
        }
        (result, _, _) => result,
    };
    #[cfg(not(feature = "fetch"))]
    let _ = (config, bundle, artifacts);
    result.map_err(|error| load_failed(stage, error)).ok()
}

#[cfg(feature = "gte")]
fn select_gte_bundle(
    embedding: bool,
    device: Device,
    requested: &StageBundle,
    artifacts: &StageArtifacts,
    cache: &ModelCache,
) -> Option<(StageBundle, StageArtifacts)> {
    let cpu = gte::pin(embedding, Device::Cpu);
    let cuda = gte::pin(embedding, Device::Cuda);
    let original = if requested.bundle == cpu.0 {
        cpu
    } else if requested.bundle == cuda.0 {
        cuda
    } else {
        return None;
    };
    if requested.revision != original.2 || artifacts.manifest_sha256 != manifest::sha256(original.1)
    {
        return None;
    }
    let selected = gte::pin(embedding, device);
    Some((
        StageBundle {
            bundle: selected.0.to_owned(),
            revision: selected.2.to_owned(),
        },
        StageArtifacts {
            directory: cache.directory.join(selected.0),
            manifest_sha256: manifest::sha256(selected.1),
        },
    ))
}

#[cfg(feature = "gte")]
fn mounted_precision_matches(embedding: bool, device: Device, digest: &[u8; 32]) -> bool {
    *digest == manifest::sha256(gte::pin(embedding, device).1)
}

#[cfg(feature = "gte")]
fn load_gte(config: &Config, embedding: bool, device: Device) -> Option<Arc<gte::Gte>> {
    let (stage, artifacts, bundle) = if embedding {
        (
            "embedding",
            config.embedding_artifacts.as_ref()?,
            config.embedding_bundle.as_ref(),
        )
    } else {
        (
            "reranking",
            config.reranking_artifacts.as_ref()?,
            config.reranking_bundle.as_ref(),
        )
    };
    // A configured gte bundle identifies a model family. Resolve its pinned
    // precision before attempting any local load or network fetch.
    let mut selected_artifacts = artifacts.clone();
    let mut selected_bundle = bundle.cloned();
    if let Some(requested) = bundle {
        let cache = config.model_cache.as_ref()?;
        let (bundle, artifacts) =
            select_gte_bundle(embedding, device, requested, artifacts, cache)?;
        selected_artifacts = artifacts;
        selected_bundle = Some(bundle);
    } else if !mounted_precision_matches(embedding, device, &artifacts.manifest_sha256) {
        let (device_name, precision) = if device == Device::Cpu {
            ("cpu", "int8")
        } else {
            ("cuda", "f16")
        };
        eprintln!("Lens {stage} stage: {device_name} requires {precision} artifacts");
        return None;
    }
    let model = load_stage(
        stage,
        config,
        selected_bundle.as_ref(),
        &selected_artifacts,
        || {
            gte::Gte::load(
                &selected_artifacts.directory,
                &selected_artifacts.manifest_sha256,
                config.limits.max_input_tokens,
                embedding,
                device,
            )
        },
    )?;
    eprintln!(
        "Lens {stage} precision: {}",
        if device == Device::Cpu { "int8" } else { "f16" }
    );
    Some(Arc::new(model))
}

impl AppState {
    /// Load and probe each configured stage. Model loading reads and hashes
    /// the artifacts, so call this off the async runtime.
    fn from_config(config: &Config) -> Self {
        let limits = config.limits.clone();
        #[cfg(feature = "gte")]
        let selected_device = config.device.resolve(gte::cuda_usable);
        #[cfg(not(feature = "gte"))]
        let selected_device = config.device.resolve(|| false);
        if selected_device.is_none() {
            eprintln!("Lens device selection failed");
            return Self {
                embedding: if config.embedding == StageBackend::Disabled {
                    StageState::Disabled
                } else {
                    StageState::Failed
                },
                reranking: if config.reranking == StageBackend::Disabled {
                    StageState::Disabled
                } else {
                    StageState::Failed
                },
                limits,
            };
        }
        let selected_device = selected_device.expect("selection was checked above");
        eprintln!(
            "Lens selected device: {}",
            match selected_device {
                Device::Cpu => "cpu",
                Device::Cuda => "cuda",
                Device::Auto => unreachable!("automatic device must be resolved"),
            }
        );
        if selected_device == Device::Cuda {
            eprintln!("Lens CUDA provider verified; ONNX Runtime may place graph nodes on CPU");
        }
        #[cfg(feature = "gte")]
        let load_selected_gte = |embedding| load_gte(config, embedding, selected_device);
        let admission =
            || Admission::new(limits.max_in_flight, limits.max_queue, limits.queue_timeout);
        let embedding: Option<Arc<dyn EmbeddingBackend>> = match config.embedding {
            StageBackend::Disabled => None,
            StageBackend::Reference => Some(Arc::new(reference::ReferenceEmbedding::new(
                config.reference_dimensions,
            ))),
            #[cfg(feature = "gte")]
            StageBackend::Gte => load_selected_gte(true).map(|x| x as Arc<dyn EmbeddingBackend>),
        };
        let embedding = match (config.embedding, embedding) {
            (StageBackend::Disabled, _) => StageState::Disabled,
            (_, Some(backend)) if probe_embedding(backend.as_ref()) => StageState::Ready {
                backend,
                admission: admission(),
            },
            _ => StageState::Failed,
        };
        let reranking: Option<Arc<dyn RerankingBackend>> = match config.reranking {
            StageBackend::Disabled => None,
            StageBackend::Reference => Some(Arc::new(reference::ReferenceReranking::new())),
            #[cfg(feature = "gte")]
            StageBackend::Gte => load_selected_gte(false).map(|x| x as Arc<dyn RerankingBackend>),
        };
        let reranking = match (config.reranking, reranking) {
            (StageBackend::Disabled, _) => StageState::Disabled,
            (_, Some(backend)) if probe_reranking(backend.as_ref()) => StageState::Ready {
                backend,
                admission: admission(),
            },
            _ => StageState::Failed,
        };
        Self {
            embedding,
            reranking,
            limits,
        }
    }

    fn identities(&self) -> Vec<(Stage, &ServedIdentity)> {
        let mut found = Vec::new();
        if let StageState::Ready { backend, .. } = &self.embedding {
            found.push((Stage::Embedding, backend.identity()));
        }
        if let StageState::Ready { backend, .. } = &self.reranking {
            found.push((Stage::Reranking, backend.identity()));
        }
        found
    }
}

fn hex(digest: &[u8; 32]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Serialize)]
struct StageLimits {
    max_body_bytes: usize,
    max_items: usize,
    max_input_tokens: usize,
    max_batch_tokens: usize,
}

#[derive(Serialize)]
struct StageReport<'a> {
    stage: Stage,
    model: &'a str,
    backend: &'static str,
    retrieval_model: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    dimensions: Option<usize>,
    manifest_sha256: Option<String>,
    limits: StageLimits,
}

#[derive(Serialize)]
struct Readiness<'a> {
    status: &'static str,
    stages: Vec<StageReport<'a>>,
}

async fn ready(State(state): State<Arc<AppState>>) -> Response {
    let failed = matches!(state.embedding, StageState::Failed)
        || matches!(state.reranking, StageState::Failed);
    let identities = state.identities();
    if failed || identities.is_empty() {
        return problem(StatusCode::SERVICE_UNAVAILABLE, "backend_not_ready", None);
    }
    let limits = &state.limits;
    let stages = identities
        .into_iter()
        .map(|(stage, identity)| StageReport {
            stage,
            model: &identity.model,
            backend: identity.backend,
            retrieval_model: identity.retrieval_model,
            dimensions: identity.dimensions,
            manifest_sha256: identity.manifest_sha256.as_ref().map(hex),
            limits: StageLimits {
                max_body_bytes: limits.max_body_bytes,
                max_items: limits.max_items,
                max_input_tokens: limits.max_input_tokens,
                max_batch_tokens: limits.max_batch_tokens,
            },
        })
        .collect();
    Json(Readiness {
        status: "ready",
        stages,
    })
    .into_response()
}

#[derive(Serialize)]
struct ModelCard<'a> {
    id: &'a str,
    object: &'static str,
    owned_by: &'static str,
    stage: Stage,
    backend: &'static str,
    retrieval_model: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    dimensions: Option<usize>,
}

#[derive(Serialize)]
struct ModelList<'a> {
    object: &'static str,
    data: Vec<ModelCard<'a>>,
}

async fn models(State(state): State<Arc<AppState>>) -> Response {
    let data = state
        .identities()
        .into_iter()
        .map(|(stage, identity)| ModelCard {
            id: &identity.model,
            object: "model",
            owned_by: "munarium-lens",
            stage,
            backend: identity.backend,
            retrieval_model: identity.retrieval_model,
            dimensions: identity.dimensions,
        })
        .collect();
    Json(ModelList {
        object: "list",
        data,
    })
    .into_response()
}

#[derive(Serialize)]
struct Usage {
    prompt_tokens: usize,
    total_tokens: usize,
}

impl Usage {
    fn tokens(count: usize) -> Self {
        Self {
            prompt_tokens: count,
            total_tokens: count,
        }
    }
}

#[derive(Serialize)]
struct EmbeddingRow {
    object: &'static str,
    index: usize,
    embedding: Vec<f32>,
}

#[derive(Serialize)]
struct EmbeddingResponse<'a> {
    object: &'static str,
    model: &'a str,
    data: Vec<EmbeddingRow>,
    usage: Usage,
}

#[derive(Serialize)]
struct RerankResponse<'a> {
    model: &'a str,
    results: Vec<RerankHit>,
    usage: Usage,
}

/// A content-free refusal before its stage is attached.
type Refusal = (StatusCode, &'static str);

const INFERENCE_FAILED: Refusal = (StatusCode::INTERNAL_SERVER_ERROR, "inference_failed");

fn refuse((status, code): Refusal, stage: Stage) -> Response {
    problem(status, code, Some(stage))
}

/// Check token bounds over per-item counts. Returns the total on success.
fn check_tokens(counts: &[usize], limits: &Limits) -> Result<usize, Refusal> {
    if counts.iter().any(|&count| count > limits.max_input_tokens) {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "input_too_long"));
    }
    let total = counts.iter().sum::<usize>();
    if total > limits.max_batch_tokens {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "batch_too_large"));
    }
    Ok(total)
}

/// Map a blocking task outcome to a result or a content-free refusal.
fn finish<T>(
    outcome: Result<Result<T, BackendError>, tokio::task::JoinError>,
) -> Result<T, Refusal> {
    match outcome {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(BackendError::Unavailable)) => {
            Err((StatusCode::SERVICE_UNAVAILABLE, "inference_unavailable"))
        }
        Err(_) => Err(INFERENCE_FAILED),
    }
}

async fn embed(
    State(state): State<Arc<AppState>>,
    request: Result<Json<EmbedRequest>, JsonRejection>,
) -> Response {
    let stage = Stage::Embedding;
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return invalid_json(rejection, stage),
    };
    if request.model.trim().is_empty() || request.input.is_empty() {
        return problem(StatusCode::BAD_REQUEST, "invalid_request", Some(stage));
    }
    let StageState::Ready { backend, admission } = &state.embedding else {
        return problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "inference_unavailable",
            Some(stage),
        );
    };
    let identity = backend.identity();
    if request.model != identity.model {
        return problem(StatusCode::NOT_FOUND, "model_not_found", Some(stage));
    }
    if request.input.len() > state.limits.max_items {
        return problem(StatusCode::PAYLOAD_TOO_LARGE, "too_many_items", Some(stage));
    }
    let counts: Vec<usize> = request
        .input
        .iter()
        .map(|input| backend.count_tokens(input))
        .collect();
    let total = match check_tokens(&counts, &state.limits) {
        Ok(total) => total,
        Err(refusal) => return refuse(refusal, stage),
    };
    let Ok(permit) = admission.admit().await else {
        return overloaded(stage);
    };
    let count = request.input.len();
    let worker = Arc::clone(backend);
    let outcome = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        worker.embed(&request.input)
    })
    .await;
    let vectors = match finish(outcome) {
        Ok(vectors) => vectors,
        Err(refusal) => return refuse(refusal, stage),
    };
    let Some(dimensions) = identity.dimensions else {
        return refuse(INFERENCE_FAILED, stage);
    };
    if !valid_vectors(&vectors, count, dimensions) {
        return refuse(INFERENCE_FAILED, stage);
    }
    Json(EmbeddingResponse {
        object: "list",
        model: &identity.model,
        data: vectors
            .into_iter()
            .enumerate()
            .map(|(index, embedding)| EmbeddingRow {
                object: "embedding",
                index,
                embedding,
            })
            .collect(),
        usage: Usage::tokens(total),
    })
    .into_response()
}

async fn rerank(
    State(state): State<Arc<AppState>>,
    request: Result<Json<RerankRequest>, JsonRejection>,
) -> Response {
    let stage = Stage::Reranking;
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return invalid_json(rejection, stage),
    };
    if request.model.trim().is_empty() || request.query.is_empty() || request.documents.is_empty() {
        return problem(StatusCode::BAD_REQUEST, "invalid_request", Some(stage));
    }
    let StageState::Ready { backend, admission } = &state.reranking else {
        return problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "inference_unavailable",
            Some(stage),
        );
    };
    let identity = backend.identity();
    if request.model != identity.model {
        return problem(StatusCode::NOT_FOUND, "model_not_found", Some(stage));
    }
    if request.documents.len() > state.limits.max_items {
        return problem(StatusCode::PAYLOAD_TOO_LARGE, "too_many_items", Some(stage));
    }
    let counts: Vec<usize> = request
        .documents
        .iter()
        .map(|document| backend.count_pair_tokens(&request.query, document))
        .collect();
    let total = match check_tokens(&counts, &state.limits) {
        Ok(total) => total,
        Err(refusal) => return refuse(refusal, stage),
    };
    let Ok(permit) = admission.admit().await else {
        return overloaded(stage);
    };
    let count = request.documents.len();
    let worker = Arc::clone(backend);
    let outcome = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        worker.score(&request.query, &request.documents)
    })
    .await;
    let scores = match finish(outcome) {
        Ok(scores) => scores,
        Err(refusal) => return refuse(refusal, stage),
    };
    if !valid_scores(&scores, count) {
        return refuse(INFERENCE_FAILED, stage);
    }
    Json(RerankResponse {
        model: &identity.model,
        results: backend::rank(&scores),
        usage: Usage::tokens(total),
    })
    .into_response()
}

async fn require_service_bearer(
    State(bearer): State<service_auth::Bearer>,
    request: Request,
    next: Next,
) -> Response {
    if bearer.admits(request.headers()) {
        return next.run(request).await;
    }
    let mut response = problem(StatusCode::UNAUTHORIZED, "service_auth_required", None);
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn router(state: Arc<AppState>, bearer: Option<service_auth::Bearer>) -> Router {
    let body_limit = state.limits.max_body_bytes;
    let service = Router::new()
        .route("/readyz", get(ready))
        .route("/v1/models", get(models))
        .route("/v1/embeddings", post(embed))
        .route("/v1/rerank", post(rerank))
        .layer(DefaultBodyLimit::max(body_limit));
    let service = match bearer {
        Some(bearer) => service.route_layer(middleware::from_fn_with_state(
            bearer,
            require_service_bearer,
        )),
        None => service,
    };
    service
        .route("/healthz", get(|| async { StatusCode::NO_CONTENT }))
        .with_state(state)
}

/// Serve the scaffold configuration: loopback only, both stages disabled.
pub async fn serve(
    listener: TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    serve_with(listener, &Config::default(), shutdown).await
}

/// Load and probe the configured stages, then serve until `shutdown`
/// completes. Accepted requests finish before this returns. The listener must
/// be on loopback unless a service bearer or the development override is
/// configured. Its address takes precedence over `config.listen`.
pub async fn serve_with(
    listener: TcpListener,
    config: &Config,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let address = listener.local_addr()?;
    let bearer = config
        .service_bearer_file
        .as_deref()
        .map(service_auth::Bearer::read)
        .transpose()?;
    if !address.ip().is_loopback() && bearer.is_none() && !config.allow_unauthenticated_non_loopback
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a non-loopback listener requires LENS_SERVICE_BEARER_FILE or LENS_ALLOW_UNAUTHENTICATED_NON_LOOPBACK=1",
        ));
    }
    eprintln!("Lens listening on {address}");
    let owned = config.clone();
    let state = tokio::task::spawn_blocking(move || AppState::from_config(&owned))
        .await
        .map_err(io::Error::other)?;
    let state = Arc::new(state);
    for (stage, state) in [
        ("embedding", state.embedding.label()),
        ("reranking", state.reranking.label()),
    ] {
        eprintln!("Lens {stage} stage: {state}");
    }
    for (_, identity) in state.identities() {
        if !identity.retrieval_model {
            eprintln!(
                "Lens serves {} from the {} backend, which is not a retrieval model",
                identity.model, identity.backend
            );
        }
    }
    axum::serve(listener, router(state, bearer))
        .with_graceful_shutdown(shutdown)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use std::time::Duration;

    struct Faulty {
        identity: ServedIdentity,
        rows: usize,
        value: f32,
    }

    impl EmbeddingBackend for Faulty {
        fn identity(&self) -> &ServedIdentity {
            &self.identity
        }
        fn count_tokens(&self, _: &str) -> usize {
            1
        }
        fn embed(&self, _: &[String]) -> Result<Vec<Vec<f32>>, BackendError> {
            Ok(vec![vec![self.value; 2]; self.rows])
        }
    }

    impl RerankingBackend for Faulty {
        fn identity(&self) -> &ServedIdentity {
            &self.identity
        }
        fn count_pair_tokens(&self, _: &str, _: &str) -> usize {
            1
        }
        fn score(&self, _: &str, _: &[String]) -> Result<Vec<f32>, BackendError> {
            if self.rows == usize::MAX {
                return Err(BackendError::Unavailable);
            }
            Ok(vec![self.value; self.rows])
        }
    }

    fn faulty(rows: usize, value: f32, max_in_flight: usize) -> Arc<AppState> {
        let backend = Arc::new(Faulty {
            identity: ServedIdentity {
                model: "fixture-model".to_owned(),
                backend: "test",
                retrieval_model: false,
                dimensions: Some(2),
                manifest_sha256: Some([0xab; 32]),
            },
            rows,
            value,
        });
        let admission = || Admission::new(max_in_flight, 0, Duration::from_millis(10));
        Arc::new(AppState {
            embedding: StageState::Ready {
                backend: backend.clone(),
                admission: admission(),
            },
            reranking: StageState::Ready {
                backend,
                admission: admission(),
            },
            limits: Limits::default(),
        })
    }

    async fn parts(response: Response) -> (StatusCode, Option<String>, String) {
        let status = response.status();
        let retry = response
            .headers()
            .get(header::RETRY_AFTER)
            .map(|value| value.to_str().unwrap().to_owned());
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, retry, String::from_utf8(body.to_vec()).unwrap())
    }

    fn embed_request() -> Result<Json<EmbedRequest>, JsonRejection> {
        Ok(Json(EmbedRequest {
            model: "fixture-model".to_owned(),
            input: vec!["synthetic".to_owned(), "inputs".to_owned()],
        }))
    }

    fn rerank_request() -> Result<Json<RerankRequest>, JsonRejection> {
        Ok(Json(RerankRequest {
            model: "fixture-model".to_owned(),
            query: "synthetic".to_owned(),
            documents: vec!["a".to_owned(), "b".to_owned()],
        }))
    }

    #[tokio::test]
    async fn refuses_backend_output_with_wrong_count_or_nonfinite_values() {
        for state in [faulty(1, 0.5, 1), faulty(2, f32::NAN, 1)] {
            let (status, _, body) = parts(embed(State(state.clone()), embed_request()).await).await;
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(body, r#"{"code":"inference_failed","stage":"embedding"}"#);
            let (status, _, body) = parts(rerank(State(state), rerank_request()).await).await;
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(body, r#"{"code":"inference_failed","stage":"reranking"}"#);
        }
        let (status, _, body) = parts(embed(State(faulty(2, 0.5, 1)), embed_request()).await).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains(r#""index":1"#));
    }

    #[tokio::test]
    async fn maps_backend_unavailability_to_a_typed_refusal() {
        let state = faulty(usize::MAX, 0.5, 1);
        let (status, _, body) = parts(rerank(State(state), rerank_request()).await).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            body,
            r#"{"code":"inference_unavailable","stage":"reranking"}"#
        );
    }

    #[tokio::test]
    async fn refuses_overload_before_dispatch_with_retry_guidance() {
        let state = faulty(2, 0.5, 1);
        let StageState::Ready { admission, .. } = &state.embedding else {
            unreachable!();
        };
        let held = admission.admit().await.unwrap();
        let (status, retry, body) = parts(embed(State(state.clone()), embed_request()).await).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(retry.as_deref(), Some("1"));
        assert_eq!(body, r#"{"code":"overloaded","stage":"embedding"}"#);
        // The reranking stage has its own capacity.
        let (status, _, _) = parts(rerank(State(state.clone()), rerank_request()).await).await;
        assert_eq!(status, StatusCode::OK);
        drop(held);
        let (status, _, _) = parts(embed(State(state), embed_request()).await).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn reports_a_manifest_digest_when_the_backend_has_one() {
        let (status, _, body) = parts(ready(State(faulty(2, 0.5, 1))).await).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains(&format!(r#""manifest_sha256":"{}""#, "ab".repeat(32))));
    }

    #[cfg(all(feature = "gte", feature = "fetch"))]
    fn gte_config(
        artifacts: StageArtifacts,
        bundle: Option<StageBundle>,
        cache: Option<&std::path::Path>,
    ) -> Config {
        Config {
            embedding: StageBackend::Gte,
            embedding_artifacts: Some(artifacts),
            embedding_bundle: bundle,
            model_cache: cache.map(|directory| ModelCache {
                directory: directory.to_owned(),
                file_timeout: Duration::from_secs(30),
                proxy: None,
            }),
            ..Config::default()
        }
    }

    #[cfg(all(feature = "gte", feature = "fetch"))]
    #[test]
    fn without_bundle_settings_startup_makes_no_connection() {
        use crate::fetch::tests::{Reply, TestServer, UseEndpoints, requests};
        let (hf, gh) = (TestServer::start(), TestServer::start());
        hf.route("/", Reply::Status(200));
        let _endpoints = UseEndpoints::new(
            format!("{}/hf", hf.origin()),
            format!("{}/gh/", gh.origin()),
        );
        let missing = std::env::temp_dir().join("munarium-lens-test-missing-artifacts");
        let config = gte_config(
            StageArtifacts {
                directory: missing,
                manifest_sha256: [7; 32],
            },
            None,
            None,
        );
        let before = requests();
        let state = AppState::from_config(&config);
        assert!(matches!(state.embedding, StageState::Failed));
        assert_eq!(requests(), before);
        assert!(hf.hits().is_empty() && gh.hits().is_empty());
    }

    #[cfg(all(feature = "gte", feature = "fetch"))]
    #[test]
    fn mismatched_bundle_does_not_fetch() {
        use crate::fetch::tests::{BUNDLE, REVISION, TestServer, UseEndpoints};
        use crate::manifest::tests::Scratch;
        let (hf, gh) = (TestServer::start(), TestServer::start());
        let _endpoints = UseEndpoints::new(
            format!("{}/hf", hf.origin()),
            format!("{}/gh/", gh.origin()),
        );
        let cache = Scratch::new();
        let config = gte_config(
            StageArtifacts {
                directory: cache.0.join(BUNDLE),
                manifest_sha256: [7; 32],
            },
            Some(StageBundle {
                bundle: BUNDLE.to_owned(),
                revision: REVISION.to_owned(),
            }),
            Some(&cache.0),
        );
        let state = AppState::from_config(&config);
        assert!(matches!(state.embedding, StageState::Failed));
        assert!(hf.hits().is_empty() && gh.hits().is_empty());
    }

    #[cfg(feature = "gte")]
    #[test]
    fn device_selection_resolves_the_matching_verified_bundle() {
        for embedding in [true, false] {
            let original = gte::pin(embedding, Device::Cuda);
            let request = StageBundle {
                bundle: original.0.into(),
                revision: original.2.into(),
            };
            let artifacts = StageArtifacts {
                directory: "unused".into(),
                manifest_sha256: manifest::sha256(original.1),
            };
            let cache = ModelCache {
                directory: "cache".into(),
                file_timeout: Duration::from_secs(1),
                proxy: None,
            };
            for device in [Device::Cpu, Device::Cuda] {
                let expected = gte::pin(embedding, device);
                let (bundle, resolved) =
                    select_gte_bundle(embedding, device, &request, &artifacts, &cache).unwrap();
                assert_eq!(bundle.bundle, expected.0);
                assert_eq!(resolved.manifest_sha256, manifest::sha256(expected.1));
                assert_eq!(resolved.directory, cache.directory.join(expected.0));
            }
            let bad = StageArtifacts {
                manifest_sha256: [0; 32],
                ..artifacts
            };
            assert!(select_gte_bundle(embedding, Device::Cpu, &request, &bad, &cache).is_none());
        }
    }

    #[cfg(all(feature = "gte", feature = "fetch"))]
    #[tokio::test]
    async fn a_stage_with_a_bundle_fetches_at_startup_and_stays_failed_until_verified() {
        use crate::fetch::tests::{
            BUNDLE, Bundle, REVISION, TestServer, UseEndpoints, hf_path, serve_hf,
        };
        use crate::manifest::tests::Scratch;
        let bundle = Bundle::new(&[
            ("config.json", b"{}"),
            ("tokenizer.json", b"{}"),
            ("model.onnx", b"not weights"),
        ]);
        let pin = bundle.pin();
        let (hf, gh) = (TestServer::start(), TestServer::start());
        let _endpoints = UseEndpoints::new(
            format!("{}/hf", hf.origin()),
            format!("{}/gh/", gh.origin()),
        );
        let cache = Scratch::new();
        let stage_bundle = StageBundle {
            bundle: BUNDLE.to_owned(),
            revision: REVISION.to_owned(),
        };
        let artifacts = StageArtifacts {
            directory: cache.0.join(BUNDLE),
            manifest_sha256: pin.manifest_sha256,
        };
        let config = gte_config(artifacts, Some(stage_bundle), Some(&cache.0));
        let load = || {
            let artifacts = config.embedding_artifacts.as_ref().unwrap();
            load_stage::<()>(
                "embedding",
                &config,
                config.embedding_bundle.as_ref(),
                artifacts,
                || {
                    if artifacts.directory.join("model.onnx").exists() {
                        Err(manifest::ArtifactError::LoadFailed)
                    } else {
                        Err(manifest::ArtifactError::ManifestUnreadable)
                    }
                },
            )
        };
        // A missing source leaves the stage failed. A fetched synthetic bundle
        // is verified, but its mock model still fails to load.
        assert!(load().is_none());
        let state = Arc::new(AppState::from_config(&config));
        let (status, _, _) = parts(ready(State(state)).await).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        serve_hf(&hf, &bundle);
        assert!(load().is_none());
        assert!(hf.hits().contains(&hf_path("model.onnx")));
        assert_eq!(
            std::fs::read(cache.0.join(BUNDLE).join("model.onnx")).unwrap(),
            b"not weights"
        );
        assert!(
            gh.hits()
                .iter()
                .all(|hit| hit.contains("lens-manifest.json"))
        );
    }

    #[cfg(feature = "gte")]
    #[test]
    fn mounted_precision_must_match_resolved_device() {
        for embedding in [true, false] {
            let int8 = manifest::sha256(gte::pin(embedding, Device::Cpu).1);
            let f16 = manifest::sha256(gte::pin(embedding, Device::Cuda).1);
            assert!(mounted_precision_matches(embedding, Device::Cpu, &int8));
            assert!(mounted_precision_matches(embedding, Device::Cuda, &f16));
            assert!(!mounted_precision_matches(embedding, Device::Cuda, &int8));
            assert!(!mounted_precision_matches(embedding, Device::Cpu, &f16));
        }
    }

    #[tokio::test]
    async fn cuda_request_fails_readiness_without_cpu_fallback() {
        let config = Config {
            device: Device::Cuda,
            embedding: StageBackend::Reference,
            ..Config::default()
        };
        let state = Arc::new(AppState::from_config(&config));
        assert!(matches!(state.embedding, StageState::Failed));
        let (status, _, body) = parts(ready(State(state)).await).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(!body.contains("cuda"));
    }

    #[cfg(feature = "gte")]
    #[tokio::test]
    async fn gte_without_artifacts_fails_readiness_on_cpu() {
        for device in [Device::Auto, Device::Cpu] {
            let config = Config {
                device,
                embedding: StageBackend::Gte,
                ..Config::default()
            };
            let state = Arc::new(AppState::from_config(&config));
            assert!(matches!(state.embedding, StageState::Failed));
            let (status, _, _) = parts(ready(State(state)).await).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        }
    }

    #[test]
    fn startup_probes_reject_invalid_backends() {
        let state = faulty(1, 0.5, 1);
        let StageState::Ready { backend, .. } = &state.embedding else {
            unreachable!();
        };
        assert!(!probe_embedding(backend.as_ref()));
        let nan = faulty(2, f32::INFINITY, 1);
        let StageState::Ready { backend, .. } = &nan.reranking else {
            unreachable!();
        };
        assert!(!probe_reranking(backend.as_ref()));
        let good = faulty(2, 0.5, 1);
        let StageState::Ready { backend, .. } = &good.embedding else {
            unreachable!();
        };
        assert!(probe_embedding(backend.as_ref()));
    }
}
