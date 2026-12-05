# SPDX-License-Identifier: Apache-2.0
import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest
import release_visibility


class Registry:
    def __init__(self, data=None, error=None):
        self.data, self.error = data, error
    def request(self, path):
        if self.error:
            raise self.error
        return io.BytesIO(json.dumps(self.data).encode())


class VisibilityTest(unittest.TestCase):
    def test_public_enables_anonymous_verification(self):
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / 'out'
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertTrue(release_visibility.report(Registry({'visibility': 'public'}), output))
            self.assertEqual(output.read_text(), 'public=true\n')

    def test_private_or_error_warns_without_failing(self):
        for registry in (Registry({'visibility': 'private'}), Registry(error=RuntimeError('synthetic-token'))):
            with self.subTest(registry=registry), tempfile.TemporaryDirectory() as tmp:
                output = Path(tmp) / 'out'
                captured = io.StringIO()
                with contextlib.redirect_stdout(captured):
                    self.assertFalse(release_visibility.report(registry, output))
                self.assertEqual(output.read_text(), 'public=false\n')
                self.assertIn('::warning::', captured.getvalue())
                self.assertNotIn('synthetic-token', captured.getvalue())


if __name__ == '__main__':
    unittest.main()
