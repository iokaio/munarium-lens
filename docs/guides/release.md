<!-- SPDX-License-Identifier: Apache-2.0 -->
# Releasing Lens

The 1.5.1 GHCR images and draft GitHub release were created by run 47574286944.
Docker Hub requires the separate mirror below. Future releases use the
read-only GitHub Packages API for the GHCR preflight;
a package API 404 means this is the first release, while other API errors
stop the run. Publication and production qualification remain separate
maintainer decisions. The crate is not published.

The 1.5.2 release must provide:

- CPU binaries for Linux x86_64, Linux arm64 and Windows x86_64, each packaged
  with its pinned, SHA-256-verified ONNX Runtime native library. The CPU image
  supports the Linux architectures. Both include the INT8 model files.
- A Linux x86_64 CUDA image built on a digest-pinned NVIDIA CUDA/cuDNN runtime
  base, with the verified CUDA provider and its native-library notices. Bare
  binary operators install CUDA 13 and cuDNN 9 themselves, with an NVIDIA
  driver meeting the CUDA 13 requirements and a Turing-or-newer GPU.
- Verified INT8 models in both CPU artifacts, plus INT8 and FP16 in the CUDA image. `LENS_DEVICE`
  defaults to `auto`: select CUDA FP16 only after provider registration and a
  successful startup probe; otherwise select CPU INT8. Explicit CPU selects
  INT8, and explicit CUDA fails readiness when unavailable. Device selection
  precedes model loading. CPU INT8 and CUDA FP16 passed local smoke tests;
  production qualification remains separate.
- Checksums, signatures, provenance, certification and pulled-image smoke
  tests covering the actual CPU and CUDA artifacts, with Windows and native
  Linux builds included. The CUDA build is compile-only on hosted CI; local
  GPU and no-GPU Docker qualification is required separately.
- Registry publication checks the version and latest ordering through the
  authenticated read-only Packages API and Docker Hub's public registry,
  publishes an immutable revision tag, signs and verifies its digest before
  moving aliases, and permits retries only when existing immutable tags match
  the certified digest. The Docker Hub path requires hosted qualification.

Version `0.0.0` may be rehearsed but cannot be published.

The CPU runtime uses a minimal layer assembled from Debian 12 packages at the
fixed 2026-12-05 snapshot. The Debian 13 distroless candidate had HIGH OpenSSL
findings, and Debian 12's no-OpenSSL distroless base did not include the C++
library ONNX Runtime requires. The final layer retains package metadata and
licence files for the libraries it ships. The CUDA image uses the pinned
13.1.1 cuDNN runtime and Ubuntu packages from the same snapshot date; the
unmodified NVIDIA image had HIGH findings. Both images remain subject to the
unchanged HIGH and CRITICAL vulnerability gate.

In the local CUDA 13.1.1 image check, a GTX 1650 Ti selected both FP16
models with `--gpus all`; the embedding matched the earlier FP16 output
and the reranker returned 2.46094. Without GPU access the same image selected
both INT8 CPU models. These are single-host smoke checks, not production
qualification.

## Before a run

Merge the release workflow and the intended version into protected `main`.
Wait for `signed-off`, `lens-cpu`, and `private material, licences and notices`
to succeed on that exact commit. The gate lists these checks in
`scripts/release_plan.py`; update that list whenever required checks change.
The DCO workflow checks commits pushed to
`main`, so a release commit must carry a sign-off. The version must match
`Cargo.toml`. Rehearsals do not require a tag. Before publishing, create an
annotated tag `vX.Y.Z` pointing at the dispatch commit under the tag ruleset.
The maintainer must configure the `release` environment to permit only `main`,
require a reviewer, and disallow administrator bypass. The
workflow uses its own GitHub token for GHCR; it needs no stored registry
secret. The plan job uses its token with `packages: read` for registry checks
and `checks: read` for required check runs; no registry login or package write
is needed for rehearsal.

The maintainer must also complete this Docker Hub checklist before publication
or mirroring:

- Create the public `iokaio/munarium-lens` Docker Hub repository.
- Create an organization access token scoped to Image Push on that repository,
  and store it interactively in the `release` environment:

  ```sh
  gh secret set DOCKERHUB_TOKEN -R iokaio/munarium-lens --env release
  ```

- Set the Docker Hub login name as a repository variable:

  ```sh
  gh variable set DOCKERHUB_USERNAME -R iokaio/munarium-lens --body 'DOCKER_HUB_LOGIN_NAME'
  ```

Replace `DOCKER_HUB_LOGIN_NAME` with the account name accepted by Docker Hub.
Do not put the token on the command line.

## Mirror an existing release

After this workflow is merged to `main` and the checklist is complete, mirror
1.5.1 without rebuilding by dispatching from `main` with publication enabled:

```sh
gh workflow run release-mirror-dockerhub.yml -R iokaio/munarium-lens --ref main -f version=1.5.1 -F publish=true
```

The release environment requires approval. The workflow reads the draft or
published release's evidence through the GitHub API, verifies its recorded
asset digest, checks the annotated tag and GHCR version tags against that
evidence, and verifies the GHCR signatures. The evidence file itself was not
separately signed for 1.5.1. It copies each image by digest, signs and verifies
it under the mirror workflow's identity, and then promotes the Docker Hub
tags. A fresh job verifies signatures and pulls both images anonymously. A
retry refuses an immutable tag with a different digest and refuses to move
`latest` backward. A dispatch with `publish=false` validates its inputs only.

## Rehearse and publish

1. From `main`, dispatch **Lens release** with the checked-in version and
   `publish` unchecked. The run builds each architecture natively, assembles an
   OCI index and CUDA image without registry credentials, verifies the four
   baked model files, runs real embedding and reranking smoke tests, and scans
   the images. The
   evidence artifact identifies the commit, digests and checks. No release
   environment is entered in a rehearsal.
2. Inspect the run, scan results and evidence. Correct any failures and repeat
   against the new commit. The CI gate, image assembly and scanner must
   all succeed before publication.
3. Confirm that the GHCR version tag is unused. For an authorized nonzero
   version, dispatch the same workflow from `main`
   with `publish` checked. Review the evidence at the `release` environment
   gate. The job checks the candidate again, pushes the same index to
   `ghcr.io/iokaio/munarium-lens:sha-REV` and its `-cuda` counterpart, signs
   and verifies each digest before moving version, minor and latest aliases.
   It copies the same digests to Docker Hub, signs and verifies them there,
   and moves the corresponding tags only after verification. It then
   signs the binary archives and SBOM, creates provenance attestations
   and creates or resumes a draft GitHub Release. The pulled-image
   jobs verify the signature and smoke test on each architecture.
4. Review the pulled-image jobs and release assets, write the release notes,
   and publish the draft manually. Record production qualification evidence
   separately. Images and archives include model weights; there are no separate
   model bundle assets.

On the first publish, GHCR can create the package private. Both image configs
carry the `org.opencontainers.image.source` label for this repository, which
GitHub uses to link a new package to it. GitHub's documented Packages API does
not provide a visibility update operation for this token, so the workflow
reports private or unknown visibility without failing publication and skips
the anonymous pulled-image jobs. A package administrator must open the
organization's package settings, confirm the repository link and change the
package visibility to public. Then verify both recorded image digests
anonymously using the commands below and the pulled-image smoke procedure, or
rerun the workflow if its certified artifacts reproduce the same digests.
Skipped checks are not evidence that anonymous pulls succeeded.

The release is bound to the dispatch commit and tag. If a publish fails after
pushing, inspect the package and draft release before retrying; do not assume
that a failed job left the registry unchanged.

## Verify an image

Use the digest recorded in the release evidence, and replace `DIGEST` below
with the full `sha256:...` value. Verify before deploying:

```sh
cosign verify \
  --certificate-identity 'https://github.com/iokaio/munarium-lens/.github/workflows/release.yml@refs/heads/main' \
  --certificate-oidc-issuer 'https://token.actions.githubusercontent.com' \
  ghcr.io/iokaio/munarium-lens@DIGEST
gh attestation verify oci://ghcr.io/iokaio/munarium-lens@DIGEST --repo iokaio/munarium-lens
```

Use the digest rather than a mutable tag when deploying. The signer identity
above is exact and applies to this workflow on `main`. For a Docker Hub image
created by the mirror workflow, replace the registry with
`docker.io/iokaio/munarium-lens` and the certificate identity with
`https://github.com/iokaio/munarium-lens/.github/workflows/release-mirror-dockerhub.yml@refs/heads/main`.

## Verify a binary

Download the archive for the host architecture, `SHA256SUMS`, its matching
`.sigstore.json` bundle, and the provenance bundle from the GitHub Release.
From the directory containing the files, replace `ARCH` with `amd64` or
`arm64`:

```sh
sha256sum --ignore-missing -c SHA256SUMS
cosign verify-blob \
  --bundle munarium-lens-linux-ARCH.tar.gz.sigstore.json \
  --certificate-identity 'https://github.com/iokaio/munarium-lens/.github/workflows/release.yml@refs/heads/main' \
  --certificate-oidc-issuer 'https://token.actions.githubusercontent.com' \
  munarium-lens-linux-ARCH.tar.gz
gh attestation verify munarium-lens-linux-ARCH.tar.gz --repo iokaio/munarium-lens --bundle provenance.intoto.jsonl
mkdir lens && tar -xzf munarium-lens-linux-ARCH.tar.gz -C lens
```

On Windows, verify `munarium-lens-windows-amd64.zip` and its matching signature
and provenance using the same commands before extracting. Each archive places
the native ONNX Runtime library beside the executable. Verify a model archive
against `MODEL_SHA256SUMS`, its `.sigstore.json` signature and provenance before
extracting it outside the checkout.

Check that the checksum command reports the downloaded archive as `OK`. The
checksum alone does not establish the publisher's identity.
