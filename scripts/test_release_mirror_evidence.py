# SPDX-License-Identifier: Apache-2.0
import hashlib
import unittest
import release_mirror_evidence as mirror


class MirrorEvidenceTests(unittest.TestCase):
    def setUp(self):
        self.rev = 'a' * 40
        self.cpu = 'sha256:' + 'b' * 64
        self.cuda = 'sha256:' + 'c' * 64
        self.data = ''.join(f'architecture={arch}\nimage={digest}\nsource={self.rev}\nchecks={checks}\n'
                            for arch, digest, checks in [('amd64', self.cpu, 'lens-cpu,smoke,trivy'),
                                                         ('arm64', self.cpu, 'lens-cpu,smoke,trivy'),
                                                         ('amd64', self.cuda, 'cuda-build,smoke-no-gpu,trivy')]).encode()
        self.pages = [[{'id': 1, 'tag_name': 'v1.5.1', 'draft': True}]]
        self.release = {'id': 1, 'tag_name': 'v1.5.1', 'assets': [{'id': 2, 'name': 'release-evidence.txt',
                        'digest': 'sha256:' + hashlib.sha256(self.data).hexdigest()}]}

    def test_matches_authenticated_asset_tag_and_registry(self):
        self.assertEqual(mirror.certify('1.5.1', self.pages, self.release, self.data, self.rev,
                                       (self.cpu, self.cuda)), (self.rev, self.cpu, self.cuda))

    def test_refuses_modified_evidence_tag_or_registry(self):
        for data, revision, digests in [(self.data + b'x', self.rev, (self.cpu, self.cuda)),
                                        (self.data, 'f' * 40, (self.cpu, self.cuda)),
                                        (self.data, self.rev, (self.cuda, self.cpu))]:
            with self.subTest(data=data, revision=revision), self.assertRaises(ValueError):
                mirror.certify('1.5.1', self.pages, self.release, data, revision, digests)

    def test_refuses_inconsistent_stage_records(self):
        for invalid in (self.data.replace(b'architecture=arm64', b'architecture=amd64'),
                        self.data.replace(b'checks=cuda-build', b'checks=unknown'),
                        self.data.replace(self.cuda.encode(), self.cpu.encode(), 1).replace(b'checks=lens-cpu', b'checks=bad', 1)):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                mirror.parse_evidence(invalid)

    def test_accepts_inventory_and_rejects_malformed_inventory(self):
        extended = self.data + ('model-file=models/model/onnx/model.onnx sha256=' + 'd' * 64 + '\n' + 'sbom-sha256=' + 'e' * 64 + '\n').encode()
        self.assertEqual(mirror.parse_evidence(extended), (self.rev, self.cpu, self.cuda))
        with self.assertRaises(ValueError):
            mirror.parse_evidence(extended + b'unknown=value\n')

    def test_requires_one_release_and_one_digest_asset(self):
        with self.assertRaises(ValueError):
            mirror.select_release(self.pages + self.pages, '1.5.1')
        with self.assertRaises(ValueError):
            mirror.select_asset({'assets': []})


if __name__ == '__main__':
    unittest.main()
