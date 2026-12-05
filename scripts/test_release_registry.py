# SPDX-License-Identifier: Apache-2.0
import unittest
import io
import json
import urllib.error
from types import SimpleNamespace
import release_registry as release


class Registry:
    def __init__(self, tags=None):
        self.values = dict(tags or {})
    def tags(self):
        return set(self.values)
    def digest(self, tag):
        return self.values.get(tag)


class RegistryTest(unittest.TestCase):
    version = '1.5.1'
    revision = 'a' * 40
    digest = 'sha256:' + 'b' * 64

    def test_rehearsal_rejects_existing_version_and_newer_version(self):
        for tag in ('1.5.1', '1.6.0', 'sha-' + self.revision):
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                release.check(Registry({tag: self.digest}), self.version, self.revision, False)

    def test_latest_must_match_a_known_stable_release(self):
        with self.assertRaisesRegex(ValueError, 'latest does not match'):
            release.check(Registry({'latest': self.digest}), self.version, self.revision, False)
        release.check(Registry({'latest': self.digest, '1.4.0': self.digest}), self.version, self.revision, False)

    def test_publish_accepts_only_matching_immutable_tags(self):
        tags = {'1.5.1': self.digest, 'sha-' + self.revision: self.digest}
        release.check(Registry(tags), self.version, self.revision, True, self.digest)
        for tag in tags:
            bad = dict(tags)
            bad[tag] = 'sha256:' + 'c' * 64
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                release.check(Registry(bad), self.version, self.revision, True, self.digest)

    def test_publish_signs_and_verifies_before_moving_version_aliases(self):
        registry = Registry()
        calls = []
        def run(command, **_kwargs):
            calls.append(command)
            if command[:2] == ['skopeo', 'copy']:
                registry.values[command[-1].rsplit(':', 1)[1]] = self.digest
            return SimpleNamespace(returncode=0)
        release.publish(registry, self.version, self.revision, self.digest, run)
        self.assertTrue(calls[0][-1].endswith(':sha-' + self.revision))
        self.assertEqual(calls[1][:2], ['cosign', 'sign'])
        self.assertEqual(calls[2][:2], ['cosign', 'verify'])
        self.assertEqual([c[-1].rsplit(':', 1)[1] for c in calls[3:]], ['1.5.1', '1.5', 'latest'])

    def test_signature_failure_never_moves_aliases(self):
        registry = Registry()
        calls = []
        def run(command, **_kwargs):
            calls.append(command)
            if command[:2] == ['skopeo', 'copy']:
                registry.values[command[-1].rsplit(':', 1)[1]] = self.digest
            if command[:2] == ['skopeo', 'delete']:
                del registry.values[command[-1].rsplit(':', 1)[1]]
            if command[:2] == ['cosign', 'verify']:
                raise RuntimeError('signature failure')
        with self.assertRaises(RuntimeError):
            release.publish(registry, self.version, self.revision, self.digest, run)
        self.assertEqual(set(registry.values), set())

    def test_signature_failure_does_not_delete_a_shared_digest(self):
        registry = Registry({'other-tag': self.digest})
        calls = []
        def run(command, **_kwargs):
            calls.append(command)
            if command[:2] == ['skopeo', 'copy']:
                registry.values[command[-1].rsplit(':', 1)[1]] = self.digest
            if command[:2] == ['cosign', 'verify']:
                raise RuntimeError('signature failure')
        with self.assertRaisesRegex(RuntimeError, 'signature failure'):
            release.publish(registry, self.version, self.revision, self.digest, run)
        self.assertFalse(any(c[:2] == ['skopeo', 'delete'] for c in calls))
        self.assertNotIn('sha-' + self.revision, registry.values)

    def test_interrupted_copy_removes_new_candidate(self):
        registry = Registry()
        def run(command, **_kwargs):
            if command[:2] == ['skopeo', 'copy']:
                registry.values['sha-' + self.revision] = self.digest
                raise RuntimeError('copy interrupted')
            if command[:2] == ['skopeo', 'delete']:
                del registry.values['sha-' + self.revision]
        with self.assertRaisesRegex(RuntimeError, 'copy interrupted'):
            release.publish(registry, self.version, self.revision, self.digest, run)
        self.assertEqual(registry.values, {})

    def test_api_error_after_verified_signature_preserves_candidate(self):
        class FailingRegistry(Registry):
            def tags(self):
                if self.values:
                    raise RuntimeError('API unavailable')
                return super().tags()
        registry = FailingRegistry()
        calls = []
        def run(command, **_kwargs):
            calls.append(command)
            if command[:2] == ['skopeo', 'copy']:
                registry.values['sha-' + self.revision] = self.digest
        with self.assertRaisesRegex(RuntimeError, 'API unavailable'):
            release.publish(registry, self.version, self.revision, self.digest, run)
        self.assertEqual(registry.values, {'sha-' + self.revision: self.digest})
        self.assertFalse(any(command[:2] == ['skopeo', 'delete'] for command in calls))

    def test_matching_retry_does_not_repush_immutable_tags(self):
        registry = Registry({'1.5.1': self.digest, 'sha-' + self.revision: self.digest})
        calls = []
        def run(command, **_kwargs):
            calls.append(command)
            if command[:2] == ['skopeo', 'copy']:
                registry.values[command[-1].rsplit(':', 1)[1]] = self.digest
        release.publish(registry, self.version, self.revision, self.digest, run)
        copied = [c[-1].rsplit(':', 1)[1] for c in calls if c[:2] == ['skopeo', 'copy']]
        self.assertEqual(copied, ['1.5', 'latest'])

    def test_cuda_variant_has_independent_version_and_aliases(self):
        registry = Registry({'1.6.0': self.digest})
        calls = []
        def run(command, **_kwargs):
            calls.append(command)
            if command[:2] == ['skopeo', 'copy']:
                registry.values[command[-1].rsplit(':', 1)[1]] = self.digest
        release.publish(registry, self.version, self.revision, self.digest, run, variant='cuda')
        copied = [c[-1].rsplit(':', 1)[1] for c in calls if c[:2] == ['skopeo', 'copy']]
        self.assertEqual(copied, ['sha-' + self.revision + '-cuda', '1.5.1-cuda', '1.5-cuda', 'latest-cuda'])
        with self.assertRaises(ValueError):
            release.check(Registry({'1.6.0-cuda': self.digest}), self.version, self.revision, False, variant='cuda')


class PackageApiTest(unittest.TestCase):
    digest = 'sha256:' + 'b' * 64

    class Opener:
        def __init__(self, responses):
            self.responses = iter(responses)
            self.urls = []
            self.requests = []
        def open(self, request, timeout):
            self.urls.append(request.full_url)
            self.requests.append(request)
            result = next(self.responses)
            if isinstance(result, Exception):
                raise result
            return io.BytesIO(json.dumps(result).encode())

    def version(self, digest, tags):
        return {'name': digest, 'metadata': {'container': {'tags': tags}}}

    def test_404_on_first_page_means_first_release(self):
        error = urllib.error.HTTPError('https://api.github.com/', 404, 'missing', {}, None)
        api = release.GitHubPackages('synthetic-token', self.Opener([error]))
        self.assertEqual(api.tags(), set())
        self.assertIsNone(api.digest('latest'))

    def test_other_errors_and_later_404_fail_closed(self):
        for error_code in (401, 403, 429, 500):
            error = urllib.error.HTTPError('https://api.github.com/', error_code, 'error', {}, None)
            with self.subTest(error_code=error_code), self.assertRaises(urllib.error.HTTPError):
                release.GitHubPackages('synthetic-token', self.Opener([error])).tags()
        versions = [self.version(self.digest, []) for _ in range(100)]
        error = urllib.error.HTTPError('https://api.github.com/', 404, 'missing', {}, None)
        with self.assertRaises(urllib.error.HTTPError):
            release.GitHubPackages('synthetic-token', self.Opener([versions, error])).tags()

    def test_reads_pages_and_maps_tags_to_verified_digest(self):
        first = [self.version(self.digest, []) for _ in range(100)]
        second = [self.version(self.digest, ['1.5.1', 'latest'])]
        opener = self.Opener([first, second])
        api = release.GitHubPackages('synthetic-token', opener)
        self.assertEqual(api.tags(), {'1.5.1', 'latest'})
        self.assertEqual(api.digest('1.5.1'), self.digest)
        self.assertTrue(opener.urls[1].endswith('page=2'))
        self.assertNotIn('synthetic-token', opener.urls[0])
        self.assertEqual(opener.requests[0].get_header('Authorization'), 'Bearer synthetic-token')

    def test_redirects_are_refused_before_following(self):
        with self.assertRaisesRegex(ValueError, 'redirected'):
            release.NoRedirect().redirect_request(None, None, 302, 'redirect', {}, 'https://example.invalid/')

    def test_duplicate_tags_and_invalid_payload_fail(self):
        other = 'sha256:' + 'c' * 64
        cases = [[self.version(self.digest, ['latest']), self.version(other, ['latest'])],
                 [{'name': 'not-a-digest', 'metadata': {'container': {'tags': []}}}],
                 [{'name': self.digest, 'metadata': {'container': {'tags': ['bad/tag']}}}],
                 {'not': 'a list'}]
        for value in cases:
            with self.subTest(value=value), self.assertRaises(ValueError):
                release.GitHubPackages('synthetic-token', self.Opener([value])).tags()

    def test_wait_reloads_until_published_or_deleted(self):
        registry = Registry()
        calls = []
        def update(_seconds):
            calls.append(1)
            registry.values['latest'] = self.digest
        release.wait_tag(registry, 'latest', self.digest, attempts=2, pause=update)
        self.assertEqual(len(calls), 1)
        with self.assertRaisesRegex(ValueError, 'unexpected digest'):
            release.wait_tag(registry, 'latest', 'sha256:' + 'c' * 64, attempts=2, pause=update)


if __name__ == '__main__':
    unittest.main()
