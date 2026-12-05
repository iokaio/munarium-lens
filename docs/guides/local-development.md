# Run Lens locally

Install [rustup](https://rustup.rs/) and run these commands from the checkout.
Rustup uses the pinned toolchain from `rust-toolchain.toml`. The first build
can fetch compiler components and crates. Once cached, the tests run offline
without model weights, GPU, credentials or Server.

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --offline
cargo build --locked --offline
```

To check the feature graphs as well, repeat the clippy and test commands with
`--features fetch`. The
fetcher's tests use a local in-process HTTP server on `127.0.0.1` and never
contact Hugging Face or GitHub. With [cargo-deny](https://github.com/EmbarkStudios/cargo-deny)
installed, `cargo deny check` and `cargo deny --all-features check` apply the
license, advisory, ban and source policy in [`deny.toml`](../../deny.toml),
as the advisory supply-chain workflow does.

## Default: both stages disabled

`cargo run --locked --offline` starts on `127.0.0.1:8787` with no backend.
In a second terminal, use the executable `curl` (`curl.exe` on Windows).

```sh
curl -i http://127.0.0.1:8787/healthz
curl -i http://127.0.0.1:8787/readyz
curl -i http://127.0.0.1:8787/v1/models
curl -i -H "Content-Type: application/json" --data-binary @tests/fixtures/embed.json http://127.0.0.1:8787/v1/embeddings
```

Liveness returns HTTP 204. Readiness returns HTTP 503 with
`{"code":"backend_not_ready"}` and discovery returns an empty list. Each
inference call returns HTTP 503 with `{"code":"inference_unavailable","stage":"embedding"}`
or the `reranking` equivalent. Stop the process with Ctrl+C.

## Reference backend

The reference backend is deterministic and **not a retrieval model**. Use it
for tests and protocol checks only. Set the variables for the current shell
(PowerShell: `$env:LENS_EMBEDDING_BACKEND = "reference"`), then run Lens:

```sh
LENS_EMBEDDING_BACKEND=reference LENS_RERANKING_BACKEND=reference cargo run --locked --offline
curl -s http://127.0.0.1:8787/readyz
curl -s http://127.0.0.1:8787/v1/models
curl -s -H "Content-Type: application/json" --data-binary @tests/fixtures/reference-embed.json http://127.0.0.1:8787/v1/embeddings
curl -s -H "Content-Type: application/json" --data-binary @tests/fixtures/reference-rerank.json http://127.0.0.1:8787/v1/rerank
```

Readiness returns HTTP 200 with each stage's served model, `"backend":"reference"`,
`"retrieval_model":false`, the embedding dimension and the request limits.
The rerank fixture returns `{"model":"lens-reference/rerank-v1","results":[{"index":1,"relevance_score":0.6},{"index":0,"relevance_score":0.0}],"usage":{"prompt_tokens":18,"total_tokens":18}}`.
The [endpoint profile](../design/endpoint-profile.md#lens-1-implemented-profile-clarifications-proposed)
lists every refusal code and the order of checks.

| Variable | Default | Meaning |
|---|---|---|
| `LENS_HOST`, `LENS_PORT` | `127.0.0.1`, `8787` | Listener address. A non-loopback host needs the service bearer or the development override. |
| `LENS_SERVICE_BEARER_FILE` | unset | Path to the pool credential, 64 lowercase hexadecimal characters with an optional final newline. Protects inference, discovery and readiness. [Service authentication](../ops/serving.md#service-authentication) |
| `LENS_ALLOW_UNAUTHENTICATED_NON_LOOPBACK` | `0` | `1` permits an unauthenticated non-loopback listener for an isolated container network. A configured service bearer still applies. |
| `LENS_DEVICE` | `auto` | `auto`, `cpu`, or `cuda`. Auto selects CUDA only after its provider and startup probe succeed, otherwise CPU. CPU requires INT8; CUDA requires FP16 and never falls back when explicitly requested. Both gte paths are currently unavailable. |
| `LENS_EMBEDDING_BACKEND`, `LENS_RERANKING_BACKEND` | `disabled` | `disabled`, `reference`, or `gte`. |
| `LENS_EMBEDDING_ARTIFACTS`, `LENS_RERANKING_ARTIFACTS` | unset | Artifact directory of a `gte` stage. |
| `LENS_EMBEDDING_MANIFEST_SHA256`, `LENS_RERANKING_MANIFEST_SHA256` | unset | Expected SHA-256 of that directory's `lens-manifest.json`. |
| `LENS_EMBEDDING_BUNDLE`, `LENS_RERANKING_BUNDLE` | unset | `fetch` builds: bundle fetched for a `gte` stage at startup. Replaces `LENS_*_ARTIFACTS`. |
| `LENS_EMBEDDING_BUNDLE_REVISION`, `LENS_RERANKING_BUNDLE_REVISION` | unset | Pinned Hugging Face commit of that bundle, 40 lowercase hex characters. |
| `LENS_MODEL_CACHE_DIR` | unset | Writable directory that fetched bundles go into, outside any Lens checkout. Required with a bundle. |
| `LENS_MODEL_FETCH_TIMEOUT_SECS` | `3600` | Total time allowed to download one file, 1–86400. Only with a bundle. |
| `LENS_REFERENCE_DIMENSIONS` | `1024` | Reference embedding dimension, 1–4096. Part of the served name. |
| `LENS_MAX_BODY_BYTES` | `262144` | Largest request body. |
| `LENS_MAX_ITEMS` | `64` | Most embedding inputs or rerank documents per request. |
| `LENS_MAX_INPUT_TOKENS` | `512` | Most tokens per input or per query and document pair. |
| `LENS_MAX_BATCH_TOKENS` | `16384` | Most tokens per request. |
| `LENS_MAX_IN_FLIGHT`, `LENS_MAX_QUEUE`, `LENS_QUEUE_TIMEOUT_MS` | `4`, `16`, `1000` | Per-stage execution slots, queue places and queue wait before `overloaded`. |

The defaults are placeholders for local checks, not measured capacity. An
invalid value stops startup with a message naming the variable.

CUDA support through ONNX Runtime is approved but not implemented. The
candidate ONNX Runtime 1.24.x GPU distribution requires CUDA 12.8 or newer
within the CUDA 12 family and cuDNN 9.x; final versions and native-library
pins will be documented when the official artifacts are available. See the
[ONNX Runtime CUDA requirements](https://onnxruntime.ai/docs/execution-providers/CUDA-ExecutionProvider.html).

## gte models

Once the pending backend is implemented, set `LENS_EMBEDDING_BACKEND=gte` and
`LENS_RERANKING_BACKEND=gte` and provide verified directories and manifest
digests for each stage. The earlier FP16
[manifests](../design/gte-manifests) name `gte-modernbert-base-f16` and
`gte-reranker-modernbert-base-f16`; their SHA-256 values and full upstream
revisions are in the [runtime page](../design/model-runtime.md#model-pair-candidates).
No instructions are added; Server must send plain query and passage text.
The embedder uses CLS pooling followed by L2 normalization. The reranker
returns its raw logit, with higher scores indicating relevance.

The accepted next runtime selects INT8 on CPU and FP16 on CUDA. Separate
INT8 manifests and fetch pins are available for preparation, but the current
tract backend cannot yet serve INT8. Gte stages fail readiness before loading
or fetching under auto and CPU, and explicit CUDA fails readiness, until the
`ort` backend is implemented.
The preparatory INT8 manifest SHA-256 values are
`d38cf053382984c960f6a84f682aa459874bb0c16b6b2ee07b29e5f35b4bcfec`
for `gte-modernbert-base-int8` and
`bf99621dd98dfe9295b3d630c7dbe9b1905e4d23b93ed367e9c391a071f02174`
for `gte-reranker-modernbert-base-int8`.

Both configs permit 8,192 positions. `LENS_MAX_INPUT_TOKENS` defaults to 512,
and a value above the model's limit prevents loading. Embedding input over
that limit is refused. Rerank pairs are truncated at the configured limit
(including special tokens), dropping the right tail of the longer side first;
admission and usage count the resulting tokens. Batches retain the existing
item, body and total-token limits.

## Fetching and offline use

The optional `fetch` feature can populate an operator-owned cache. This manual
command fetches the explicitly named precision; automatic selection at startup
is pending. Example:

```sh
cargo build --locked --release --features fetch
munarium-lens fetch --bundle gte-reranker-modernbert-base-f16 \
  --revision f7481e6055501a30fb19d090657df9ec1f79ab2c \
  --manifest-sha256 b99837360a1857814bb5814983cd1d8e22452707a3be50fad6d8a75d67387229 \
  --cache-dir /srv/lens-cache
```

For the embedder use `gte-modernbert-base-f16`, revision
`e7f32e3c00f91d699e8c43b53106206bcc72bb22`, and digest
`fdb767e69de6b68aa43cc34d130432e7bca0120b19b16bcc64ec16c88470c5c9`.
A `fetch` build can instead set the corresponding `LENS_*_BUNDLE`,
`LENS_*_BUNDLE_REVISION`, manifest digest and `LENS_MODEL_CACHE_DIR` for
startup fetching. With no bundle setting no outbound request occurs. The
fetcher uses HTTPS, fixed sources and allowlisted redirects; proxy settings
change the route, not the target. Store weights outside the checkout.

For the gte pins, Lens verifies its embedded manifest against the supplied
digest before fetching only listed files from the fixed upstream repository.
It follows HTTPS redirects only to `huggingface.co` and subdomains of
`cdn.hf.co`. Other bundle pins use the fixed Munarium Hugging Face repository
and GitHub release backup; their redirect hosts are `huggingface.co`,
`cdn.hf.co` subdomains, `github.com` and `release-assets.githubusercontent.com`.
The default timeout is 3,600 seconds per file. Downloads use temporary files,
check size and SHA-256 before renaming, then verify the complete directory.
An existing verified cache needs no connection. The standard `HTTPS_PROXY`
and `NO_PROXY` settings control the transport route; proxy credentials are not
logged. The importer, available with `fetch`, installs a predownloaded bundle
without network access:

```sh
munarium-lens import /srv/downloaded-bundle /srv/lens-cache <manifest-sha256>
```

The importer will not replace an invalid existing cache directory. Keep mounts
read-only for serving when using `LENS_*_ARTIFACTS` and protect service
credentials as described in the [serving guide](../ops/serving.md).

Alternatively, download the upstream files at the pinned revisions into
separate directories, copy the checked-in manifest to each directory as
`lens-manifest.json`, and configure `LENS_*_ARTIFACTS` and its digest. Lens
checks every listed file before loading. The ignored real-weight test uses
`LENS_GTE_TEST_DIR` pointing at a directory containing `gte-embedding` and
`gte-reranker` subdirectories with those manifests and files.

The Dockerfile's default image includes `gte`; `--build-arg LENS_FEATURES=fetch`
adds the fetcher. No image contains weights. The default listener and stages
remain disabled as described above; use the [service bearer](../ops/serving.md#service-authentication)
when exposing the service beyond loopback.
