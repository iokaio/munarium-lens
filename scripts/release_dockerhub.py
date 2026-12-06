# SPDX-License-Identifier: Apache-2.0
"""Copy certified GHCR images to Docker Hub, sign, and promote their tags."""
import argparse
import json
import re
import subprocess
import time
import urllib.error
import urllib.parse
import urllib.request

from release_registry import DIGEST, IDENTITY, ISSUER, REVISION, VERSION, NoRedirect

SOURCE = 'ghcr.io/iokaio/munarium-lens'
DESTINATION = 'docker.io/iokaio/munarium-lens'
MIRROR_IDENTITY = 'https://github.com/iokaio/munarium-lens/.github/workflows/release-mirror-dockerhub.yml@refs/heads/main'
HUB = 'https://hub.docker.com/v2/namespaces/iokaio/repositories/munarium-lens/tags'
REGISTRY = 'https://registry-1.docker.io/v2/iokaio/munarium-lens/manifests/'
AUTH = 'https://auth.docker.io/token?service=registry.docker.io&scope=repository%3Aiokaio%2Fmunarium-lens%3Apull'
ACCEPT = ', '.join(('application/vnd.oci.image.index.v1+json',
                    'application/vnd.oci.image.manifest.v1+json',
                    'application/vnd.docker.distribution.manifest.list.v2+json',
                    'application/vnd.docker.distribution.manifest.v2+json'))
TAG = re.compile(r'[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}\Z')


class Hub:
    """List a public repository and resolve tag digests at the registry."""
    def __init__(self, open_url=None):
        self.open = open_url or urllib.request.build_opener(NoRedirect()).open
        self.token = None

    def tags(self):
        names = set()
        for page in range(1, 101):
            with self.open(urllib.request.Request(f'{HUB}?page_size=100&page={page}',
                                                  headers={'User-Agent': 'lens-release'}), timeout=30) as response:
                payload = json.load(response)
            if not isinstance(payload, dict) or 'next' not in payload or not isinstance(payload.get('results'), list):
                raise ValueError('invalid Docker Hub tag listing')
            for entry in payload['results']:
                tag = entry.get('name') if isinstance(entry, dict) else None
                if not isinstance(tag, str) or not TAG.fullmatch(tag):
                    raise ValueError('invalid Docker Hub tag')
                names.add(tag)
            if payload.get('next') is None:
                return names
            if not isinstance(payload['next'], str):
                raise ValueError('invalid Docker Hub pagination')
        raise ValueError('Docker Hub tag listing is too long')

    def _token(self):
        if self.token is None:
            with self.open(urllib.request.Request(AUTH, headers={'User-Agent': 'lens-release'}), timeout=30) as response:
                token = json.load(response).get('token')
            if not isinstance(token, str) or not token:
                raise ValueError('Docker Hub pull token unavailable')
            self.token = token
        return self.token

    def digest(self, tag):
        if not TAG.fullmatch(tag):
            raise ValueError('invalid Docker Hub tag')
        digest = ''
        for attempt in range(2):
            request = urllib.request.Request(REGISTRY + urllib.parse.quote(tag, safe=''), method='HEAD',
                headers={'Authorization': 'Bearer ' + self._token(), 'Accept': ACCEPT, 'User-Agent': 'lens-release'})
            try:
                with self.open(request, timeout=30) as response:
                    digest = response.headers.get('Docker-Content-Digest', '')
                break
            except urllib.error.HTTPError as error:
                if error.code == 404:
                    return None
                if error.code == 401 and attempt == 0:
                    self.token = None
                    continue
                raise
        if not DIGEST.fullmatch(digest):
            raise ValueError('invalid Docker Hub manifest digest')
        return digest


def check(registry, version, revision, digest, variant):
    if not VERSION.fullmatch(version) or version == '0.0.0' or not REVISION.fullmatch(revision) or not DIGEST.fullmatch(digest):
        raise ValueError('invalid release identity')
    if variant not in ('cpu', 'cuda'):
        raise ValueError('invalid image variant')
    suffix = '-cuda' if variant == 'cuda' else ''
    tags = registry.tags()
    current = tuple(map(int, version.split('.')))
    stable = []
    for tag in tags:
        number = tag.removesuffix(suffix) if suffix and tag.endswith(suffix) else tag if not suffix else ''
        if VERSION.fullmatch(number):
            stable.append((tag, tuple(map(int, number.split('.')))))
    if any(number > current for _, number in stable):
        raise ValueError('release could move latest backward')
    latest = registry.digest('latest' + suffix)
    if latest is not None and not any(registry.digest(tag) == latest for tag, _ in stable):
        raise ValueError('latest does not match a known release version')
    for tag in (version + suffix, 'sha-' + revision + suffix):
        existing = registry.digest(tag)
        if existing is not None and existing != digest:
            raise ValueError('existing immutable tag has another digest')
    return tags


def run(command, **kwargs):
    return subprocess.run(command, check=True, **kwargs)


def resolve(image, execute=run):
    result = execute(['crane', 'digest', image], capture_output=True, text=True)
    digest = result.stdout.strip()
    if not DIGEST.fullmatch(digest):
        raise ValueError('registry returned an invalid digest')
    return digest


def verify(image, identity, execute=run):
    execute(['cosign', 'verify', '--certificate-identity', identity,
             '--certificate-oidc-issuer', ISSUER, image], stdout=subprocess.DEVNULL)


def promote(registry, version, revision, digest, variant, identity, execute=run):
    check(registry, version, revision, digest, variant)
    source = SOURCE + '@' + digest
    target = DESTINATION + '@' + digest
    suffix = '-cuda' if variant == 'cuda' else ''
    sha = 'sha-' + revision + suffix
    verify(source, IDENTITY, execute)
    # Stage the manifest by digest without a release tag, then sign it. This
    # keeps a failed signer from leaving an unsigned public image tag, even
    # when the push-only token cannot delete tags.
    execute(['crane', 'copy', source, target])
    if resolve(target, execute) != digest:
        raise ValueError('copied image digest differs from certified digest')
    execute(['cosign', 'sign', '--yes', target])
    verify(target, identity, execute)
    check(registry, version, revision, digest, variant)
    if registry.digest(sha) is None:
        execute(['crane', 'copy', target, DESTINATION + ':' + sha])
    if resolve(DESTINATION + ':' + sha, execute) != digest:
        raise ValueError('revision tag differs from certified digest')
    execute(['cosign', 'sign', '--yes', target])
    verify(target, identity, execute)
    check(registry, version, revision, digest, variant)
    for tag in (version + suffix, '.'.join(version.split('.')[:2]) + suffix, 'latest' + suffix):
        existing = registry.digest(tag)
        if tag == version + suffix and existing is not None:
            if existing != digest:
                raise ValueError('version tag differs from certified digest')
        else:
            execute(['crane', 'copy', target, DESTINATION + ':' + tag])
        if resolve(DESTINATION + ':' + tag, execute) != digest:
            raise ValueError('promoted tag differs from certified digest')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--version', required=True)
    parser.add_argument('--revision', required=True)
    parser.add_argument('--digest', required=True)
    parser.add_argument('--variant', choices=('cpu', 'cuda'), default='cpu')
    parser.add_argument('--identity', choices=('release', 'mirror'), default='release')
    args = parser.parse_args()
    promote(Hub(), args.version, args.revision, args.digest, args.variant,
            IDENTITY if args.identity == 'release' else MIRROR_IDENTITY)
    print('Docker Hub image signed and promoted')


if __name__ == '__main__':
    main()
