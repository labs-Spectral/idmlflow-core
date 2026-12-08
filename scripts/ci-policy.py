"""Select CI coverage from the tested Git trees and check local documentation."""
from functools import cache
import json
import os
from pathlib import Path
import posixpath
import re
from runpy import run_path
import subprocess
import sys
from urllib.parse import unquote, urlsplit


# Even docs-only commits must remain representable in the SDK source inventory.
validate_source_name = run_path(str(Path(__file__).with_name("sdk-archive.py")))["safe_name"]


def git(*args):
    return subprocess.check_output(["git", *args], stderr=subprocess.PIPE)


def docs_only(diff, oid_length):
    fields = diff.split(b"\0")
    if not diff or fields.pop() != b"" or len(fields) % 2:
        return False
    zero = b"0" * oid_length
    blob = rb"(?!%s)[0-9a-f]{%d}" % (zero, oid_length)
    record = rb":(?:000000 100644 %s %s A|100644 100644 %s %s M)" % (zero, blob, blob, blob)
    for header, raw_path in zip(fields[::2], fields[1::2]):
        if not re.fullmatch(record, header):
            return False
        path = raw_path.decode("utf-8")
        try:
            validate_source_name(path)
        except ValueError:
            return False
        if path != "CONTRIBUTING.md" and not re.fullmatch(r"docs/[\w -]+\.md", path):
            return False
    return True


def classify(event, payload, sha):
    if event not in ("pull_request", "push"):
        return "full"

    head = git("rev-parse", "--verify", "HEAD").decode("ascii").strip()
    oid_length = len(head)
    if oid_length not in (40, 64):
        return "full"
    oid = re.compile(rf"[0-9a-f]{{{oid_length}}}")

    def commit(value):
        if not isinstance(value, str) or not oid.fullmatch(value) or value == "0" * oid_length:
            raise ValueError("Missing exact commit")
        return value

    if head != commit(sha):
        return "full"
    if event == "pull_request":
        pr = payload["pull_request"]
        base = commit(pr["base"]["sha"])
        parents = git("show", "-s", "--format=%P", sha).decode().split()
        if parents != [base, commit(pr["head"]["sha"])]:
            return "full"
    else:
        base = commit(payload["before"])
        if payload["forced"] is not False or commit(payload["after"]) != sha:
            return "full"
        if git("rev-parse", "--verify", base + "^{commit}").decode("ascii").strip() != base:
            return "full"
        git("merge-base", "--is-ancestor", base, sha)
    changes = git("diff", "--raw", "--no-abbrev", "-z", "--no-renames", "--no-ext-diff", base, sha, "--")
    if docs_only(changes, oid_length):
        return "docs"
    return "full"


def markdown_lines(document):
    fence = None
    for line in document.splitlines():
        marker = re.match(r"^ {0,3}(`{3,}|~{3,})(.*)$", line)
        if fence:
            if marker and marker[1][0] == fence[0] and len(marker[1]) >= len(fence) and not marker[2].strip():
                fence = None
        elif marker:
            fence = marker[1]
        else:
            yield line


@cache
def heading_ids(name):
    anchors = set()
    for line in markdown_lines(Path(name).read_text()):
        match = re.match(r"^ {0,3}#{1,6}\s+(.+?)\s*#*\s*$", line)
        if match:
            base = re.sub(r"[^\w -]", "", match[1].lower()).replace(" ", "-")
            anchor = base
            index = 0
            while anchor in anchors:
                index += 1
                anchor = f"{base}-{index}"
            anchors.add(anchor)
    return anchors


def check_docs():
    tracked = set(git("ls-files", "-z").decode().split("\0")[:-1])
    required = {"README.md", "CONTRIBUTING.md", "docs/api.md"}
    if required - tracked:
        raise ValueError(f"Missing documentation: {sorted(required - tracked)}")
    entries = required | {name for name in tracked if name.endswith(".md") and
                          name.startswith(("docs/", "legal/", ".github/"))}
    # Public guides use inline Markdown links or single-line reference definitions.
    for name in sorted(entries):
        for line in markdown_lines(Path(name).read_text()):
            line = re.sub(r"(`+).+?\1", "", line)
            targets = re.findall(r'\]\(\s*(<[^>]+>|[^\s)]+)', line)
            definition = re.match(r'^ {0,3}\[[^\]]+\]:\s*(<[^>]+>|\S+)', line)
            if definition:
                targets.append(definition[1])
            for target in targets:
                url = urlsplit(target.strip("<>"))
                if url.scheme or url.netloc:
                    continue
                path = unquote(url.path)
                dest = posixpath.normpath(posixpath.join(posixpath.dirname(name), path)) if path else name
                if dest not in tracked:
                    raise ValueError(f"{name}: missing local target {target}")
                if url.fragment and dest.endswith(".md") and unquote(url.fragment) not in heading_ids(dest):
                    raise ValueError(f"{name}: missing local heading {target}")


if __name__ == "__main__":
    command, = sys.argv[1:]
    if command == "classify":
        try:
            payload = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_bytes())
            coverage = classify(os.environ["GITHUB_EVENT_NAME"], payload, os.environ["GITHUB_SHA"])
        except (KeyError, TypeError, ValueError, OSError, subprocess.CalledProcessError) as exc:
            print(f"Cannot establish documentation-only changes ({type(exc).__name__}); running full CI", file=sys.stderr)
            coverage = "full"
        print(coverage)
    elif command == "docs":
        check_docs()
    else:
        sys.exit("Usage: ci-policy.py classify|docs")
