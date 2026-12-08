# Using the Docker image in another project

Sources: `Dockerfile`, `Dockerfile.cuda`, `src/config.rs`, `src/lib.rs`, `src/tls.rs`,
[DOCKERHUB.md](../../DOCKERHUB.md), the root `README.md`,
[serving guide](../operations/serving.md), and the public Docker Hub tag list
read on 7 December 2026.

## Images and tags

Repository: `docker.io/iokaio/munarium-lens`. There is no GHCR or other public
registry copy.

| Tag | Variant | Platforms | Models inside |
|---|---|---|---|
| `1.5.3`, `1.5`, `latest` | CPU | linux/amd64, linux/arm64 | INT8 embedding and reranker |
| `1.5.3-cuda`, `1.5-cuda`, `latest-cuda` | CUDA | linux/amd64 | FP16 and INT8 embedding and reranker |
| `1.5.2` | Earlier CPU release | linux/amd64, linux/arm64 | INT8 embedding and reranker |
| `1.5.2-cuda` | Earlier CUDA release | linux/amd64 | FP16 and INT8 embedding and reranker |
| `1.5.1` | Earlier CPU release | linux/amd64, linux/arm64 | None baked in |
| `1.5.1-cuda` | Earlier CUDA release | linux/amd64 | None baked in |

Pin `1.5.3` or its digest in generated code, not `latest`. The 1.5.3 image
index digests are:

| Tag | Image index digest |
|---|---|
| `1.5.3` | `sha256:b12cdc96cc9b84c29cc1fcf6a4b38b3b12295ad75037023484250e232a2382be` |
| `1.5.3-cuda` | `sha256:bc8a8de808fe0ec2eedff73e7b2619e50d518b95173ca0e55f7232d532a8554f` |

To verify the signature and the SBOM and release-evidence attestations,
follow [Verify an image](../guides/release.md#verify-an-image).

## What the image does by default

- Entrypoint `/munarium-lens`, no arguments. Any argument is an error (`src/main.rs`).
- Runs as user `65532:65532`. Exposes port `8787`.
- Sets `LENS_EMBEDDING_BACKEND=gte` and `LENS_RERANKING_BACKEND=gte`, and loads the models baked in at `/models`.
- Listens on `127.0.0.1:8787` **inside the container** unless `LENS_HOST` is set. A container that must accept traffic from other containers or a published port needs `LENS_HOST=0.0.0.0`.
- With a non-loopback `LENS_HOST`, startup fails unless `LENS_SERVICE_BEARER_FILE` is set or `LENS_ALLOW_UNAUTHENTICATED_NON_LOOPBACK=1` is set.
- From 1.6.0, serves HTTPS and does not start without `LENS_TLS_CERT_FILE` and `LENS_TLS_KEY_FILE`, unless `LENS_TLS=disabled` is set. The 1.5.3 image serves plain HTTP and ignores these settings. See [HTTPS from 1.6.0](#https-from-160).
- Needs no outbound network access. From 1.6.0 it needs the certificate and key mounted; 1.5.3 needs no volume.
- Logs to standard error, without request content.

## Minimal compose example with authentication

Create the bearer first: 32 random bytes as 64 lowercase hexadecimal
characters. The file must be readable by user 65532 inside the container.

```sh
openssl rand -hex 32 > lens-bearer.txt
```

```yaml
services:
  lens:
    image: docker.io/iokaio/munarium-lens:1.5.3
    environment:
      LENS_HOST: "0.0.0.0"
      LENS_SERVICE_BEARER_FILE: /run/secrets/lens_bearer
    secrets:
      - lens_bearer
    # Publish to the host's loopback only. Omit `ports` when only other
    # services on the compose network call Lens at http://lens:8787.
    ports:
      - "127.0.0.1:8787:8787"

secrets:
  lens_bearer:
    file: ./lens-bearer.txt
```

Callers send `Authorization: Bearer <the 64 characters>` to `/readyz`,
`/v1/models`, `/v1/embeddings` and `/v1/rerank`. `/healthz` needs no bearer.

For an isolated local experiment without a bearer, replace the two bearer
settings with `LENS_ALLOW_UNAUTHENTICATED_NON_LOOPBACK: "1"`. Do not expose
that configuration to an untrusted network.

The 1.5.3 image speaks plain HTTP only. When its traffic leaves a private
network, terminate TLS in front of it.

## HTTPS from 1.6.0

From Lens 1.6.0 the image serves HTTPS by default, and an image started with
the 1.5.3 settings above stops at startup with an error that names
`LENS_TLS_CERT_FILE` and the `LENS_TLS=disabled` opt-out. Add the certificate
settings in the same change that moves the tag to 1.6.0.

Get a certificate whose names include the host name callers use (`lens` on a
Compose network, `localhost` on the host), with its key and the CA that signed
it. Use the organization's authority, the set from Munarium Server's
`munarium-server tls-init`, or for a local stack a throwaway set from this
repository:

```sh
python scripts/generate_tls.py --out tls
```

User 65532 inside the container must be able to read both files. On a Linux
host, `sudo chown 65532:65532 tls/lens.key` keeps the key private to that user;
Docker Desktop bind mounts are readable as they are. Never commit `tls/`.

```yaml
services:
  lens:
    image: docker.io/iokaio/munarium-lens:1.6.0
    environment:
      LENS_HOST: "0.0.0.0"
      LENS_SERVICE_BEARER_FILE: /run/secrets/lens_bearer
      LENS_TLS_CERT_FILE: /run/secrets/lens_cert
      LENS_TLS_KEY_FILE: /run/secrets/lens_key
    secrets:
      - lens_bearer
      - lens_cert
      - lens_key
    ports:
      - "127.0.0.1:8787:8787"

secrets:
  lens_bearer:
    file: ./lens-bearer.txt
  lens_cert:
    file: ./tls/lens.crt
  lens_key:
    file: ./tls/lens.key
```

Callers trust `tls/ca.crt` and use `https://lens:8787` on the Compose network,
or `https://localhost:8787` from the host. The port does not answer plain
HTTP. Server takes the CA in `MUNARIUM_CA_BUNDLE_FILE`.

To keep plain HTTP on 1.6.0, for example behind a load balancer that
terminates TLS on a trusted network, set `LENS_TLS: "disabled"` and no
certificate setting. Lens logs a warning at startup, and Server then needs
`MUNARIUM_OUTBOUND_TLS=optional` to call its `http://` address. The rules
are in the [serving guide](../operations/serving.md#tls).

## Running Lens beside Munarium Server

Lens 1.5.3 embeddings need Server 1.5.2 or later; the reranker also works with
Server 1.5.1 (see [Integration](integration.md#version-compatibility)). The
root README's section
[Using Lens with Munarium Server](../../README.md#using-lens-with-munarium-server)
has a two-container evaluation: it creates a private Docker network, starts
`docker.io/iokaio/munarium-lens:1.5.3` on it with the name `lens`, and starts
`iokaio/munarium:1.5.3` with `MUNARIUM_INFERENCE=enabled`. Copy the commands
from that section. Three facts matter when adapting them:

- Server reaches Lens 1.5.3 at `http://lens:8787/v1`, the container name on the shared network. Lens needs no published port for this. From 1.6.0 the address is `https://lens:8787/v1`, the certificate must name `lens`, and Server must trust its CA.
- The walkthrough runs Lens without a bearer and Server with a memory store and a public evaluation token. It is for an isolated evaluation and does not create a semantic index.
- Semantic indexing needs PostgreSQL with pgvector and the registration, binding and enrollment steps in the [Server Lens guide](https://github.com/iokaio/munarium/blob/3518883efcede1edb07bdf4dbf94db9618cfad03/server/docs/guides/lens.md). Outside an isolated evaluation, use a service bearer and private TLS.

## Health and readiness

| Probe | Meaning | Use |
|---|---|---|
| `GET /healthz` | 204, no body: the process is up. Says nothing about models. | Liveness |
| `GET /readyz` | 200 with stage details when every configured stage loaded and passed its probe; otherwise 503 `{"code":"backend_not_ready"}`. Needs the bearer when one is configured. | Readiness, before sending work |

The CPU image is built `FROM scratch` and contains no shell, `curl` or `wget`,
so a compose `healthcheck` that runs a command inside the container cannot
work. Probe from the calling service or the orchestrator's HTTP probe instead,
and have the caller retry until `/readyz` returns 200. Models load before
readiness, so allow for startup time; no figure is published.

Check a running 1.6.0 service over HTTPS (for 1.5.3, use
`http://127.0.0.1:8787` without `--cacert`):

```sh
curl -i --cacert tls/ca.crt https://localhost:8787/healthz
curl -s --cacert tls/ca.crt -H "Authorization: Bearer $(cat lens-bearer.txt)" https://localhost:8787/readyz
curl -s --cacert tls/ca.crt -H "Authorization: Bearer $(cat lens-bearer.txt)" https://localhost:8787/v1/models
```

An orchestrator's HTTPS probe works against the TLS port; a plain HTTP probe
does not.

Read the served model names from `/v1/models` or `/readyz` and use them
verbatim in requests. On the CPU image they are `gte-modernbert-base-int8` and
`gte-reranker-modernbert-base-int8`.

## CUDA image

Use the `1.5.3-cuda` tag and give the container a GPU, for example
`docker run --gpus all` or a compose device reservation. With the default
`LENS_DEVICE=auto`, Lens uses CUDA and the FP16 models when the CUDA provider
and a startup probe succeed, and otherwise CPU and INT8. The served model names
then end in `-f16` instead of `-int8`, so read them from `/v1/models` rather
than hard-coding them. `LENS_DEVICE=cuda` requires CUDA and leaves the stages
unready when it is unavailable. Host requirements (CUDA 13, driver versions)
are in the [local development guide](../guides/local-development.md#reference-backend).

## Optional volumes: overriding the baked models

To serve operator-supplied model directories, mount one read-only directory
per stage and set its manifest digest:

| Variable | Value |
|---|---|
| `LENS_EMBEDDING_ARTIFACTS`, `LENS_RERANKING_ARTIFACTS` | Path of the mounted directory, which contains `lens-manifest.json` and every file it lists |
| `LENS_EMBEDDING_MANIFEST_SHA256`, `LENS_RERANKING_MANIFEST_SHA256` | Lowercase hex SHA-256 of that `lens-manifest.json` |

The manifest must be one of the four pinned in `docs/design/gte-manifests/`
and must match the resolved device: INT8 for CPU, FP16 for CUDA. A mismatch
leaves the stage unready. Arbitrary models cannot be loaded this way.

## Running only the test backend

For tests of calling code that need deterministic output and no model load,
override the backends. The reference backend is not a retrieval model.

```sh
docker run --rm -p 127.0.0.1:8787:8787 \
  -e LENS_HOST=0.0.0.0 -e LENS_ALLOW_UNAUTHENTICATED_NON_LOOPBACK=1 \
  -e LENS_EMBEDDING_BACKEND=reference -e LENS_RERANKING_BACKEND=reference \
  docker.io/iokaio/munarium-lens:1.5.3
```

Its served names are `lens-reference/embedding-v1-1024d` (the dimension follows
`LENS_REFERENCE_DIMENSIONS`) and `lens-reference/rerank-v1`.
