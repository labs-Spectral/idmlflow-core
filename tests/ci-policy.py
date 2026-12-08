"""Exercise the workflow entry points against real commits and job results."""
import importlib.util
import itertools
import json
import os
import runpy
from pathlib import Path
import subprocess
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parents[1]
POLICY = ROOT / "scripts/ci-policy.py"


class Changes(unittest.TestCase):
    object_format = "sha1"
    oid_length = 40

    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.git("init", "-q", "-b", "main", "--object-format=" + self.object_format)
        self.git("config", "user.email", "ci@example.invalid")
        self.git("config", "user.name", "Fixture")
        for name in ("README.md", "CONTRIBUTING.md", "docs/api.md"):
            self.write(name, "# API\n")
        self.base = self.commit()
        self.assertEqual(len(self.base), self.oid_length)

    def write(self, name, value):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(value)

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.root, text=True).strip()

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-qm", "Fixture", "--allow-empty")
        return self.git("rev-parse", "HEAD")

    def classify(self, event, payload, sha=None):
        event_file = self.root.parent / (self.root.name + "-event")
        self.addCleanup(event_file.unlink, missing_ok=True)
        event_file.write_text(json.dumps(payload))
        result = subprocess.run(["python3", POLICY, "classify"], cwd=self.root, capture_output=True,
                                text=True, env={**os.environ, "GITHUB_EVENT_NAME": event,
                                "GITHUB_EVENT_PATH": str(event_file), "GITHUB_SHA": sha or self.git("rev-parse", "HEAD")})
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout.strip()

    def push(self, base, head, **extra):
        return self.classify("push", {"before": base, "after": head, "forced": False, **extra})

    def test_multicommit_docs_and_conservative_product_paths(self):
        self.write("docs/help-page.md", "# Guide\n")
        self.commit()
        self.write("CONTRIBUTING.md", "[Guide](<docs/help-page.md>)\n")
        head = self.commit()
        self.assertEqual(self.push(self.base, head), "docs")
        for name in ("rust/crates/core/src/lib.rs", "src/generated/schema.json", "src/node/index.ts",
                     "tests/fixtures/help.md", "pnpm-lock.yaml", "notices/NOTICE.md",
                     "scripts/build-package.mjs", ".github/workflows/ci.yml", "README.md",
                     "docs/limits.json", "other/guide.md", "unrecognized"):
            self.write(name, "new\n")
            end = self.commit()
            with self.subTest(name=name):
                self.assertEqual(self.push(head, end), "full")
            head = end

    def test_light_docs_paths_must_pass_sdk_source_admission(self):
        safe_name = runpy.run_path(str(ROOT / "scripts/sdk-archive.py"))["safe_name"]
        before = self.base
        for name, allowed in (("docs/ordinary.md", True), ("docs/help page.md", False),
                              ("docs/Récit.md", False), ("docs/" + "x" * 213 + ".md", False)):
            with self.subTest(name=name):
                self.write(name, "# Guide\n")
                after = self.commit()
                if allowed:
                    safe_name(name)
                else:
                    with self.assertRaises(ValueError):
                        safe_name(name)
                self.assertEqual(self.push(before, after), "docs" if allowed else "full")
            before = after

    def test_changes_including_modes_deletions_renames_and_long_diffs(self):
        cases = ("mode", "link", "delete", "rename", "rename-in", "many")
        for case in cases:
            self.git("reset", "--hard", self.base)
            if case == "mode":
                (self.root / "docs/api.md").chmod(0o755)
            elif case == "link":
                (self.root / "docs/link.md").symlink_to("api.md")
            elif case == "delete":
                (self.root / "docs/api.md").unlink()
            elif case == "rename":
                self.git("mv", "docs/api.md", "docs/renamed.md")
            elif case == "rename-in":
                self.git("mv", "README.md", "docs/readme.md")
            else:
                for number in range(310):
                    self.write(f"docs/{number}.md", "docs\n")
                self.write("src/runtime.ts", "code\n")
            with self.subTest(case=case):
                self.assertEqual(self.push(self.base, self.commit()), "full")

    def test_invalid_or_unknown_inputs_never_select_light_lane(self):
        self.write("docs/api.md", "# Change\n")
        head = self.commit()
        other_length = {40: 64, 64: 40}[self.oid_length]
        for base in (head, "0" * self.oid_length, "f" * self.oid_length, "HEAD",
                     self.base[:-1], self.base + "a", self.base[:other_length].ljust(other_length, "a"),
                     "A" + self.base[1:], self.base + "\n"):
            with self.subTest(base=base):
                self.assertEqual(self.push(base, head), "full")
        self.assertEqual(self.push(self.base, self.base), "full")
        self.assertEqual(self.push(self.base, head[:-1]), "full")
        self.assertEqual(self.classify("push", {"before": self.base, "after": head, "forced": False},
                                       sha=head[:-1]), "full")
        self.assertEqual(self.push(head, head), "full")
        self.assertEqual(self.push(self.base, head, forced=True), "full")
        self.assertEqual(self.classify("push", {"before": self.base, "after": head}), "full")
        self.assertEqual(self.classify("push", [], sha=head), "full")
        self.assertEqual(self.classify("workflow_dispatch", {}), "full")
        self.assertEqual(self.classify("unknown", {}), "full")

    def test_a_hex_named_ref_cannot_substitute_for_a_push_base_commit(self):
        ref = "a" * self.oid_length
        self.git("update-ref", "refs/tags/" + ref, self.base)
        self.write("docs/api.md", "# Change\n")
        self.assertEqual(self.push(ref, self.commit()), "full")

    def test_an_annotated_tag_object_cannot_substitute_for_a_push_base_commit(self):
        self.git("-c", "tag.gpgsign=false", "tag", "-am", "Base tag", "base-tag", self.base)
        tag = self.git("rev-parse", "refs/tags/base-tag")
        self.assertNotEqual(tag, self.base)
        self.write("docs/api.md", "# Change\n")
        self.assertEqual(self.push(tag, self.commit()), "full")

    def test_pr_checks_the_tested_merge_and_both_parents(self):
        self.git("switch", "-qc", "feature")
        self.write("docs/api.md", "# New API\n")
        feature = self.commit()
        self.git("switch", "-q", "main")
        self.write("src/new.ts", "code\n")
        base = self.commit()
        self.git("merge", "--no-ff", "-qm", "Merge", feature)
        payload = {"pull_request": {"base": {"sha": base}, "head": {"sha": feature}}}
        self.assertEqual(self.classify("pull_request", payload), "docs")
        payload["pull_request"]["head"]["sha"] = feature[:-1]
        self.assertEqual(self.classify("pull_request", payload), "full")
        payload["pull_request"]["head"]["sha"] = feature
        payload["pull_request"]["base"]["sha"] = self.base
        self.assertEqual(self.classify("pull_request", payload), "full")

    def test_incomplete_shallow_history_defaults_to_full(self):
        self.write("docs/api.md", "# Change one\n")
        self.commit()
        self.write("docs/api.md", "# Change two\n")
        head = self.commit()
        with tempfile.TemporaryDirectory() as shallow:
            self.git("clone", "-q", "--depth=2", self.root.as_uri(), shallow)
            self.root = Path(shallow)
            self.assertEqual(self.push(self.base, head), "full")

    def test_raw_diff_requires_complete_regular_file_records(self):
        spec = importlib.util.spec_from_file_location("ci_policy", POLICY)
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        previous = b"a" * self.oid_length
        current = b"b" * self.oid_length
        zero = b"0" * self.oid_length
        other_length = {40: 64, 64: 40}[self.oid_length]
        header = b":100644 100644 " + previous + b" " + current + b" M"
        added = b":000000 100644 " + zero + b" " + current + b" A"
        path = b"\0docs/guide.md\0"
        other_header = b":100644 100644 " + b"a" * other_length + b" " + b"b" * other_length + b" M"
        self.assertTrue(module.docs_only(header + path, self.oid_length))
        self.assertTrue(module.docs_only(added + path, self.oid_length))
        for raw in (b"", b"\0", header, header+b"\0", header+b"\0docs/a.md",
                    header+b"\0docs/a.md\0extra\0", header+b"\0docs/a\nb.md\0",
                    header.replace(b"100644", b"160000") + path, header[:-1] + b"X" + path,
                    header.replace(previous, b"a" * other_length) + path,
                    other_header + path, header + path + other_header + b"\0docs/other.md\0",
                    header.replace(previous, previous[:-1]) + path, header.replace(current, current.upper()) + path,
                    header.replace(previous, zero) + path, header.replace(current, zero) + path,
                    added.replace(current, zero) + path, added.replace(zero, previous) + path):
            with self.subTest(raw=raw):
                self.assertFalse(module.docs_only(raw, self.oid_length))

    def test_light_checks_resolve_tracked_links_and_find_deleted_targets(self):
        self.write("docs/Récit guide.md", "# A heading\n")
        self.write("README.md", "[guide](<docs/Récit guide.md#a-heading>)\n"
                   "![image](docs/R%C3%A9cit%20guide.md) [external](https://example.invalid)\n"
                   "```md\n[example](missing)\n```\n")
        self.commit()
        def check():
            return subprocess.run(["python3", POLICY, "docs"], cwd=self.root, capture_output=True, text=True)
        result = check()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.write("docs/Récit guide.md", "# Different heading\n")
        self.assertNotEqual(check().returncode, 0)
        self.write("docs/Récit guide.md", "# A heading\n")
        self.git("rm", "-q", "docs/Récit guide.md")
        self.commit()
        self.assertNotEqual(check().returncode, 0)


class Sha256Changes(Changes):
    object_format = "sha256"
    oid_length = 64


class Gate(unittest.TestCase):
    def test_only_complete_expected_tuples_pass(self):
        # Execute the checkout-free step exactly as the workflow runs it.
        workflow = (ROOT / ".github/workflows/ci.yml").read_text()
        marker = "      - name: Verify selected results\n"
        self.assertIn(marker, workflow)
        command = textwrap.dedent(workflow.split(marker)[1].split("        run: |\n")[1])
        results = ("success", "skipped", "failure", "cancelled", "")
        for classify, coverage, core, sdk in itertools.product(results, ("docs", "full", ""), results, results):
            expected = classify == "success" and (coverage, core, sdk) in (
                ("docs", "skipped", "skipped"), ("full", "success", "success"))
            result = subprocess.run(["bash", "-c", command], capture_output=True, env={
                **os.environ, "CLASSIFIER": classify, "COVERAGE": coverage, "CORE": core, "SDK": sdk})
            self.assertEqual(result.returncode == 0, expected, (classify, coverage, core, sdk))


if __name__ == "__main__":
    unittest.main()
