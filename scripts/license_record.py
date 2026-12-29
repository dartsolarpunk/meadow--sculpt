#!/usr/bin/env python3
"""Write docs/LICENSING.md: which files in this repository are OxyBrush, Meadow Sculpt's own, or both.

Meadow Sculpt started as an import of OxyBrush 6.0.0 (commit 090f78a, "Import OxyBrush 6.0.0
..."). Every file is classified by comparing it with that commit:

- OxyBrush: present in the import and unchanged since (a file moved or copied unchanged counts
  too). MIT OR Apache-2.0, Copyright The OxyBrush Contributors.
- Meadow: added after the import. LICENSE-MEADOW (proprietary), Copyright Radical Deepscale LLC
  (DART Meadow).
- Mixed: present in the import and changed since (or a copy of an OxyBrush file, 80% or more
  alike, that was then changed). The OxyBrush base stays MIT OR Apache-2.0; Meadow Sculpt's
  changes are under LICENSE-MEADOW. `git diff 090f78a -- <file>` shows exactly what changed.

Files that carry a license of their own (third-party code, fonts, meshes, the GPL Blender
bridge) are listed separately; their own license applies whatever their class.

  python3 scripts/license_record.py          # rewrite docs/LICENSING.md
  python3 scripts/license_record.py --check  # exit 1 if it is out of date

Run it from a checkout with full history (the import commit must be reachable). Uncommitted
changes and new files that git doesn't ignore are included, so run it before committing.
"""

import os
import re
import subprocess
import sys
from collections import defaultdict

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BASE = "090f78a"
OUT = os.path.join(ROOT, "docs", "LICENSING.md")
UPSTREAM = "crisprintsstuff/OxyBrush@a361351c9cedbfcfe9e72c628f912004ac772717"

MEADOW_LICENSE_FIELD = 'license-file = "../../LICENSE-MEADOW"'
MIXED_LICENSE = "(MIT OR Apache-2.0) AND LicenseRef-Meadow-Sculpt"

# Paths whose own license applies to them, whatever their class.
OWN_LICENSES = [
    ("third_party/winit/", "Apache-2.0 (winit; see third_party/winit/LICENSE and third_party/README.md for OxyBrush's patches)"),
    ("integrations/blender/oxybrush_bridge/", "GPL-3.0-or-later (OxyBrush's Blender bridge add-on; see its LICENSE)"),
    ("crates/oxy-app/assets/fonts/", "SIL Open Font License 1.1 (the Inter font; see OFL.txt)"),
    ("crates/oxy-app/assets/base_meshes/human_", "CC0 1.0 (Blender's Human Base Meshes bundle; see assets/base_meshes/README.md)"),
    ("crates/oxy-app/assets/licenses/", "generated list of third-party license texts, each under its own crate's license"),
    ("LICENSE-", "license texts"),
]


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def classify():
    """{path: (class, detail)} for every tracked or new (not ignored) file."""
    files = set(git("ls-files", "-z").split("\0")) | set(git("ls-files", "-z", "--others", "--exclude-standard").split("\0"))
    files.discard("")
    files = {f for f in files if os.path.isfile(os.path.join(ROOT, f))}
    base = set(git("ls-tree", "-r", "-z", "--name-only", BASE).split("\0")) - {""}
    status = {}
    # Working tree against the import; copies need --find-copies-harder to see unchanged sources.
    out = git("diff", "-z", "--name-status", "-M", "-C80%", "--find-copies-harder", BASE, "--")
    parts = out.split("\0")
    i = 0
    while i < len(parts) - 1:
        code = parts[i]
        if not code:
            i += 1
            continue
        if code[0] in "RC":
            src, dst = parts[i + 1], parts[i + 2]
            status[dst] = (code, src)
            i += 3
        else:
            status[parts[i + 1]] = (code, None)
            i += 2
    numstat = {}
    for line in git("diff", "--numstat", BASE, "--").splitlines():
        a, d, path = line.split("\t", 2)
        numstat[path] = (a, d)
    result = {}
    for f in sorted(files):
        code, src = status.get(f, ("", None))
        if not code:
            if f in base:
                result[f] = ("oxybrush", "")
            else:
                result[f] = ("meadow", "")  # new file git didn't report (untracked)
        elif code[0] in "RC":
            score = int(code[1:] or 0)
            verb = "moved" if code[0] == "R" else "copied"
            if score == 100:
                result[f] = ("oxybrush", f"{verb} unchanged from {src}")
            else:
                result[f] = ("mixed", f"{verb} from {src} ({score}% alike) and changed")
        elif code == "A":
            born = born_as_copy(f, base)
            result[f] = ("mixed", born) if born else ("meadow", "")
        elif code[0] in "MT":
            a, d = numstat.get(f, ("?", "?"))
            result[f] = ("mixed", f"+{a} / -{d} lines" if a != "-" else "binary, changed")
        else:
            result[f] = ("meadow", code)
    return result


_copies = {}


def born_as_copy(path, base):
    """How `path` began, if the commit that added it made it as a copy of an OxyBrush file.

    A file split off an OxyBrush file (oxy-app's lib.rs came from main.rs) keeps OxyBrush code
    even after Meadow Sculpt has changed it a lot, so it is mixed, not Meadow's alone. The test
    is made at the commit that added it, where the likeness is clearest.
    """
    commits = git("log", "--diff-filter=A", "--format=%H", f"{BASE}..HEAD", "--", path).split()
    for commit in commits[-1:]:
        if commit not in _copies:
            out = git("show", "-z", "--name-status", "-M", "-C80%", "--find-copies-harder", "--format=", commit)
            parts = [p for p in out.split("\0") if p != ""]
            found, i = {}, 0
            while i < len(parts):
                code = parts[i]
                if code[0] in "RC":
                    found[parts[i + 2]] = (code, parts[i + 1])
                    i += 3
                else:
                    i += 2
            _copies[commit] = found
        hit = _copies[commit].get(path)
        if hit and hit[1] in base:
            verb = "split off" if hit[0][0] == "C" else "moved from"
            return f"{verb} OxyBrush's {hit[1]} in {commit[:7]} ({int(hit[0][1:])}% alike), changed since"
    return None


def own_license(path):
    for prefix, lic in OWN_LICENSES:
        if path.startswith(prefix):
            return lic
    return None


def crate_report(record):
    """[(crate, class, license field, expected, ok)] for the Cargo workspace members."""
    rows = []
    crates = sorted({p.split("/")[1] for p in record if p.startswith("crates/") and p.count("/") >= 2})
    base = set(git("ls-tree", "-r", "--name-only", BASE, "crates/").split())
    for c in crates:
        manifest = os.path.join(ROOT, "crates", c, "Cargo.toml")
        if not os.path.isfile(manifest):
            continue
        text = open(manifest, encoding="utf-8").read()
        classes = {record[p][0] for p in record if p.startswith(f"crates/{c}/")}
        if f"crates/{c}/Cargo.toml" not in base:
            cls, expected = "meadow", MEADOW_LICENSE_FIELD
        elif classes - {"oxybrush"}:
            cls, expected = "mixed", f'license = "{MIXED_LICENSE}"'
        else:
            cls, expected = "oxybrush", "license.workspace = true"
        m = re.search(r'^(license(?:-file)?(?:\.workspace)?\s*=\s*.*)$', text, re.M)
        field = m.group(1).strip() if m else "(none)"
        rows.append((c, cls, field, expected, field == expected))
    return rows


LABEL = {"oxybrush": "OxyBrush", "meadow": "Meadow", "mixed": "Mixed"}


def grouped(paths):
    by_dir = defaultdict(list)
    for p in paths:
        d, _, name = p.rpartition("/")
        by_dir[d or "."].append(name)
    return sorted(by_dir.items())


def render(record):
    counts = defaultdict(int)
    for cls, _ in record.values():
        counts[cls] += 1
    lines = []
    w = lines.append
    w("# Licensing: which files are OxyBrush, which are Meadow Sculpt's")
    w("")
    w("<!-- Generated by scripts/license_record.py. Do not edit by hand: run `python3 scripts/license_record.py`. -->")
    w("")
    w("Meadow Sculpt is built on [OxyBrush](https://github.com/crisprintsstuff/OxyBrush). This repository started with")
    w(f"commit `{BASE}`, which imported OxyBrush 6.0.0 ({UPSTREAM}) unchanged. Every file is classified by")
    w("comparing it with that commit:")
    w("")
    w("| Class | What it means | License | Copyright |")
    w("|---|---|---|---|")
    w("| **OxyBrush** | In the import and unchanged since (moved or copied unchanged counts too) | MIT OR Apache-2.0 "
      "([LICENSE-MIT](../LICENSE-MIT), [LICENSE-APACHE](../LICENSE-APACHE)) | The OxyBrush Contributors |")
    w("| **Meadow** | Added after the import | Proprietary, all rights reserved ([LICENSE-MEADOW](../LICENSE-MEADOW)) "
      "| Radical Deepscale LLC (DART Meadow) |")
    w("| **Mixed** | In the import and changed since | The OxyBrush base: MIT OR Apache-2.0. Meadow Sculpt's changes: "
      "[LICENSE-MEADOW](../LICENSE-MEADOW) | Both |")
    w("")
    w("For a mixed file, `git diff " + BASE + " -- <file>` shows exactly which lines are Meadow Sculpt's. This list,")
    w("with [NOTICE](../NOTICE), is the notice of changes that Apache-2.0 section 4(b) asks for. Files that carry a")
    w("license of their own keep it whatever their class (see below).")
    w("")
    w("Before 2026-12-29 the repository described Meadow Sculpt's own code as MIT OR Apache-2.0 (in NOTICE, the README,")
    w("the About window and some file headers). Copies published before then said so; ask a lawyer what that")
    w("means for those copies.")
    w("")
    w("## Counts")
    w("")
    w("| Class | Files |")
    w("|---|---:|")
    for cls in ("oxybrush", "meadow", "mixed"):
        w(f"| {LABEL[cls]} | {counts[cls]} |")
    w(f"| **All** | {sum(counts.values())} |")
    w("")
    w("## Crates")
    w("")
    w("The `license` field in each crate's `Cargo.toml` follows its class: OxyBrush crates inherit MIT OR Apache-2.0")
    w(f"from the workspace, mixed crates say `{MIXED_LICENSE}`, and Meadow Sculpt's own crates point to")
    w("LICENSE-MEADOW (and are not published).")
    w("")
    w("| Crate | Class | Cargo.toml | Matches the class |")
    w("|---|---|---|---|")
    for c, cls, field, expected, ok in crate_report(record):
        w(f"| `{c}` | {LABEL[cls]} | `{field}` | {'yes' if ok else 'NO: expected `' + expected + '`'} |")
    w("")
    w("## Files with a license of their own")
    w("")
    w("| Path | License |")
    w("|---|---|")
    seen = set()
    for prefix, lic in OWN_LICENSES:
        if any(p.startswith(prefix) for p in record) and prefix not in seen:
            seen.add(prefix)
            w(f"| `{prefix}…` | {lic} |")
    w("| Rust crates compiled into the app | Their own licenses, listed in the app under Help > Licenses & credits "
      "(`scripts/third_party_notices.py`) |")
    w("| `relay/` npm dev dependencies (not in the repository or the app) | Their own licenses (`relay/package-lock.json`) |")
    w("")
    w("## Mixed files (OxyBrush base, Meadow Sculpt changes)")
    w("")
    w("| File | Change since the import |")
    w("|---|---|")
    for p, (cls, detail) in sorted(record.items()):
        if cls == "mixed":
            w(f"| `{p}` | {detail} |")
    w("")
    for cls, title in (("meadow", "Meadow Sculpt's own files (LICENSE-MEADOW)"), ("oxybrush", "OxyBrush files, unchanged (MIT OR Apache-2.0)")):
        paths = [p for p, (c, _) in record.items() if c == cls]
        w(f"## {title}")
        w("")
        w(f"{len(paths)} files, by folder.")
        notes = [(p, d) for p, (c, d) in sorted(record.items()) if c == cls and d]
        w("")
        for d, names in grouped(paths):
            w(f"- **`{d}/`** ({len(names)}): " + ", ".join(f"`{n}`" for n in sorted(names)))
        if notes:
            w("")
            for p, d in notes:
                w(f"- `{p}`: {d}")
        w("")
    return "\n".join(lines).rstrip("\n") + "\n"


def main():
    text = render(classify())
    if "--check" in sys.argv[1:]:
        current = open(OUT, encoding="utf-8").read() if os.path.exists(OUT) else ""
        if current != text:
            print("docs/LICENSING.md is out of date: run python3 scripts/license_record.py")
            return 1
        print("docs/LICENSING.md is current")
        return 0
    if not os.path.exists(OUT):
        # The record lists itself as a Meadow file: write once so it exists, then for real.
        open(OUT, "w", encoding="utf-8").write("")
        text = render(classify())
    tmp = OUT + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(text)
    os.replace(tmp, OUT)
    record = classify()
    counts = defaultdict(int)
    for cls, _ in record.values():
        counts[cls] += 1
    print("wrote docs/LICENSING.md: " + ", ".join(f"{LABEL[c]} {counts[c]}" for c in ("oxybrush", "meadow", "mixed")))
    bad = [r for r in crate_report(record) if not r[4]]
    for c, cls, field, expected, _ in bad:
        print(f"  crates/{c}/Cargo.toml: {field} (a {LABEL[cls]} crate: expected {expected})")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
