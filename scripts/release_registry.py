# SPDX-License-Identifier: Apache-2.0
"""Check public GHCR release tags and publish only a certified, signed digest."""
import argparse
import json
import re
import subprocess
import urllib.error
import urllib.parse
import urllib.request

IMAGE = 'ghcr.io/iokaio/munarium-lens'
IDENTITY = 'https://github.com/iokaio/munarium-lens/.github/workflows/release.yml@refs/heads/main'
ISSUER = 'https://token.actions.githubusercontent.com'
VERSION = re.compile(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\Z')
REVISION = re.compile(r'[0-9a-f]{40}\Z')
DIGEST = re.compile(r'sha256:[0-9a-f]{64}\Z')
ACCEPT = ', '.join(('application/vnd.oci.image.index.v1+json',
                    'application/vnd.docker.distribution.manifest.list.v2+json',
                    'application/vnd.oci.image.manifest.v1+json',
                    'application/vnd.docker.distribution.manifest.v2+json'))


class PublicRegistry:
    """Only anonymous, fixed-origin reads; access or transport errors fail closed."""
    def __init__(self):
        query = urllib.parse.urlencode({'service': 'ghcr.io', 'scope': 'repository:iokaio/munarium-lens:pull'})
        with urllib.request.urlopen('https://ghcr.io/token?' + query, timeout=30) as response:
            self.token = json.load(response)['token']

    def request(self, path, method='GET'):
        request = urllib.request.Request('https://ghcr.io/v2/iokaio/munarium-lens/' + path,
            headers={'Authorization': 'Bearer ' + self.token, 'Accept': ACCEPT,
                     'User-Agent': 'lens-release-check'}, method=method)
        return urllib.request.urlopen(request, timeout=30)

    def tags(self):
        with self.request('tags/list?n=10000') as response:
            if response.headers.get('Link'):
                raise ValueError('registry tag list is incomplete')
            tags = json.load(response).get('tags') or []
        if not isinstance(tags, list) or not all(isinstance(tag, str) for tag in tags):
            raise ValueError('invalid registry tag list')
        return set(tags)

    def digest(self, tag):
        if not re.fullmatch(r'[A-Za-z0-9_.-]+', tag):
            raise ValueError('invalid tag')
        try:
            with self.request('manifests/' + tag, 'HEAD') as response:
                digest = response.headers.get('Docker-Content-Digest', '')
        except urllib.error.HTTPError as error:
            if error.code == 404:
                return None
            raise
        if not DIGEST.fullmatch(digest):
            raise ValueError('registry returned an invalid digest')
        return digest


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
    try:
        if sha not in tags:
            source = 'oci:oci-cuda:release' if variant == 'cuda' else 'oci:image:release'
            run(['skopeo', 'copy', '--all', '--preserve-digests', source,
                 'docker://' + IMAGE + ':' + sha], check=True)
        if registry.digest(sha) != digest:
            raise ValueError('revision tag differs from certified digest')
        run(['cosign', 'sign', '--yes', reference], check=True)
        run(['cosign', 'verify', '--certificate-identity', IDENTITY,
             '--certificate-oidc-issuer', ISSUER, reference], check=True, stdout=subprocess.DEVNULL)
    except Exception:
        # A failed signer must not leave our new candidate public. A registry
        # digest deletion can remove all aliases, so refuse cleanup if any
        # other tag points to these bytes or the candidate changed.
        if created and registry.digest(sha) == digest:
            other = registry.tags() - {sha}
            if any(registry.digest(tag) == digest for tag in other):
                raise RuntimeError('cannot safely remove unsigned candidate with other aliases')
            run(['skopeo', 'delete', 'docker://' + IMAGE + ':' + sha], check=True)
            if registry.digest(sha) is not None:
                raise RuntimeError('unsigned candidate cleanup did not complete')
        raise
    # Recheck immutable tags and version ordering after signing and before aliases.
    tags = check(registry, version, revision, True, digest, variant)
    if registry.digest(sha) != digest:
        raise ValueError('revision tag changed before promotion')
    for tag in (version + suffix, '.'.join(version.split('.')[:2]) + suffix, 'latest' + suffix):
        if tag != version + suffix or tag not in tags:
            run(['skopeo', 'copy', '--all', '--preserve-digests',
                 'docker://' + reference, 'docker://' + IMAGE + ':' + tag], check=True)
        if registry.digest(tag) != digest:
            raise ValueError('promoted tag differs from certified digest')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mode', choices=('plan', 'publish'))
    parser.add_argument('--version', required=True)
    parser.add_argument('--revision', required=True)
    parser.add_argument('--digest')
    parser.add_argument('--variant', choices=('cpu', 'cuda'), default='cpu')
    parser.add_argument('--publish-run', action='store_true')
    args = parser.parse_args()
    registry = PublicRegistry()
    if args.mode == 'plan':
        check(registry, args.version, args.revision, args.publish_run, args.digest, args.variant)
    else:
        if args.digest is None:
            raise ValueError('certified digest is required')
        publish(registry, args.version, args.revision, args.digest, variant=args.variant)
    print('Registry release checks passed')


if __name__ == '__main__':
    main()
