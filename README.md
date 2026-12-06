# Munarium Lens

Munarium Lens is the optional self-hosted embedding and reranking endpoint for
[Munarium Server](https://github.com/iokaio/munarium). The default build includes
the gte ModernBERT pair through ONNX Runtime and the
synthetic reference backend. Both stages are disabled by default and the
listener is loopback-only. Production qualification is pending.

CPU inference uses INT8; CUDA FP16 has passed a single-host pilot but remains
subject to production qualification. A
verified ONNX Runtime native library must be placed beside the bare executable.
The synthetic reference backend remains available without model assets.

The embedding model returns 768-dimensional normalized CLS vectors. The
reranker returns a raw relevance logit. Both take plain text without Server
instruction prefixes. Changing embedding models requires a new index. See the
[model decision](docs/design/decisions.md), [runtime](docs/design/model-runtime.md)
and [pilot](docs/design/reranker-eval.md).

## Container images

CPU images are distributed through GHCR and Docker Hub. After a release is
published or mirrored, pull either registry's version tag:

```sh
docker pull ghcr.io/iokaio/munarium-lens:1.5.1
docker pull docker.io/iokaio/munarium-lens:1.5.1
```

The Linux x86_64 CUDA variant uses the `1.5.1-cuda` tag. Verify the signed
digest before deployment as described in the [release guide](docs/guides/release.md).
The images do not contain model weights.

## Model bundles

Operators supply model files outside the repository or use the optional
`fetch` feature. Lens verifies a pinned SHA-256 manifest and all listed bytes
before loading; the binary and image contain no model weights. The
[pinned manifests](docs/design/gte-manifests) identify the two upstream
revisions and the exact FP16 or INT8 ONNX, tokenizer and configuration files. Both
model cards declare Apache-2.0; the upstream repositories have no LICENSE
file. Training-data provenance review remains pending under the maintainer's
decision to ship before that review.

Build with `cargo build --locked --release` for offline directory loading, or
`cargo build --locked --release --features fetch` for the fetch command and
startup fetching. For each gte pin, the fetcher uses the manifest compiled
into Lens and downloads the listed files from that exact public Hugging Face
revision. Downloads are HTTPS only, with fixed hosts and redirect allowlists;
`HTTPS_PROXY` and `NO_PROXY` can configure the transport route. A verified
cache is reused without a connection. No request-time download occurs.

See the [local guide](docs/guides/local-development.md) for manifest digests,
configuration and fetch commands, and the [serving guide](docs/ops/serving.md)
for service authentication. Tests use synthetic inputs and require no weights.

## Documentation

[Documentation index](docs/README.md) · [Design plan](docs/design-plan.md) · [Design index](docs/design/README.md) ·
[Operations](docs/ops/README.md) · [Contributing](CONTRIBUTING.md) ·
[Security](SECURITY.md) · [Third-party notices](THIRD_PARTY_NOTICES.md)
