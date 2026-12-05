# SPDX-License-Identifier: Apache-2.0
"""Create or resume a draft release without replacing existing assets."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

IDENTITY = 'https://github.com/iokaio/munarium-lens/.github/workflows/release.yml@refs/heads/main'
ISSUER = 'https://token.actions.githubusercontent.com'
VERSION = re.compile(r'(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\Z')


def run(command, **kwargs):
    return subprocess.run(command, **kwargs)


def ensure_release(version, assets, execute=run):
    if not VERSION.fullmatch(version):
        raise ValueError('invalid release version')
    files = {Path(path).name: Path(path) for path in assets}
    if len(files) != len(assets) or not all(path.is_file() for path in files.values()):
        raise ValueError('missing or duplicate release asset')
    tag = 'v' + version
    query = execute(['gh', 'api', 'repos/iokaio/munarium-lens/releases/tags/' + tag],
                    capture_output=True, text=True)
    if query.returncode:
        if not re.search(r'\bHTTP 404\b', query.stderr):
            raise ValueError('could not determine whether the release exists')
        execute(['gh', 'release', 'create', tag, '--verify-tag', '--draft', '--title',
                 'Lens ' + version, '--notes',
                 'Maintainer: review the evidence and write release notes before publishing this draft.',
                 *map(str, files.values())], check=True)
        return
    release = json.loads(query.stdout)
    if release.get('tag_name') != tag or not isinstance(release.get('assets'), list):
        raise ValueError('existing release identity is invalid')
    remote = {item['name']: item for item in release['assets']}
    if len(remote) != len(release['assets']):
        raise ValueError('duplicate existing release asset')
    missing = []
    with tempfile.TemporaryDirectory(prefix='lens-release-verify-') as temporary:
        for name, path in files.items():
            if name not in remote:
                missing.append(path)
                continue
            if name.endswith('.sigstore.json') or name == 'provenance.intoto.jsonl':
                execute(['gh', 'release', 'download', tag, '--pattern', name, '--dir', temporary], check=True)
                downloaded = Path(temporary) / name
                if name.endswith('.sigstore.json'):
                    payload = files.get(name.removesuffix('.sigstore.json'))
                    if payload is None:
                        raise ValueError('signature has no matching payload')
                    execute(['cosign', 'verify-blob', '--bundle', str(downloaded),
                             '--certificate-identity', IDENTITY, '--certificate-oidc-issuer', ISSUER,
                             str(payload)], check=True, stdout=subprocess.DEVNULL)
                else:
                    for binary in (p for n, p in files.items() if (n.startswith('munarium-lens-') or n.startswith('model-')) and not n.endswith('.json')):
                        execute(['gh', 'attestation', 'verify', str(binary), '--repo',
                                 'iokaio/munarium-lens', '--bundle', str(downloaded)],
                                check=True, stdout=subprocess.DEVNULL)
            else:
                with path.open('rb') as stream:
                    expected = 'sha256:' + hashlib.file_digest(stream, 'sha256').hexdigest()
                if remote[name].get('digest') != expected:
                    raise ValueError('existing release asset differs from certified bytes')
    if missing:
        if not release.get('draft'):
            raise ValueError('published release is missing required assets')
        execute(['gh', 'release', 'upload', tag, *map(str, missing)], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--version', required=True)
    parser.add_argument('assets', nargs='+')
    args = parser.parse_args()
    ensure_release(args.version, args.assets)


if __name__ == '__main__':
    main()
