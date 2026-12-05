# SPDX-License-Identifier: Apache-2.0
"""Check GitHub Packages release tags and publish only a certified, signed digest."""
import argparse
import json
import os
import re
import subprocess
import time
import urllib.error
import urllib.request

IMAGE = 'ghcr.io/iokaio/munarium-lens'
IDENTITY = 'https://github.com/iokaio/munarium-lens/.github/workflows/release.yml@refs/heads/main'
ISSUER = 'https://token.actions.githubusercontent.com'
VERSION = re.compile(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\Z')
REVISION = re.compile(r'[0-9a-f]{40}\Z')
DIGEST = re.compile(r'sha256:[0-9a-f]{64}\Z')
API = 'https://api.github.com/orgs/iokaio/packages/container/munarium-lens'


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise ValueError('package API redirected')


class GitHubPackages:
    """Read fixed-origin package versions using the job's read-only token."""
    def __init__(self, token, opener=None):
        if not token:
            raise ValueError('package API token is required')
        self._token = token
        self._opener = opener or urllib.request.build_opener(NoRedirect())
        self._tags = {}

    def request(self, path):
        request = urllib.request.Request(API + path,
            headers={'Authorization': 'Bearer ' + self._token,
                     'Accept': 'application/vnd.github+json',
                     'X-GitHub-Api-Version': '2022-11-28',
                     'User-Agent': 'lens-release-check'})
        return self._opener.open(request, timeout=30)

    def tags(self):
        tags = {}
        for page in range(1, 101):
            try:
                with self.request(f'/versions?per_page=100&page={page}') as response:
                    versions = json.load(response)
            except urllib.error.HTTPError as error:
                if page == 1 and error.code == 404:
                    self._tags = {}
                    return set()
                raise
            if not isinstance(versions, list):
                raise ValueError('invalid package versions response')
            for version in versions:
                if not isinstance(version, dict):
                    raise ValueError('invalid package version')
                digest = version.get('name', '')
                metadata = version.get('metadata')
                if not isinstance(digest, str) or not DIGEST.fullmatch(digest) or not isinstance(metadata, dict):
                    raise ValueError('invalid package version identity')
                container = metadata.get('container')
                if not isinstance(container, dict) or not isinstance(container.get('tags'), list):
                    raise ValueError('invalid package version tags')
                for tag in container['tags']:
                    if not isinstance(tag, str) or not re.fullmatch(r'[A-Za-z0-9_.-]+', tag):
                        raise ValueError('invalid package tag')
                    if tag in tags and tags[tag] != digest:
                        raise ValueError('package tag resolves to multiple digests')
                    tags[tag] = digest
            if len(versions) < 100:
                self._tags = tags
                return set(tags)
        raise ValueError('package versions exceed pagination limit')

    def digest(self, tag):
        if not re.fullmatch(r'[A-Za-z0-9_.-]+', tag):
            raise ValueError('invalid tag')
        return self._tags.get(tag)


def wait_tag(registry, tag, expected, attempts=20, pause=time.sleep):
    for attempt in range(attempts):
        registry.tags()
        observed = registry.digest(tag)
        if observed == expected:
            return
        if observed is not None and expected is not None:
            raise ValueError('registry tag has an unexpected digest')
        if attempt + 1 < attempts:
            pause(1)
    raise ValueError('package tag did not reach the expected state')


def check(registry, version, revision, publish, digest=None, variant='cpu'):
    if not VERSION.fullmatch(version) or not REVISION.fullmatch(revision):
        raise ValueError('invalid release identity')
    if variant not in ('cpu', 'cuda'):
        raise ValueError('invalid image variant')
    if digest is not None and not DIGEST.fullmatch(digest):
        raise ValueError('invalid certified digest')
    tags = registry.tags()
    current = tuple(map(int, version.split('.')))
    suffix = '-cuda' if variant == 'cuda' else ''
    stable = []
    for tag in tags:
        number = tag.removesuffix(suffix) if suffix and tag.endswith(suffix) else tag if not suffix else ''
        if VERSION.fullmatch(number):
            stable.append((tag, tuple(map(int, number.split('.')))))
    if any(number > current for _, number in stable):
        raise ValueError('release could move latest backward')
    latest = 'latest' + suffix
    if latest in tags:
        latest_digest = registry.digest(latest)
        if not any(registry.digest(tag) == latest_digest for tag, _ in stable):
            raise ValueError('latest does not match a known release version')
    for tag in (version + suffix, 'sha-' + revision + suffix):
        if tag in tags:
            if not publish:
                raise ValueError('immutable release tag already exists')
            if digest is not None and registry.digest(tag) != digest:
                raise ValueError('existing immutable tag has another digest')
    return tags


def publish(registry, version, revision, digest, run=subprocess.run, variant='cpu'):
    tags = check(registry, version, revision, True, digest, variant)
    suffix = '-cuda' if variant == 'cuda' else ''
    sha = 'sha-' + revision + suffix
    created = sha not in tags
    reference = IMAGE + '@' + digest
    if created and any(registry.digest(tag) == digest for tag in tags):
        # If these bytes are already tagged, deleting their manifest on a
        # later failure would remove existing aliases. Require an existing
        # valid signature before creating another reference to them.
        run(['cosign', 'verify', '--certificate-identity', IDENTITY,
             '--certificate-oidc-issuer', ISSUER, reference], check=True, stdout=subprocess.DEVNULL)
    signed = False
    try:
        if sha not in tags:
            source = 'oci:oci-cuda:release' if variant == 'cuda' else 'oci:image:release'
            run(['skopeo', 'copy', '--all', '--preserve-digests', source,
                 'docker://' + IMAGE + ':' + sha], check=True)
        run(['cosign', 'sign', '--yes', reference], check=True)
        run(['cosign', 'verify', '--certificate-identity', IDENTITY,
             '--certificate-oidc-issuer', ISSUER, reference], check=True, stdout=subprocess.DEVNULL)
        signed = True
        wait_tag(registry, sha, digest)
    except Exception:
        # A failed signer must not leave our new candidate public. A registry
        # digest deletion can remove all aliases, so refuse cleanup if any
        # other tag points to these bytes or the candidate changed.
        if created and not signed:
            registry.tags()
            if registry.digest(sha) == digest:
                other = registry.tags() - {sha}
                if any(registry.digest(tag) == digest for tag in other):
                    raise RuntimeError('cannot safely remove unsigned candidate with other aliases')
                run(['skopeo', 'delete', 'docker://' + IMAGE + ':' + sha], check=True)
                wait_tag(registry, sha, None)
        raise
    # Recheck immutable tags and version ordering after signing and before aliases.
    tags = check(registry, version, revision, True, digest, variant)
    if registry.digest(sha) != digest:
        raise ValueError('revision tag changed before promotion')
    for tag in (version + suffix, '.'.join(version.split('.')[:2]) + suffix, 'latest' + suffix):
        if tag != version + suffix or tag not in tags:
            run(['skopeo', 'copy', '--all', '--preserve-digests',
                 'docker://' + reference, 'docker://' + IMAGE + ':' + tag], check=True)
        wait_tag(registry, tag, digest)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=('plan', 'publish'))
    parser.add_argument('--version', required=True)
    parser.add_argument('--revision', required=True)
    parser.add_argument('--digest')
    parser.add_argument('--variant', choices=('cpu', 'cuda'), default='cpu')
    parser.add_argument('--publish-run', action='store_true')
    args = parser.parse_args()
    registry = GitHubPackages(os.environ.get('GH_TOKEN'))
    if args.mode == 'plan':
        check(registry, args.version, args.revision, args.publish_run, args.digest, args.variant)
    else:
        if args.digest is None:
            raise ValueError('certified digest is required')
        publish(registry, args.version, args.revision, args.digest, variant=args.variant)
    print('Registry release checks passed')


if __name__ == '__main__':
    main()
