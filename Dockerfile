# syntax=docker/dockerfile:1
# SPDX-License-Identifier: Apache-2.0
#
# LENS-1 image: a static musl binary on distroless. No variant contains model
# weights. LENS_FEATURES selects the variant; nothing else is accepted:
#
#   ""             Default image: reference and ModernBERT cross-encoder.
#   "qwen3,fetch"  Adds the Qwen3 backend and verified bundle fetcher.
# No image contains weights. Model bundles must be supplied by the operator
# or fetched with the optional fetcher.
#
# Both stages are disabled and the listener is loopback-only unless the
# operator configures them at run time. Without bundle settings no variant
# makes an outbound connection. See docs/guides/local-development.md.
#
# The build fetches the locked crates. Both base images are pinned by digest.
# Update a digest deliberately and record it in the changelog.

FROM rust:1.100.1-alpine@sha256:18f976945a72e7862f00f6aa3b3c96e4abb0db4316dbb098498b0eb1b936c915 AS builder
# Use the toolchain already in the base image instead of rust-toolchain.toml,
# which would also download the contributor lint components.
ENV RUSTUP_TOOLCHAIN=1.100.1
RUN apk add --no-cache musl-dev
# Empty or `qwen3,fetch`. Nothing else is accepted.
ARG LENS_FEATURES=""
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY docs/design/reranker-eval-manifests/gte-reranker-modernbert-base-f32.lens-manifest.json ./docs/design/reranker-eval-manifests/
RUN case "$LENS_FEATURES" in \
      "" | qwen3,fetch) ;; \
      *) echo "LENS_FEATURES must be empty or qwen3,fetch" >&2; exit 1 ;; \
    esac \
 && cargo build --locked --release ${LENS_FEATURES:+--features "$LENS_FEATURES"} \
 && mkdir -p /out/cache \
 && cp target/release/munarium-lens /out/munarium-lens

FROM gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab
ARG SOURCE_REVISION="unknown"
ARG LENS_FEATURES=""
LABEL org.opencontainers.image.source="https://github.com/iokaio/munarium-lens" \
      org.opencontainers.image.revision=$SOURCE_REVISION \
      org.opencontainers.image.licenses="Apache-2.0" \
      org.opencontainers.image.title="Munarium Lens (${LENS_FEATURES:-cross-encoder})" \
      org.opencontainers.image.description="Munarium Lens, default cross-encoder runtime; optional features: ${LENS_FEATURES:-none}. Images contain no model weights. The fetch variant downloads pinned bundles from fixed sources."
COPY --from=builder /out/munarium-lens /munarium-lens
# An empty cache directory owned by the runtime user, so a named volume
# mounted here starts writable. With a read-only root filesystem, mount a
# volume (emptyDir or a PVC) here before setting LENS_MODEL_CACHE_DIR.
COPY --from=builder --chown=65532:65532 /out/cache /var/cache/lens
COPY LICENSE NOTICE THIRD_PARTY_NOTICES.md /usr/share/licenses/munarium-lens/
USER nonroot
EXPOSE 8787
ENTRYPOINT ["/munarium-lens"]
