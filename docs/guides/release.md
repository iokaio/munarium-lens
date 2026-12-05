<!-- SPDX-License-Identifier: Apache-2.0 -->
# Releasing Lens

**Release is blocked.** The merged workflow still packages the previous Linux
image and binaries, while CUDA serving and the complete device-specific release
artifacts are not yet qualified. A failing step prevents rehearsal and
publication until the release artifacts below are implemented and verified.
The instructions after this section describe the previous workflow and must be
updated with the final artifact names and verification commands before the
block is removed. The crate is not published.

The target 1.5.1 release must provide:

- CPU binaries for Linux x86_64, Linux arm64 and Windows x86_64, each packaged
  with its pinned, SHA-256-verified ONNX Runtime native library. The CPU image
  supports the Linux architectures. Model bundles are published separately.
- A Linux x86_64 CUDA image built on a digest-pinned NVIDIA CUDA/cuDNN runtime
  base, with the verified CUDA provider and its native-library notices. Bare
  binary operators install the required CUDA 12 and cuDNN 9 versions themselves.
- Separately verified INT8 and FP16 bundles for both gte models. `LENS_DEVICE`
  defaults to `auto`: select CUDA FP16 only after provider registration and a
  successful startup probe; otherwise select CPU INT8. Explicit CPU selects
  INT8, and explicit CUDA fails readiness when unavailable. Device selection
  precedes any model fetch. CPU INT8 has passed local smoke tests; CUDA FP16
  remains unqualified.
- Checksums, signatures, provenance, certification and pulled-image smoke
  tests covering the actual CPU and CUDA artifacts, with Windows and native
  Linux builds included. The CUDA build is compile-only on hosted CI; local
  GPU and no-GPU Docker qualification is required separately.
- Registry publication must check the version and latest ordering anonymously,
  publish an immutable revision tag, sign and verify its digest before moving
  aliases, and permit retries only when existing immutable tags match the
  certified digest. The existing publication steps do not yet implement these
  checks and must not be used until they are hardened and tested.

The previous workflow's `0.0.0` version may be rehearsed but cannot be
published; the present release block applies to rehearsals as well.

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
secret. GHCR may create a new package as private. Make the package public after the
first push, then rerun failed pulled-image jobs if they started before that
change.

## Rehearse and publish

1. From `main`, dispatch **Lens release** with the checked-in version and
   `publish` unchecked. The run builds each architecture natively, assembles an
   OCI index without registry credentials, runs the CPU checks and smoke tests,
   and scans both images. The evidence artifact identifies the commit, index
   digest and checks. No release environment is entered in a rehearsal.
2. Inspect the run, scan results and evidence. Correct any failures and repeat
   against the new commit. The CI gate, image assembly and scanner must
   all succeed before publication.
3. Confirm that the GHCR version tag is unused. For an authorized nonzero
   version, dispatch the same workflow from `main`
   with `publish` checked. Review the evidence at the `release` environment
   gate. The job checks the candidate again, pushes the same index to
   `ghcr.io/iokaio/munarium-lens:X.Y.Z`, signs it, signs the binaries, creates
   provenance attestations and creates a draft GitHub Release. The pulled-image
   jobs verify the signature and smoke test on each architecture.
4. Review the pulled-image jobs and release assets, write the release notes,
   and publish the draft manually. Record any qualification evidence separately;
   this workflow does not qualify a production model or publish model bundles.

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
above is exact and applies to this workflow on `main`.

## Verify a binary

Download the binary for the host architecture, `SHA256SUMS`, its matching
`.sigstore.json` bundle, and the provenance bundle from the GitHub Release.
From the directory containing the files, replace `ARCH` with `amd64` or
`arm64`:

```sh
sha256sum --ignore-missing -c SHA256SUMS
cosign verify-blob \
  --bundle munarium-lens-linux-ARCH.sigstore.json \
  --certificate-identity 'https://github.com/iokaio/munarium-lens/.github/workflows/release.yml@refs/heads/main' \
  --certificate-oidc-issuer 'https://token.actions.githubusercontent.com' \
  munarium-lens-linux-ARCH
gh attestation verify munarium-lens-linux-ARCH --repo iokaio/munarium-lens --bundle provenance.intoto.jsonl
chmod +x munarium-lens-linux-ARCH
```

Check that the checksum command reports the downloaded binary as `OK`. The
checksum alone does not establish the publisher's identity.
