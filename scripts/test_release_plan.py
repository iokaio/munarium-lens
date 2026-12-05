# SPDX-License-Identifier: Apache-2.0
import copy
import unittest
from release_plan import REQUIRED, validate


class PlanTest(unittest.TestCase):
    def setUp(self):
        self.args = ["1.2.3", "true", "refs/heads/main", "a" * 40, "1.2.3",
                     "tag", "a" * 40, True, [{"check_runs": [
                         {"name": name, "id": index, "app": {"id": 15368},
                          "status": "completed", "conclusion": "success"}
                         for index, name in enumerate(REQUIRED)]}]]

    def test_valid(self):
        validate(*self.args)

    def test_negative_controls(self):
        changes = {0: "1.2.3;echo", 1: "invalid", 2: "refs/heads/other", 3: "bad",
                   4: "1.2.4", 5: "commit", 6: "b" * 40, 7: False, 8: []}
        for index, value in changes.items():
            args = copy.deepcopy(self.args)
            args[index] = value
            with self.subTest(index=index), self.assertRaises(ValueError):
                validate(*args)

    def test_latest_failed_check_blocks(self):
        args = copy.deepcopy(self.args)
        bad = copy.deepcopy(args[8][0]["check_runs"][0])
        bad.update(id=1000, conclusion="failure")
        args[8][0]["check_runs"].append(bad)
        with self.assertRaises(ValueError):
            validate(*args)

    def test_untrusted_or_pending_checks_do_not_pass(self):
        for mutation in (lambda check: check.update(app={"id": 999}),
                         lambda check: check.update(status="in_progress")):
            args = copy.deepcopy(self.args)
            mutation(args[8][0]["check_runs"][0])
            with self.assertRaises(ValueError):
                validate(*args)

    def test_zero_version_rehearsal_only(self):
        self.args[0] = self.args[4] = "0.0.0"
        with self.assertRaises(ValueError):
            validate(*self.args)
        self.args[1] = "false"
        validate(*self.args)


if __name__ == "__main__":
    unittest.main()
