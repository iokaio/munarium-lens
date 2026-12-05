# SPDX-License-Identifier: Apache-2.0
import hashlib
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
import release_github


class ReleaseGithubTest(unittest.TestCase):
    def test_matching_release_is_not_reuploaded(self):
        with tempfile.TemporaryDirectory() as tmp:
            asset = Path(tmp) / 'SHA256SUMS'
            asset.write_bytes(b'fixture')
            digest = 'sha256:' + hashlib.sha256(b'fixture').hexdigest()
            data = {'tag_name': 'v1.5.1', 'draft': True, 'assets': [{'name': asset.name, 'digest': digest}]}
            calls = []
            def execute(command, **_kwargs):
                calls.append(command)
                return SimpleNamespace(returncode=0, stdout=json.dumps(data), stderr='')
            release_github.ensure_release('1.5.1', [asset], execute)
            self.assertEqual(len(calls), 1)

    def test_existing_different_asset_refuses(self):
        with tempfile.TemporaryDirectory() as tmp:
            asset = Path(tmp) / 'SHA256SUMS'
            asset.write_bytes(b'fixture')
            data = {'tag_name': 'v1.5.1', 'draft': True, 'assets': [{'name': asset.name, 'digest': 'sha256:' + '0' * 64}]}
            def execute(_command, **_kwargs):
                return SimpleNamespace(returncode=0, stdout=json.dumps(data), stderr='')
            with self.assertRaisesRegex(ValueError, 'differs'):
                release_github.ensure_release('1.5.1', [asset], execute)

    def test_unknown_api_failure_does_not_create_release(self):
        with tempfile.TemporaryDirectory() as tmp:
            asset = Path(tmp) / 'SHA256SUMS'
            asset.write_bytes(b'fixture')
            calls = []
            def execute(command, **_kwargs):
                calls.append(command)
                return SimpleNamespace(returncode=1, stdout='', stderr='HTTP 403')
            with self.assertRaisesRegex(ValueError, 'could not determine'):
                release_github.ensure_release('1.5.1', [asset], execute)
            self.assertEqual(len(calls), 1)

    def test_published_release_with_missing_assets_refuses(self):
        with tempfile.TemporaryDirectory() as tmp:
            asset = Path(tmp) / 'SHA256SUMS'
            asset.write_bytes(b'fixture')
            data = {'tag_name': 'v1.5.1', 'draft': False, 'assets': []}
            def execute(_command, **_kwargs):
                return SimpleNamespace(returncode=0, stdout=json.dumps(data), stderr='')
            with self.assertRaisesRegex(ValueError, 'published release'):
                release_github.ensure_release('1.5.1', [asset], execute)

    def test_draft_retry_uploads_only_missing_assets(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first, second = root / 'SHA256SUMS', root / 'MODEL_SHA256SUMS'
            first.write_bytes(b'one')
            second.write_bytes(b'two')
            digest = 'sha256:' + hashlib.sha256(b'one').hexdigest()
            data = {'tag_name': 'v1.5.1', 'draft': True, 'assets': [{'name': first.name, 'digest': digest}]}
            calls = []
            def execute(command, **_kwargs):
                calls.append(command)
                return SimpleNamespace(returncode=0, stdout=json.dumps(data), stderr='')
            release_github.ensure_release('1.5.1', [first, second], execute)
            self.assertEqual(calls[-1], ['gh', 'release', 'upload', 'v1.5.1', str(second)])

    def test_definite_missing_release_creates_a_draft(self):
        with tempfile.TemporaryDirectory() as tmp:
            asset = Path(tmp) / 'SHA256SUMS'
            asset.write_bytes(b'fixture')
            calls = []
            def execute(command, **_kwargs):
                calls.append(command)
                return SimpleNamespace(returncode=1 if len(calls) == 1 else 0, stdout='', stderr='HTTP 404')
            release_github.ensure_release('1.5.1', [asset], execute)
            self.assertEqual(calls[-1][:4], ['gh', 'release', 'create', 'v1.5.1'])
            self.assertIn('--draft', calls[-1])

    def test_retry_verifies_existing_signature_before_uploading(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            payload = root / 'munarium-lens-windows-amd64.zip'
            signature = root / (payload.name + '.sigstore.json')
            missing = root / 'SHA256SUMS'
            for item in (payload, signature, missing):
                item.write_bytes(b'fixture')
            digest = 'sha256:' + hashlib.sha256(b'fixture').hexdigest()
            data = {'tag_name': 'v1.5.1', 'draft': True, 'assets': [
                {'name': payload.name, 'digest': digest}, {'name': signature.name, 'digest': digest}]}
            calls = []
            def execute(command, **_kwargs):
                calls.append(command)
                if command[:3] == ['gh', 'release', 'download']:
                    (Path(command[-1]) / signature.name).write_bytes(b'bad signature')
                if command[:2] == ['cosign', 'verify-blob']:
                    raise RuntimeError('bad signature')
                return SimpleNamespace(returncode=0, stdout=json.dumps(data), stderr='')
            with self.assertRaisesRegex(RuntimeError, 'bad signature'):
                release_github.ensure_release('1.5.1', [payload, signature, missing], execute)
            self.assertFalse(any(command[:3] == ['gh', 'release', 'upload'] for command in calls))


if __name__ == '__main__':
    unittest.main()
