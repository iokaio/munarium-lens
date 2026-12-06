# Munarium Lens

Munarium Lens is the optional self-hosted embedding and reranking endpoint for
[Munarium Server](https://github.com/iokaio/munarium). The default build includes
the gte ModernBERT pair through ONNX Runtime and the
synthetic reference backend. Release artifacts enable both stages from bundled
models. The listener is loopback-only. Production qualification is pending.

CPU inference uses INT8; CUDA FP16 has passed a single-host pilot but remains
subject to production qualification. A
verified ONNX Runtime native library must be placed beside the bare executable.
The synthetic reference backend remains available without model assets.

The embedding model returns 768-dimensional normalized CLS vectors. The
reranker returns a raw relevance logit. Both take plain text without Server
instruction prefixes. Changing embedding models requires a new index. See the
[model decision](docs/design/decisions.md), [runtime](docs/design/model-runtime.md)
and [pilot](docs/design/reranker-eval.md).

## Quick start

For a local-only development service, run the CPU image:

```sh
docker run --rm -p 127.0.0.1:8787:8787 -e LENS_HOST=0.0.0.0 -e LENS_ALLOW_UNAUTHENTICATED_NON_LOOPBACK=1 docker.io/iokaio/munarium-lens:1.5.2
```

The same tag is available at `ghcr.io/iokaio/munarium-lens:1.5.2`. The Linux
amd64 `1.5.2-cuda` variant includes FP16 and INT8 models; add `--gpus all` to
use FP16 on a usable GPU, or omit it for CPU INT8. The unauthenticated override
above is for local development. For service access, use a service bearer and
private TLS as described in the [serving guide](docs/ops/serving.md). Containers
need `LENS_HOST=0.0.0.0` to accept forwarded connections; the host port can
remain restricted to loopback.

Release archives include INT8 models and ONNX Runtime beside the executable.
Extract and run `./munarium-lens` (Windows: `munarium-lens.exe`); the default
listener is `127.0.0.1:8787`.

Lens makes no runtime downloads. Operators may override each stage with a
read-only directory and pinned manifest digest; see the
[local guide](docs/guides/local-development.md). Lens verifies every file
before loading. The [pinned manifests](docs/design/gte-manifests) identify the
model revisions and hashes. The Alibaba-NLP model cards declare Apache-2.0;
training-data provenance review remains pending with the maintainer's acceptance
of shipping before review. Verify image signatures as described in the
[release guide](docs/guides/release.md).

## Documentation

[Documentation index](docs/README.md) Â· [Design plan](docs/design-plan.md) Â· [Design index](docs/design/README.md) Â·
[Operations](docs/ops/README.md) Â· [Contributing](CONTRIBUTING.md) Â·
[Security](SECURITY.md) Â· [Third-party notices](THIRD_PARTY_NOTICES.md)
