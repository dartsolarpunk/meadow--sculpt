#!/usr/bin/env python3
"""Regenerate (or check) the third-party license list shown in Help > Licenses & credits.

The list covers every crate that is compiled into the Android app: the normal (not build or
dev) dependencies of `meadow-android`, resolved by Cargo with that package's real features for
each ABI the APK ships (arm64-v8a = aarch64-linux-android, x86_64 = x86_64-linux-android).
`cargo tree` does that resolution (it applies the features and target filters the way a build
does, which the workspace-wide `cargo metadata` resolve graph doesn't); `cargo metadata` then
gives each crate's declared license, authors and where its sources are, and the license and
notice files are read from there (~/.cargo/registry/src for crates.io, the repository for the
vendored crate in third_party/). Meadow Sculpt's own and OxyBrush's crates are not listed here:
the window shows their licenses separately.

Identical texts are stored once. The result is JSON, zlib-compressed (the app inflates it with
miniz_oxide, already a dependency), at crates/oxy-app/assets/licenses/third_party.json.z.

  python3 scripts/third_party_notices.py          # rewrite the asset
  python3 scripts/third_party_notices.py --check  # exit 1 if the asset is out of date (CI)

The asset also records a fingerprint of the registry packages in Cargo.lock; the oxy-app test
`licenses::tests::the_third_party_list_matches_cargo_lock` recomputes it, so `cargo test` fails
when dependencies change and this script wasn't run.
"""

import hashlib
import json
import os
import re
import subprocess
import sys
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ASSET = os.path.join(ROOT, "crates", "oxy-app", "assets", "licenses", "third_party.json.z")
PACKAGE = "meadow-android"
TARGETS = ["aarch64-linux-android", "x86_64-linux-android"]

# Files at a crate's root (or in a licenses folder) that carry its license or notices.
LICENSE_FILE = re.compile(r"^(licen[cs]e|copying|notice|copyright|unlicense|third[-_]party)", re.I)
LICENSE_DIRS = {"license", "licenses", "licences"}
# epaint_default_fonts keeps the fonts' licenses next to the fonts.
FONT_NOTES = re.compile(r"\.txt$", re.I)


def run(args):
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def lock_fingerprint(lock_text):
    """sha256 of the sorted "name version source" lines of Cargo.lock's registry packages.

    Mirrored in crates/oxy-app/src/licenses.rs (`lock_fingerprint`); keep the two the same.
    """
    entries = []
    for block in lock_text.split("[[package]]")[1:]:
        fields = {}
        for line in block.splitlines():
            m = re.match(r'^(name|version|source) = "(.*)"$', line.strip())
            if m:
                fields[m.group(1)] = m.group(2)
        if "source" in fields:
            entries.append(f"{fields['name']} {fields['version']} {fields['source']}")
    entries.sort()
    return hashlib.sha256(("\n".join(entries) + "\n").encode()).hexdigest()


def resolved_crates():
    """(name, version) of every crate compiled into the APK, all ABIs."""
    seen = set()
    for target in TARGETS:
        out = run(
            [
                "cargo", "tree", "--locked", "-p", PACKAGE, "--target", target,
                "-e", "normal", "--prefix", "none", "-f", "{p}",
            ]
        )
        for line in out.splitlines():
            parts = line.replace(" (*)", "").split()
            if len(parts) >= 2 and parts[1].startswith("v"):
                seen.add((parts[0], parts[1][1:]))
    return seen


def normalize(text):
    return text.replace("\r\n", "\n").replace("\r", "\n").strip("\n\ufeff ") + "\n"


def read_text(path):
    with open(path, "rb") as f:
        return normalize(f.read().decode("utf-8", errors="replace"))


def license_files(pkg):
    """[(shown name, path)] of the license and notice files a crate ships."""
    d = os.path.dirname(pkg["manifest_path"])
    found = {}
    for entry in sorted(os.listdir(d)):
        p = os.path.join(d, entry)
        if os.path.isfile(p) and LICENSE_FILE.match(entry):
            found[entry] = p
        elif os.path.isdir(p) and entry.lower() in LICENSE_DIRS:
            for sub in sorted(os.listdir(p)):
                if os.path.isfile(os.path.join(p, sub)):
                    found[f"{entry}/{sub}"] = os.path.join(p, sub)
    if pkg["name"] == "epaint_default_fonts":
        fonts = os.path.join(d, "fonts")
        for sub in sorted(os.listdir(fonts)):
            if FONT_NOTES.search(sub):
                found[f"fonts/{sub}"] = os.path.join(fonts, sub)
    if pkg.get("license_file"):
        p = os.path.join(d, pkg["license_file"])
        if os.path.isfile(p):
            found[pkg["license_file"]] = p
    return sorted(found.items())


def standard_texts(pkg):
    """The standard texts of the licenses a crate declares, for a crate that ships none.

    Under OR any one license is enough; MIT and Apache-2.0 (the ones every such crate here
    offers) are both included. MIT names the crate's authors as the copyright holders, since
    the package doesn't say more.
    """
    expr = (pkg.get("license") or "").replace("/", " OR ")
    ids = set(re.findall(r"[A-Za-z0-9.\-+]+", expr)) - {"OR", "AND", "WITH"}
    out = []
    if "MIT" in ids:
        body = read_text(os.path.join(ROOT, "LICENSE-MIT")).split("\n", 3)[3]
        authors = ", ".join(a.split(" <")[0] for a in pkg.get("authors") or []) or f"the {pkg['name']} authors"
        out.append(("MIT (standard text)", f"MIT License\n\nCopyright (c) {authors}\n\n{body}"))
    if "Apache-2.0" in ids:
        out.append(("Apache-2.0 (standard text)", read_text(os.path.join(ROOT, "LICENSE-APACHE"))))
    if not out:
        sys.exit(f"{pkg['name']} {pkg['version']} ships no license file and declares {expr!r}: add its text")
    return out


def build():
    meta = json.loads(run(["cargo", "metadata", "--format-version", "1", "--locked"]))
    by_key = {(p["name"], p["version"]): p for p in meta["packages"]}
    members = set(meta["workspace_members"])
    texts, index = [], {}

    def intern(text):
        if text not in index:
            index[text] = len(texts)
            texts.append(text)
        return index[text]

    crates = []
    for key in sorted(resolved_crates()):
        pkg = by_key[key]
        if pkg["id"] in members:
            continue  # Meadow Sculpt's and OxyBrush's own crates: shown separately
        rel = os.path.relpath(pkg["manifest_path"], ROOT)
        source = "crates.io" if pkg["source"] and "crates.io" in pkg["source"] else (
            "vendored: " + os.path.dirname(rel) if not rel.startswith("..") else (pkg["source"] or "path")
        )
        files = [(name, read_text(p)) for name, p in license_files(pkg)]
        note = None
        if not files:
            files = standard_texts(pkg)
            note = "The package ships no license file; the standard text of its declared license is shown."
        entry = {
            "name": pkg["name"],
            "version": pkg["version"],
            "license": pkg.get("license") or "see the files below",
            "source": source,
            "files": [[name, intern(text)] for name, text in files],
        }
        if pkg.get("repository"):
            entry["repository"] = pkg["repository"]
        if note:
            entry["note"] = note
        crates.append(entry)

    with open(os.path.join(ROOT, "Cargo.lock"), encoding="utf-8") as f:
        fingerprint = lock_fingerprint(f.read())
    return {
        "format": 1,
        "package": PACKAGE,
        "targets": TARGETS,
        "lock_fingerprint": fingerprint,
        "crates": crates,
        "texts": texts,
    }


def encode(data):
    raw = json.dumps(data, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
    return zlib.compress(raw, 9)


def main():
    data = build()
    if "--check" in sys.argv[1:]:
        try:
            with open(ASSET, "rb") as f:
                current = json.loads(zlib.decompress(f.read()))
        except (OSError, zlib.error, ValueError):
            current = None
        if current != data:
            print(f"{os.path.relpath(ASSET, ROOT)} is out of date: run python3 scripts/third_party_notices.py")
            return 1
        print(f"third-party license list is current ({len(data['crates'])} crates, {len(data['texts'])} texts)")
        return 0
    os.makedirs(os.path.dirname(ASSET), exist_ok=True)
    blob = encode(data)
    tmp = ASSET + ".tmp"
    with open(tmp, "wb") as f:
        f.write(blob)
    os.replace(tmp, ASSET)
    raw = sum(len(t) for t in data["texts"])
    print(
        f"wrote {os.path.relpath(ASSET, ROOT)}: {len(data['crates'])} crates, {len(data['texts'])} distinct texts "
        f"({raw // 1024} KiB of text, {len(blob) // 1024} KiB compressed)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
