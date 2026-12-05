# syntax=docker/dockerfile:1
# SPDX-License-Identifier: Apache-2.0
#
# CPU image: ONNX Runtime and a dynamically linked binary on a minimal Debian runtime. No variant contains model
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
# The build fetches the locked crates. Base image digests:
# Rust: sha256:e8e9a26557403bec5a37ba8b0c3f57ec0992f984ade7dee820071ab418a86b85
# Debian 12 slim: sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e
# Runtime packages: snapshot.debian.org at 20261205T000000Z.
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

FROM debian:12-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e AS runtime-deps
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
RUN rm -f /etc/apt/sources.list.d/debian.sources \
 && printf '%s\n' 'deb [check-valid-until=no] https://snapshot.debian.org/archive/debian/20261205T000000Z bookworm main' 'deb [check-valid-until=no] https://snapshot.debian.org/archive/debian-security/20261205T000000Z bookworm-security main' > /etc/apt/sources.list \
 && apt-get update && DEBIAN_FRONTEND=noninteractive apt-get upgrade -y --no-install-recommends \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends libstdc++6 libgcc-s1 ca-certificates \
 && rm -rf /var/lib/apt/lists/*
ARG TARGETARCH
RUN mkdir -p /runtime/lib /runtime/etc/ssl/certs /runtime/var/lib/dpkg /runtime/usr/share/doc \
 && case "$TARGETARCH" in amd64) triple=x86_64-linux-gnu; loader=ld-linux-x86-64.so.2; loaderdir=lib64 ;; arm64) triple=aarch64-linux-gnu; loader=ld-linux-aarch64.so.1; loaderdir=lib ;; *) exit 1 ;; esac \
 && mkdir -p "/runtime/lib/$triple" "/runtime/$loaderdir" \
 && for lib in libc.so.6 libm.so.6 libdl.so.2 librt.so.1 libpthread.so.0 libgcc_s.so.1 libstdc++.so.6 libresolv.so.2; do cp -L "/lib/$triple/$lib" "/runtime/lib/$triple/$lib"; done \
 && cp -L "/lib/$triple/$loader" "/runtime/$loaderdir/$loader" \
 && cp /etc/ssl/certs/ca-certificates.crt /runtime/etc/ssl/certs/ \
 && cp -L /etc/os-release /runtime/etc/os-release \
 && cp /etc/debian_version /runtime/etc/debian_version \
 && cp /etc/nsswitch.conf /runtime/etc/nsswitch.conf \
 && dpkg-query -s libc6 libgcc-s1 libstdc++6 ca-certificates > /runtime/var/lib/dpkg/status \
 && : > /runtime/var/lib/dpkg/available \
 && for package in libc6 libgcc-s1 libstdc++6 ca-certificates; do mkdir -p "/runtime/usr/share/doc/$package"; cp -L "/usr/share/doc/$package/copyright" "/runtime/usr/share/doc/$package/copyright"; done

FROM scratch
COPY --from=runtime-deps /runtime/ /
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
USER 65532:65532
EXPOSE 8787
ENTRYPOINT ["/munarium-lens"]
