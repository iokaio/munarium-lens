# SPDX-License-Identifier: Apache-2.0
"""Exercise real INT8 models in an archive or a running container."""
import argparse
import json
import math
import os
import socket
import subprocess
import time
import urllib.error
import urllib.request


def request(base, path, payload=None):
    data = None if payload is None else json.dumps(payload).encode()
    req = urllib.request.Request(base + path, data=data, headers={'Content-Type': 'application/json'})
    with urllib.request.urlopen(req, timeout=30) as response:
        return json.load(response)


def smoke(base, precision):
    for _ in range(120):
        try:
            ready = request(base, '/readyz')
            if ready:
                break
        except (OSError, ValueError, urllib.error.URLError):
            time.sleep(1)
    else:
        raise RuntimeError('readiness timed out')
    embed = request(base, '/v1/embeddings', {'model': 'gte-modernbert-base-' + precision, 'input': ['An orchard grows fruit.']})
    rerank = request(base, '/v1/rerank', {'model': 'gte-reranker-modernbert-base-' + precision, 'query': 'orchard fruit', 'documents': ['An orchard grows fruit.', 'A library lends books.']})
    if len(embed['data'][0]['embedding']) != 768 or len(rerank['results']) != 2 or not all(math.isfinite(r['relevance_score']) for r in rerank['results']):
        raise RuntimeError('unexpected inference result')
    print(precision + ' embedding and reranking smoke passed')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument('--binary')
    group.add_argument('--url')
    parser.add_argument('--precision', choices=['int8', 'f16'], default='int8')
    args = parser.parse_args()
    if args.url:
        smoke(args.url, args.precision)
        return
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        port = listener.getsockname()[1]
    env = {k: v for k, v in os.environ.items() if not k.startswith('LENS_')}
    env.update(LENS_DEVICE='cpu', LENS_PORT=str(port))
    process = subprocess.Popen([os.path.abspath(args.binary)], env=env)
    try:
        smoke('http://127.0.0.1:' + str(port), args.precision)
    finally:
        process.terminate()
        process.wait(timeout=30)

if __name__ == '__main__':
    main()
