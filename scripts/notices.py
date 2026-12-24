#!/usr/bin/env python3
"""Appends to a release archive's LICENSE.md the notices of what xldif.exe
links: third-party crates and Rust's standard library, whose licences ask that
their notices go with every copy.

Usage: python scripts/notices.py LICENSE.md

They go into this file, not one beside it, because released versions of `xldif
upgrade` accept an archive of exactly xldif.exe, README.md, and LICENSE.md.

The crates are xldif-cli's normal dependencies for the release target, from
`cargo tree`; build scripts, procedural macros, and test dependencies are not in
the executable. Their licence files are copied, and the standard library's
notices come from the page the toolchain ships, each text once. Fails when a
crate has no licence file of its own, or that page has no text for a crate that a
Windows program may link, so none drops out unseen. Standard library only.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = "x86_64-pc-windows-msvc"
LICENCE_FILE = re.compile(r"(un)?licen[sc]e|copying|copyright|notice", re.IGNORECASE)
# The toolchain's page may lack the texts of these, which only programs for Intel
# SGX, VEX robots, and WebAssembly link.
ELSEWHERE = re.compile(r"fortanix-sgx-abi|vex-sdk|wasi|wasm|wit-")
RULE = "\n\n" + "=" * 78 + "\n\n"


def output(*command: str) -> str:
    return subprocess.run(command, cwd=ROOT, stdout=subprocess.PIPE, check=True, encoding="utf-8").stdout


def linked_crates() -> list[dict]:
    """The third-party packages xldif-cli links, by name and version."""
    # The tree has only what the enabled features link; metadata has where each
    # crate is.
    options = ["-e", "normal,no-proc-macro", "--target", TARGET, "--prefix", "none", "--format", "{p}", "--locked"]
    tree = output("cargo", "tree", "-p", "xldif-cli", *options)
    linked = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    metadata = output("cargo", "metadata", "--format-version", "1", "--filter-platform", TARGET, "--locked")
    packages = json.loads(metadata)["packages"]
    # A workspace member has no source.
    crates = [p for p in packages if p["source"] and (p["name"], f"v{p['version']}") in linked]
    return sorted(crates, key=lambda p: (p["name"], p["version"]))


class RustNotices(HTMLParser):
    """The toolchain's COPYRIGHT-library.html: its prose as lines, and the
    licence texts of each crate the standard library links."""

    LINES = {"body", "div", "h1", "h2", "h3", "p", "li", "summary"}

    def __init__(self, page: str) -> None:
        super().__init__(convert_charrefs=True)
        self.lines: list[str] = []
        self.crates: set[str] = set()
        self.texts: list[tuple[str, str]] = []
        self.crate = self.text = ""
        self.feed(page)
        self.close()

    def handle_starttag(self, tag: str, attrs: list) -> None:
        if tag == "body":
            self.text = ""  # the page's title
        self.finish(tag)

    def handle_endtag(self, tag: str) -> None:
        self.finish("/" + tag)

    def finish(self, tag: str) -> None:
        """Files the text up to a tag that ends a line or a licence."""
        name = tag.lstrip("/")
        if name not in self.LINES and name != "pre":
            return
        if tag == "/pre":
            self.texts.append((self.crate, self.text))
        elif tag == "/h3":
            # A parcel stands before the name.
            self.crate = self.text.split()[-1]
            self.crates.add(self.crate)
            self.lines += ["", self.crate]
        elif tag != "/summary" and (line := " ".join(self.text.split())) not in {"", "Notices:"}:
            self.lines += ["", line] if tag.startswith("/h") else [line]
        self.text = ""

    def handle_data(self, data: str) -> None:
        self.text += data


def crate_texts(crate: dict) -> list[str]:
    """The texts of its licence files; none unless one of them is its own."""
    folder = Path(crate["manifest_path"]).parent
    # Vendored code (aws-lc-sys) keeps its licences in subfolders, and they say
    # nothing of the crate around it.
    files = sorted(f for f in folder.rglob("*") if LICENCE_FILE.match(f.name) and f.is_file())
    own = any(file.parent == folder for file in files)
    return [file.read_text(encoding="utf-8") for file in files] if own else []


def notices(crates: list[dict], rust: RustNotices) -> str:
    owners: dict[str, list[str]] = {}

    def add(owner: str, text: str) -> None:
        lines = (line.rstrip() for line in text.splitlines())
        named = owners.setdefault("\n".join(lines).strip("\n"), [])
        if owner not in named:
            named.append(owner)

    missing = []
    for crate in crates:
        name = f"{crate['name']} {crate['version']}"
        texts = crate_texts(crate)
        for text in texts:
            add(name, text)
        if not texts:
            missing.append(name)
    if missing:
        sys.exit(f"no licence file at the top of: {', '.join(missing)}")
    with_text = {owner for owner, _ in rust.texts}
    if not with_text or not with_text <= rust.crates:
        sys.exit("the standard library's notices do not read as expected")
    if silent := {crate for crate in rust.crates - with_text if not ELSEWHERE.match(crate)}:
        sys.exit(f"the standard library's notices give no text for: {', '.join(sorted(silent))}")
    for owner, text in rust.texts:
        add(f"{owner} (Rust's standard library)", text)
    parts = [
        "xldif.exe contains the libraries below, each under the licence its authors\n"
        "give, and Rust's standard library, whose own list follows. The licence texts\n"
        "stand after that, each with the libraries it came with.\n\n"
        + "\n".join(f"{c['name']} {c['version']}: {c['license']}" for c in crates),
        "\n".join(rust.lines).strip("\n"),
    ]
    parts += [f"{', '.join(names)}\n\n{text}" for text, names in owners.items()]
    return RULE.join(parts)


def main() -> int:
    if len(sys.argv) != 2:
        sys.exit("usage: python scripts/notices.py LICENSE.md")
    licence = Path(sys.argv[1])
    crates = linked_crates()
    sysroot = Path(output("rustc", "--print", "sysroot").strip())
    rust = RustNotices((sysroot / "share/doc/rust/COPYRIGHT-library.html").read_text(encoding="utf-8"))
    text = licence.read_text(encoding="utf-8").rstrip("\n") + RULE + notices(crates, rust) + "\n"
    licence.write_bytes(text.encode("utf-8"))
    print(f"notices of {len(crates)} crates and {len({owner for owner, _ in rust.texts})} of the standard library's")
    return 0


if __name__ == "__main__":
    sys.exit(main())
