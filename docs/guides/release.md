<!-- SPDX-License-Identifier: Apache-2.0 -->
# Releasing Lens

Lens publishes the default Cargo feature set: the reference backend only. It
is intended for protocol checks, not retrieval; model bundles are managed
separately. The crate is not published. Version `0.0.0` may be rehearsed but
cannot be published by this workflow.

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
