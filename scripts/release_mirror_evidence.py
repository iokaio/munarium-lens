# SPDX-License-Identifier: Apache-2.0
"""Resolve a release's certified image digests from its authenticated evidence."""
import argparse
import hashlib
import json
import os
import re
import subprocess

from release_registry import DIGEST, REVISION, VERSION
from release_dockerhub import SOURCE, resolve


def parse_evidence(data):
    try:
        lines = data.decode('utf-8').splitlines()
    except UnicodeDecodeError as error:
        raise ValueError('invalid release evidence') from error
    if len(lines) < 12 or any(not re.fullmatch(r'(?:model-file=[A-Za-z0-9_./-]+ sha256=|sbom-sha256=)[a-f0-9]{64}', line) for line in lines[12:]):
        raise ValueError('invalid release evidence length')
    rows = []
    for start in range(0, 12, 4):
        row = {}
        for line in lines[start:start + 4]:
            key, sep, value = line.partition('=')
            if not sep or key in row:
                raise ValueError('invalid release evidence field')
            row[key] = value
        if set(row) != {'architecture', 'image', 'source', 'checks'}:
            raise ValueError('invalid release evidence fields')
        if not DIGEST.fullmatch(row['image']) or not REVISION.fullmatch(row['source']):
            raise ValueError('invalid release evidence identity')
        rows.append(row)
    amd, arm, cuda = rows
    if (amd['architecture'] != 'amd64' or arm['architecture'] != 'arm64'
            or cuda['architecture'] != 'amd64'
            or amd['checks'] != 'lens-cpu,smoke,trivy'
            or arm['checks'] != amd['checks']
            or cuda['checks'] != 'cuda-build,smoke-no-gpu,trivy'
            or amd['image'] != arm['image']
            or len({row['source'] for row in rows}) != 1):
        raise ValueError('release evidence is inconsistent')
    return amd['source'], amd['image'], cuda['image']


def select_release(pages, version):
    if not VERSION.fullmatch(version) or version == '0.0.0':
        raise ValueError('invalid version')
    matches = [release for page in pages for release in page
               if isinstance(release, dict) and release.get('tag_name') == 'v' + version]
    if len(matches) != 1 or not isinstance(matches[0].get('id'), int):
        raise ValueError('release not found or ambiguous')
    return matches[0]['id']


def select_asset(release):
    assets = release.get('assets')
    if not isinstance(assets, list):
        raise ValueError('invalid release assets')
    matches = [asset for asset in assets if isinstance(asset, dict) and asset.get('name') == 'release-evidence.txt']
    if len(matches) != 1 or not isinstance(matches[0].get('id'), int) or not DIGEST.fullmatch(matches[0].get('digest', '')):
        raise ValueError('release evidence asset missing or invalid')
    return matches[0]['id'], matches[0]['digest']


def certify(version, pages, release, data, tag_commit, source_digests):
    if select_release(pages, version) != release.get('id') or release.get('tag_name') != 'v' + version:
        raise ValueError('release identity mismatch')
    _, asset_digest = select_asset(release)
    if 'sha256:' + hashlib.sha256(data).hexdigest() != asset_digest:
        raise ValueError('release evidence asset digest mismatch')
    revision, cpu, cuda = parse_evidence(data)
    if revision != tag_commit or source_digests != (cpu, cuda):
        raise ValueError('release evidence disagrees with tag or GHCR')
    return revision, cpu, cuda


def command(*args):
    return subprocess.check_output(args)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--version', required=True)
    args = parser.parse_args()
    if not VERSION.fullmatch(args.version) or args.version == '0.0.0':
        raise ValueError('invalid version')
    pages = json.loads(command('gh', 'api', '--paginate', '--slurp', 'repos/iokaio/munarium-lens/releases?per_page=100'))
    release_id = select_release(pages, args.version)
    release = json.loads(command('gh', 'api', f'repos/iokaio/munarium-lens/releases/{release_id}'))
    asset_id, _ = select_asset(release)
    data = command('gh', 'api', '-H', 'Accept: application/octet-stream',
                   f'repos/iokaio/munarium-lens/releases/assets/{asset_id}')
    tag = 'refs/tags/v' + args.version
    if command('git', 'cat-file', '-t', tag).strip() != b'tag':
        raise ValueError('release tag must be annotated')
    tag_commit = command('git', 'rev-parse', tag + '^{commit}').decode().strip()
    source_digests = (resolve(SOURCE + ':' + args.version), resolve(SOURCE + ':' + args.version + '-cuda'))
    revision, cpu, cuda = certify(args.version, pages, release, data, tag_commit, source_digests)
    if (resolve(SOURCE + ':sha-' + revision), resolve(SOURCE + ':sha-' + revision + '-cuda')) != (cpu, cuda):
        raise ValueError('GHCR revision tags disagree with release evidence')
    with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as output:
        output.write(f'revision={revision}\ncpu={cpu}\ncuda={cuda}\n')
    print('Release evidence and GHCR tags agree')


if __name__ == '__main__':
    main()
