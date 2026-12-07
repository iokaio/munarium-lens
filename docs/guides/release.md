<!-- SPDX-License-Identifier: Apache-2.0 -->
# Releasing Lens

Lens releases are Docker Hub images for Linux amd64 and arm64 (CPU), and Linux amd64 (`-cuda`). The CPU image includes verified INT8 models; the CUDA image includes INT8 and FP16. Lens makes no serving-time downloads. Production qualification remains a separate maintainer decision. The crate is not published.

Version 1.5.3 is the current release. Its CPU and CUDA images are signed and carry SBOM and release-evidence attestations. Versions 1.5.1 and 1.5.2, including their CUDA variants, are on Docker Hub with signatures but without those attestations. Their GitHub release drafts were deleted and their Git tags remain. Earlier GHCR copies remain private; the maintainer will delete them.

The Docker Hub short description is: **Self-hosted semantic retrieval and reranking for Munarium Server.** The full repository README is [DOCKERHUB.md](../../DOCKERHUB.md).

## Prepare a release

Merge the release workflow and intended version into protected `main`. Wait for `signed-off`, `lens-cpu`, and `private material, licences and notices` on the exact commit. The release plan checks these names in `scripts/release_plan.py`; update that list when required checks change. The version must match `Cargo.toml`. A rehearsal may use version `0.0.0`, but it cannot be published. For a publish run, create an annotated `vX.Y.Z` tag pointing to the dispatch commit under the tag ruleset.

Configure the `release` environment to permit only `main`, require a reviewer, and disallow administrator bypass. The Docker Hub repository must be public. Store an organization token scoped to Image Push on the repository interactively:

```sh
gh secret set DOCKERHUB_TOKEN -R iokaio/munarium-lens --env release
gh variable set DOCKERHUB_USERNAME -R iokaio/munarium-lens --body 'DOCKER_HUB_LOGIN_NAME'
```

Replace the placeholder with the Docker Hub login name. Do not put the token on the command line. Rehearsals require no registry credentials. Publication requires explicit authorization.

Dispatch `release.yml` from `main` with the checked-in version and `publish=false` for rehearsal. For an authorized release, use `publish=true`. The workflow builds the images, verifies the baked models, runs real-weight smoke tests and the HIGH/CRITICAL vulnerability gate, and retains the release evidence and CycloneDX SBOM as workflow artifacts. The CUDA hosted test runs without a GPU; GPU qualification remains separate.

The plan reads Docker Hub tags anonymously. Before promotion the workflow compares existing immutable version and revision tags with the certified digest and refuses a mismatch. It stages both certified images by digest, signs each with the release workflow identity, attaches and verifies the SBOM and release-evidence attestations, then promotes `X.Y.Z`, `X.Y`, `latest` and `sha-REV` and their `-cuda` equivalents. The pulled-image checks verify signatures and attestations and exercise the images on their supported architectures.

## Verify an image

Resolve the chosen tag to a digest and verify it with cosign. The `release.yml` identity applies from version 1.5.2 onward:

```sh
IMAGE=docker.io/iokaio/munarium-lens@sha256:REPLACE_WITH_DIGEST
IDENTITY=https://github.com/iokaio/munarium-lens/.github/workflows/release.yml@refs/heads/main
ISSUER=https://token.actions.githubusercontent.com
cosign verify --certificate-identity "$IDENTITY" --certificate-oidc-issuer "$ISSUER" "$IMAGE"
```

For 1.5.1 and 1.5.1-cuda, use the mirror workflow identity instead:

```sh
MIRROR_IDENTITY=https://github.com/iokaio/munarium-lens/.github/workflows/release-mirror-dockerhub.yml@refs/heads/main
cosign verify --certificate-identity "$MIRROR_IDENTITY" --certificate-oidc-issuer "$ISSUER" "$IMAGE"
```

For 1.5.3 and later, verify and retrieve the attestations:

```sh
cosign verify-attestation --type cyclonedx --certificate-identity "$IDENTITY" --certificate-oidc-issuer "$ISSUER" "$IMAGE"
cosign verify-attestation --type https://ioka.io/munarium-lens/release-evidence/v1 --certificate-identity "$IDENTITY" --certificate-oidc-issuer "$ISSUER" "$IMAGE"
cosign download attestation "$IMAGE"
```

For 1.5.3 and later, use `verify-attestation` to authenticate a predicate before relying on it; `download attestation` retrieves the attached envelopes. Configure authenticated transport and model overrides as described in the [serving guide](../operations/serving.md) and [local guide](local-development.md).
