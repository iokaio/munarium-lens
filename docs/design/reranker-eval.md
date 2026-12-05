# Compact cross-encoder rerankers: evaluation (experimental)

Historical pilot on branch `exp/reranker-eval`; see the [decision](decisions.md) for the accepted model and current support. Every number below is a
**CPU-indicative pilot** on authored, non-held-out queries. None of it is
qualification evidence (LENS-2, LENS-3 and I3 remain the qualification path).

## Backends

At evaluation time, the cargo feature `cross-encoder` was opt-in. Set
`LENS_RERANKING_BACKEND=cross-encoder`. Reranking only; embedding is refused.
Weights load only from an operator directory verified against a SHA-256
manifest (`LENS_RERANKING_MANIFEST_SHA256`). The wire contract is unchanged
(`/v1/rerank`, `/readyz`, `/v1/models`). Dispatch is on `architectures[0]`.
Each pair is scored alone (no padding). The score is the raw single-label
logit: higher is more relevant, scale differs per model, and scores are only
comparable within one response. The Server rerank instruction must be empty.

| Model | Served name | Architecture | Max positions | Score | Pinned revision |
|---|---|---|---|---|---|
| mxbai-rerank-xsmall-v1 | `mxbai-rerank-xsmall-v1-f32` | DebertaV2 | 512 | logit | `b5c6e9da73abc3711f593f705371cdbe9e0fe422` |
| gte-reranker-modernbert-base | `gte-reranker-modernbert-base-f32` | ModernBert | 8192 | logit | `f7481e6055501a30fb19d090657df9ec1f79ab2c` |
| ms-marco-MiniLM-L6-v2 | `ms-marco-minilm-l6-v2-f32` | Bert (pooler + linear head added in Lens) | 512 | logit | `233902d25c440f23af6f7d6e94d2946bac0bee0a` |

Manifest SHA-256 values: mxbai `db8b8975…15dbe`, gte `982524e3…c3072`,
MiniLM `5bcf6b13…67eb`; the gte and mxbai manifests are in
`docs/design/reranker-eval-manifests/`.

At evaluation time, pairs were truncated to the model's `max_position_embeddings`
(`LongestFirst`), dropping the tail silently. `LENS_MAX_INPUT_TOKENS`
defaults to 512 and is refused at load if above the model's positions.

**Licence:** MiniLM was trained on MS MARCO, whose terms are non-commercial
research. It is an evaluation baseline only; a licence review is required
before it could ship. The later maintainer decision records the gte licence and pending provenance review.

Candle 0.11.1 gaps worked around: `ModernBertForSequenceClassification`
applies softmax and keeps its head private (Lens builds its own head); Candle's
`Config` drops `classifier_config` (Lens reads `classifier_pooling` from raw
JSON); DeBERTa has `todo!()` for `z_steps > 1`; `prepare_4d_attention_mask`
hard-codes F32. Real-weight Lens logits match the Transformers reference to
about 1e-6 on the model-card examples (ignored tests,
`LENS_CROSS_ENCODER_TEST_DIR`).

## Method

- Fixture: the public I3 pilot fixture at Server commit `903f9932…`, read with
  `git show` (read-only). 70 queries: 36 documentation, 34 source.
- Corpus: fixture globs applied; `i3_*` files excluded; CRLF normalised.
- Candidates: a deterministic BM25 (k1 1.2, b 0.75, lowercase `[a-z0-9]+`
  tokens, underscores split), **not** Server retrieval. Chunks follow a port of
  the Server's `para@1` (800 chars).
- Protocol `chunk`: top 20 chunks per query, all 70 queries. Metrics are
  computed on files (distinct paths in first-occurrence order), graded nDCG@10,
  MRR@10, recall@10.
- Protocol `file8k`: top 20 whole files cut to 8,192 bytes, **one query per
  family** (latency/truncation probe; anecdotal).
- Qwen3 gets `<Instruct>: … <Query>: …` with the instruction "Given a web
  search query, retrieve relevant passages that answer the query"; the
  cross-encoders get the plain query. `LENS_MAX_INPUT_TOKENS`: 4096 (Qwen3,
  gte), 512 (mxbai, MiniLM).
- Harness: `scripts/rerank_eval.py` starts the real binary on loopback and
  posts to `/v1/rerank`. Load time is time to `/readyz`; peak RSS is the
  process peak working set. One warm-up request; per-pair = request / 20.
- Host: Windows, CPU, FP32, shared with other activity.

## Results (CPU-indicative pilot)

nDCG@10 / MRR@10 / recall@10, `chunk` protocol:

| Arm | Documentation (n=36) | Source (n=34) |
|---|---|---|
| No rerank (BM25) | 0.873 / 0.854 / 0.963 | 0.951 / 0.956 / 1.000 |
| Qwen3-Reranker-0.6B | 0.930 / 0.944 / 0.972 | 0.976 / 0.985 / 1.000 |
| mxbai-xsmall | 0.914 / 0.935 / 0.972 | 0.970 / 0.985 / 1.000 |
| gte-modernbert | 0.919 / 0.926 / 0.986 | 0.975 / 0.985 / 1.000 |
| MiniLM-L6 | 0.904 / 0.896 / 0.986 | 0.972 / 0.985 / 1.000 |

All rerankers improve on BM25 for documentation; source is near ceiling. With
34–36 queries the differences between rerankers are not significant.

`file8k` (n=1 per family, anecdotal) docs nDCG / recall: BM25 0.596 / 1.0;
Qwen3 0.983 / 1.0; mxbai 0.726 / 0.333; gte 0.830 / 0.667; MiniLM 0.726 /
0.333. All arms 1.0 on source. The 512-token models cut most of an 8 KiB
document, which explains their drop; chunks (about 200 tokens) avoid this.

Latency, `chunk` protocol (request of 20 pairs):

| Arm | Request p50 / p95 | Pair p50 / p95 | Load | Peak RSS |
|---|---|---|---|---|
| Qwen3 | 37.9 / 142.2 s | 1,895 / 7,108 ms | 10.2 s | 3.64 GB |
| mxbai | 6.84 / 10.27 s | 348 / 513 ms | 1.6 s | 537 MB |
| gte | 8.79 / 12.0 s | 441 / 600 ms | 2.9 s | 1.22 GB |
| MiniLM | 1.54 / 8.69 s | 77 / 434 ms | 0.52 s | 198 MB |

Latency, `file8k` (2 requests, so p95 is meaningless):

| Arm | Request p50 | Pair p50 | Load | Peak RSS |
|---|---|---|---|---|
| Qwen3 | 733.7 s | 36.7 s | 12.4 s | 3.64 GB |
| mxbai | 21.7 s | 1,084 ms | 1.3 s | 537 MB |
| gte | 219 s | 10,957 ms | 3.0 s | 2.38 GB |
| MiniLM | 11.6 s | 578 ms | 1.1 s | 198 MB |

Latencies are noisy (shared host, possible thermal slowdown; Qwen3 chunk
requests drifted to 60–95 s late in the run). FP32 CPU Qwen3 is impractical for
long documents. At 20 candidates the cross-encoders are 4 to 25 times faster at
the median and use 3 to 18 times less memory.

## CUDA findings (spike, not shipped)

Environment: GTX 1650 Ti (4 GB, compute 7.5), driver 616.92, Docker
`--gpus all`, image
`nvidia/cuda@sha256:16656a1ef115bca9e1f820c6349876f1486d2b3c9a0e615773799fe402960dc5`
(12.9.2-devel-ubuntu24.04, nvcc 12.9.86). Nothing was installed on the host.
A patched copy of the repo inside the container added
`cuda = ["cross-encoder","candle-core/cuda","candle-nn/cuda","candle-transformers/cuda"]`
with `CUDA_COMPUTE_CAP=75`. The release build took about 4 minutes.

- **FP32 on CUDA works with score parity to CPU FP32 to 5 decimals** on all
  three models. One 20-document request (about 190 tokens each), p50 of 7:
  mxbai 0.64 s, gte 0.98 s, MiniLM 0.18 s, against about 7–9 s, 7–9 s and
  1.5 s on CPU. GPU memory in use 1.7–2.1 GB including context.
- **FP16 failed for all three**: the reranking stage reported `failed` (the
  startup probe or load did not succeed). Errors are content-free by design,
  so the cause was not captured. Inferred causes: F32-hardcoded mask
  (`prepare_4d_attention_mask`) in ModernBERT, F32/U32 relative-position
  tensors in DeBERTa, and dtype mixing in the added BERT head. Needs
  investigation with a debug build.
- Not run: BF16 (no hardware support), `cudnn`, `flash-attn`.
- A shipped `cuda` feature was **not** added. It would need: an FP16 path
  that works, a precision in the manifest and served name (`-f16`), device
  selection and CPU fallback config, a CUDA CI container (compile-only), and
  redistribution review of CUDA runtime libraries.

## WebGPU findings (research only, no spike)

- Candle 0.11.1 has no wgpu/WebGPU backend: `Device` is `Cpu | Cuda | Metal`
  (candle-core 0.11.1 `src/device.rs`). Its features are `accelerate`, `cuda`,
  `cudnn`, `cutile`, `metal`, `mkl`, `nccl`.
- ONNX Runtime's WebGPU provider
  (<https://onnxruntime.ai/docs/execution-providers/WebGPU-ExecutionProvider.html>)
  uses Dawn over D3D12/Vulkan/Metal and ships as a plugin shared library, so it
  adds a runtime binary: against Lens's static, offline, no-binary-download
  design. The `ort` crate (2.0.0-rc.15) exposes `webgpu`, `directml` and
  `cuda` features but defaults to downloading binaries.
- DirectML
  (<https://onnxruntime.ai/docs/execution-providers/DirectML-ExecutionProvider.html>)
  is in sustained engineering, Windows-only.
- `wonnx` 0.5.1 (wgpu) was last updated 2023-09-30: effectively unmaintained.
  `burn-wgpu` is pre-release (0.23.0-pre.3) and needs an ONNX-to-Burn
  conversion step. `tract-onnx` is CPU-only (inferred).
- Op coverage for BERT, DeBERTa and ModernBERT on these runtimes, and ONNX
  export quality for DeBERTa/ModernBERT, is **unverified**.

## Recommendation

1. Keep Candle on CPU as the default. The three compact models are viable
   CPU rerankers at 20 candidates; mxbai and gte give the best documentation
   quality among them at 0.5–1.2 GB. Prefer gte if long inputs matter.
2. For GPU, Candle CUDA FP32 is proven here and exact. Qualify FP16 on the
   LENS-2 workstation, after fixing the FP16 load failure, before adding a
   `cuda` feature.
3. Do not pursue WebGPU now: no Candle path, and the alternatives either add a
   binary dependency or are unmaintained or pre-release.
4. Before any shipping: hold-out evaluation, licence review (MiniLM
   especially), Server retrieval candidates rather than BM25, and a decision
   record on adding the backend.

## Not run

Held-out qualification; Server-retrieved candidates; Linux/WSL CI matrix (the
local matrix ran on Windows); BF16 or FP16 CUDA success; cudnn and flash-attn;
any WebGPU spike; paid APIs.
