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
| `LENS_DEVICE` | `auto` | `auto`, `cpu`, or `cuda`. Auto selects CUDA only after its provider and startup probe succeed, otherwise CPU. CPU uses INT8; CUDA requires FP16 and never falls back when explicitly requested. CUDA is not yet qualified. |
| `LENS_EMBEDDING_BACKEND`, `LENS_RERANKING_BACKEND` | `disabled` | `disabled`, `reference`, or `gte`. |
| `LENS_EMBEDDING_ARTIFACTS`, `LENS_RERANKING_ARTIFACTS` | unset | Artifact directory of a `gte` stage. |
| `LENS_EMBEDDING_MANIFEST_SHA256`, `LENS_RERANKING_MANIFEST_SHA256` | unset | Expected SHA-256 of that directory's `lens-manifest.json`. |
| `LENS_EMBEDDING_BUNDLE`, `LENS_RERANKING_BUNDLE` | unset | `fetch` builds: bundle fetched for a `gte` stage at startup. Replaces `LENS_*_ARTIFACTS`. |
| `LENS_EMBEDDING_BUNDLE_REVISION`, `LENS_RERANKING_BUNDLE_REVISION` | unset | Pinned Hugging Face commit of that bundle, 40 lowercase hex characters. |
| `LENS_MODEL_CACHE_DIR` | unset | Writable directory that fetched bundles go into, outside any Lens checkout. Required with a bundle. |
| `LENS_MODEL_FETCH_TIMEOUT_SECS` | `3600` | Total time allowed to download one file, 1â€“86400. Only with a bundle. |
| `LENS_REFERENCE_DIMENSIONS` | `1024` | Reference embedding dimension, 1â€“4096. Part of the served name. |
| `LENS_MAX_BODY_BYTES` | `262144` | Largest request body. |
| `LENS_MAX_ITEMS` | `64` | Most embedding inputs or rerank documents per request. |
| `LENS_MAX_INPUT_TOKENS` | `512` | Most tokens per input or per query and document pair. |
| `LENS_MAX_BATCH_TOKENS` | `16384` | Most tokens per request. |
| `LENS_MAX_IN_FLIGHT`, `LENS_MAX_QUEUE`, `LENS_QUEUE_TIMEOUT_MS` | `4`, `16`, `1000` | Per-stage execution slots, queue places and queue wait before `overloaded`. |

The defaults are placeholders for local checks, not measured capacity. An
invalid value stops startup with a message naming the variable.

For a bare CPU binary, run `python scripts/onnxruntime_package.py --kind cpu
--platform win-x64 --output <binary-directory> --verify-signature` on Windows;
use `linux-x64` or `linux-arm64` on Linux. The installer downloads and checks
the pinned Microsoft NuGet package before extracting the library and notices.
The optional signature check requires the .NET SDK. No runtime download occurs.
The Linux x86_64 CUDA build uses the nuget.org GPU package and requires CUDA
13 and cuDNN 9. NVIDIA's CUDA 13.0.2 release notes list Linux driver
580.95.05 or newer for that toolkit; the CUDA 13 family supports the 580
driver branch under minor-version compatibility. Use a Turing (compute 7.5)
or newer GPU. Windows CUDA binaries are not currently packaged. See the
[NVIDIA release notes](https://docs.nvidia.com/cuda/archive/13.0.2/cuda-toolkit-release-notes/index.html).
The pinned CUDA container uses CUDA 13.0.2 and cuDNN 9.14.0.64.
The CUDA provider is required and probed before selection. ONNX Runtime may
assign individual graph nodes to its CPU execution provider; Lens logs this
at startup. An unavailable CUDA provider never silently changes an explicit
`cuda` request into a CPU model.

## gte models

Set `LENS_EMBEDDING_BACKEND=gte` and
`LENS_RERANKING_BACKEND=gte` and provide verified directories and manifest
digests for each stage. The earlier FP16
[manifests](../design/gte-manifests) name `gte-modernbert-base-f16` and
`gte-reranker-modernbert-base-f16`; their SHA-256 values and full upstream
revisions are in the [runtime page](../design/model-runtime.md#model-pair-candidates).
No instructions are added; Server must send plain query and passage text.
The embedder uses CLS pooling followed by L2 normalization. The reranker
returns its raw logit, with higher scores indicating relevance.

CPU uses INT8 and CUDA uses FP16. With `LENS_*_ARTIFACTS`, mount the precision and manifest digest matching the resolved device: INT8 for CPU or FP16 for CUDA. An auto-selected GPU requires FP16 artifacts; a mismatch leaves the stage unready. These variables accept one directory per stage, not both precisions. The INT8 manifest SHA-256 values are
`b41f0bd7c062df1f090e22bc061c5dbc69b4e456bbcb79e9a2fb4c84e94175bf`
for `gte-modernbert-base-int8` and
`8665c2bdfcfeb500953dc12592b7edc913b574a891994d14c2d2d0f4cd1c1cde`
for `gte-reranker-modernbert-base-int8`.

Known limitation: on five synthetic inputs INT8 embedding cosine agreement
with FP32 ranged from 0.95860 to 0.98377. On the authored dense-retrieval
pilot INT8 nDCG@10 was 0.90465 docs / 0.91796 code, versus FP32 0.90528 /
0.93516. See the [evaluation](../design/reranker-eval.md).

Both configs permit 8,192 positions. `LENS_MAX_INPUT_TOKENS` defaults to 512,
and values below 3 or above the model's limit prevent loading. Embedding inputs
and rerank pairs over the configured limit, including special tokens, are refused
with `input_too_long`; neither is truncated. Batches retain the existing
item, body and total-token limits.

## Fetching and offline use

The optional `fetch` feature can populate an operator-owned cache. This manual
command fetches the explicitly named precision. Example:

```sh
cargo build --locked --release --features fetch
munarium-lens fetch --bundle gte-reranker-modernbert-base-int8 \
  --revision f7481e6055501a30fb19d090657df9ec1f79ab2c \
  --manifest-sha256 8665c2bdfcfeb500953dc12592b7edc913b574a891994d14c2d2d0f4cd1c1cde \
  --cache-dir /srv/lens-cache
```

For the embedder use `gte-modernbert-base-int8`, revision
`e7f32e3c00f91d699e8c43b53106206bcc72bb22`, and digest
`b41f0bd7c062df1f090e22bc061c5dbc69b4e456bbcb79e9a2fb4c84e94175bf`.
A `fetch` build can instead set the corresponding `LENS_*_BUNDLE`,
`LENS_*_BUNDLE_REVISION`, manifest digest and `LENS_MODEL_CACHE_DIR` for
startup fetching. With no bundle setting no outbound request occurs. The
configured gte bundle and digest must identify a pinned precision; Lens then
uses the selected device's corresponding compiled-in pin and cache directory.
The fetcher uses HTTPS, fixed sources and allowlisted redirects; proxy settings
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
`gte-reranker` subdirectories with the INT8 manifests and files. Place the
verified native library beside the test executable as well. The test requires
embedding cosine above 0.95 versus FP32 and reranker logit agreement within
0.02 of the architecture-specific INT8 reference. The arm64 reference was
recorded under emulation; native arm64 qualification is still required.

The Dockerfile's default image includes `gte`; `--build-arg LENS_FEATURES=fetch`
adds the fetcher. No image contains weights. The default listener and stages
remain disabled as described above; use the [service bearer](../ops/serving.md#service-authentication)
when exposing the service beyond loopback.

For the CUDA image with `--gpus all`, mount each stage's FP16 bundle read-only
and set its `LENS_*_ARTIFACTS` and `LENS_*_MANIFEST_SHA256` to that bundle and
its FP16 digest from the runtime page. With no GPU, auto mode needs INT8 mounts
instead, or use configured fetch bundles to resolve the precision at startup.

Before building an image, place the verified NuGet package in the build context:
run `python scripts/onnxruntime_package.py --kind cpu --platform linux-x64 --output /tmp/lens-ort --verify-signature --save-package ort-package.nupkg` for the CPU image. For the CUDA image, use `--kind cuda` with the same platform and output options. The Dockerfile verifies the package digest again before extraction. Remove the local package after the build.
