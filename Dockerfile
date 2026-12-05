# syntax=docker/dockerfile:1
# SPDX-License-Identifier: Apache-2.0
#
# CPU image: ONNX Runtime and a dynamically linked binary on distroless. No variant contains model
# weights. LENS_FEATURES selects the variant; nothing else is accepted:
#
#   ""             Default image: reference and gte ONNX models.
#   "fetch"  Adds the verified bundle fetcher.
# No image contains weights. Model bundles must be supplied by the operator
# or fetched with the optional fetcher.
#
# Both stages are disabled and the listener is loopback-only unless the
# operator configures them at run time. Without bundle settings no variant
# makes an outbound connection. See docs/guides/local-development.md.
#
# The build fetches the locked crates. Both base images are pinned by digest.
# Update a digest deliberately and record it in the changelog.

FROM rust:1.100.1-bookworm@sha256:e8e9a26557403bec5a37ba8b0c3f57ec0992f984ade7dee820071ab418a86b85 AS builder
# Use the toolchain already in the base image instead of rust-toolchain.toml,
# which would also download the contributor lint components.
ENV RUSTUP_TOOLCHAIN=1.100.1
RUN apt-get update && apt-get install -y --no-install-recommends python3 ca-certificates && rm -rf /var/lib/apt/lists/*
# Empty or `fetch`. Nothing else is accepted.
ARG LENS_FEATURES=""
ARG TARGETARCH
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY docs/design/gte-manifests ./docs/design/gte-manifests
COPY scripts/onnxruntime_package.py ./scripts/onnxruntime_package.py
COPY ort-package.nupkg /tmp/ort-package.nupkg
RUN case "$LENS_FEATURES" in \
      "" | fetch) ;; \
      *) echo "LENS_FEATURES must be empty or fetch" >&2; exit 1 ;; \
    esac \
 && cargo build --locked --release ${LENS_FEATURES:+--features "$LENS_FEATURES"} \
 && mkdir -p /out/cache \
 && case "$TARGETARCH" in amd64) ort_arch=linux-x64 ;; arm64) ort_arch=linux-arm64 ;; *) exit 1 ;; esac \
 && python3 scripts/onnxruntime_package.py --kind cpu --platform "$ort_arch" --output /out --package /tmp/ort-package.nupkg \
 && cp target/release/munarium-lens /out/munarium-lens

FROM gcr.io/distroless/cc-debian12:nonroot@sha256:9dac0a79194e45a7da0158a9c6da57b217585af0786db3845d1f0ec1a0dd182f
ARG SOURCE_REVISION="unknown"
ARG LENS_FEATURES=""
LABEL org.opencontainers.image.source="https://github.com/iokaio/munarium-lens" \
      org.opencontainers.image.revision=$SOURCE_REVISION \
      org.opencontainers.image.licenses="Apache-2.0" \
      org.opencontainers.image.title="Munarium Lens (${LENS_FEATURES:-gte})" \
      org.opencontainers.image.description="Munarium Lens, default gte ONNX runtime; optional features: ${LENS_FEATURES:-none}. Images contain no model weights. The fetch variant downloads pinned bundles from fixed sources."
COPY --from=builder /out/munarium-lens /munarium-lens
COPY --from=builder /out/libonnxruntime.so /libonnxruntime.so
COPY --from=builder /out/libonnxruntime_providers_shared.so /libonnxruntime_providers_shared.so
COPY --from=builder /out/ONNXRUNTIME_LICENSE /out/ThirdPartyNotices.txt /usr/share/licenses/onnxruntime/
# An empty cache directory owned by the runtime user, so a named volume
# mounted here starts writable. With a read-only root filesystem, mount a
# volume (emptyDir or a PVC) here before setting LENS_MODEL_CACHE_DIR.
COPY --from=builder --chown=65532:65532 /out/cache /var/cache/lens
COPY LICENSE NOTICE THIRD_PARTY_NOTICES.md /usr/share/licenses/munarium-lens/
USER nonroot
EXPOSE 8787
ENTRYPOINT ["/munarium-lens"]
