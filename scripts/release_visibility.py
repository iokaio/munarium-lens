# SPDX-License-Identifier: Apache-2.0
"""Report package visibility without attempting unsupported visibility mutations."""
import json
import os
from pathlib import Path
from release_registry import GitHubPackages


def report(registry, output):
    try:
        with registry.request('') as response:
            data = json.load(response)
        public = isinstance(data, dict) and data.get('visibility') == 'public'
    except Exception:
        public = False
    with Path(output).open('a', encoding='utf-8') as stream:
        stream.write('public=' + ('true' if public else 'false') + '\n')
    if public:
        print('Package visibility is public; anonymous pulled-image checks may run.')
    else:
        print('::warning::Package is private or its visibility could not be verified. '
              'A maintainer must make it public and confirm repository linkage in package settings, '
              'then rerun this workflow for anonymous pulled-image checks.')
    return public


def main():
    output = os.environ['GITHUB_OUTPUT']
    try:
        registry = GitHubPackages(os.environ.get('GH_TOKEN'))
    except ValueError:
        registry = None
    report(registry, output)


if __name__ == '__main__':
    main()
