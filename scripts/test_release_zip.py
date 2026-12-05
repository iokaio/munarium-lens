# SPDX-License-Identifier: Apache-2.0
from pathlib import Path
import os
import tempfile
import unittest
import zipfile
import release_zip


class ZipTest(unittest.TestCase):
    def test_package_is_deterministic_and_contains_expected_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            source = root / 'source'
            source.mkdir()
            (source / 'onnxruntime.dll').write_bytes(b'dll')
            (source / 'munarium-lens.exe').write_bytes(b'bin')
            release_zip.create(source, root / 'one.zip')
            os.utime(source / 'onnxruntime.dll', (1800000000, 1800000000))
            release_zip.create(source, root / 'two.zip')
            self.assertEqual((root / 'one.zip').read_bytes(), (root / 'two.zip').read_bytes())
            with zipfile.ZipFile(root / 'one.zip') as archive:
                self.assertEqual(archive.namelist(), ['munarium-lens.exe', 'onnxruntime.dll'])
            with self.assertRaises(ValueError):
                release_zip.create(source, root / 'one.zip')


if __name__ == '__main__':
    unittest.main()
