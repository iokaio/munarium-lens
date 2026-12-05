# Changelog

## 1.5.1 — 2026-12-05

- Prepare the Lens 1.5.1 release.
- Select INT8 CPU or FP16 CUDA with `LENS_DEVICE=auto|cpu|cuda` (`auto` by
  default). The `cuda` feature and CUDA 13 image passed a single-host pilot;
  production qualification remains pending. ONNX Runtime 1.31.0 native
  libraries are installed from pinned, verified NuGet packages.

- Pin Rust 1.100.1 for local builds and the Docker builder, including the
  builder image digest sha256:18f976945a72e7862f00f6aa3b3c96e4abb0db4316dbb098498b0eb1b936c915.
- Update transitive pin-project-lite from 0.2.17 to 0.2.19 because 0.2.17
  was yanked.

- Select the Alibaba-NLP gte ModernBERT embedding and reranking pair from
  pinned INT8 and FP16 ONNX exports. The default `gte` feature uses `ort`;
  embeddings are 768-dimensional. The optional `fetch` feature
  verifies both pinned upstream bundles, with fixed HTTPS sources and proxy
  support. Models and weights are not shipped in the repository or image.
- Retain the manifest verification, bounded admission, service authentication,
  offline importer and advisory cargo-deny policy. See the [decision register](docs/design/decisions.md)
  for the prior model and runtime decisions and the new superseding decision.
- Update the pinned Tokio release from 1.53.1 to 1.53.3, which resolves
  [RUSTSEC-2026-0386](https://rustsec.org/advisories/RUSTSEC-2026-0386).
  No other locked package changes.
- LENS-1 serving: add readiness with served identity, dimensions and limits,
  OpenAI-style model discovery at `GET /v1/models`, embeddings and full-permutation
  reranking behind per-stage backend interfaces. Add per-stage item, token and
  batch bounds, bounded admission with a typed `overloaded` refusal, output
  validation, and `LENS_*` configuration. Both stages stay disabled and the
  listener stays on loopback by default.
- Add the deterministic reference backend (`LENS_*_BACKEND=reference`) for tests
  and protocol qualification. It is not a retrieval model and reports
  `"retrieval_model": false`. The model runtime is pending a maintainer decision.
- Add a Dockerfile for the reference-only image: a static musl build on
  digest-pinned `rust:1.98.1-alpine` and `distroless/static-debian12:nonroot`
  bases, with no model runtime or weights.
- Document the implemented LENS-1 profile in the endpoint design as proposed
  clarifications for Server IR-0/IR-1: discovery and readiness shapes, accepted
  request fields, usage, refusal codes and their order. Update the walkthrough,
  serving guide, decision register and milestone status (LENS-1: reference
  backend ready; model runtime pending decision).
- Add the LENS-0 loopback CPU scaffold with liveness, typed unavailable responses,
  and an offline HTTP lifecycle test.
- Document the proposed profiles, artifact verification, operations and Server v1.5
  qualification. Add contributor governance and required CI entry points.
