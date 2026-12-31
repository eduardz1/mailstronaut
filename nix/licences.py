"""Writes the licences of the crates that are linked into the application.

    licences.py SPDX_TEXTS < output of `cargo metadata`

A crate comes with the licence files in its folder, also those of the code and pictures it brings
along. One without any gets the standard text of the licence it names. The build fails when a crate
has a licence that is not known to go with the GPL-3.0 of the application.
"""

import json
import os
import re
import sys
from collections import defaultdict
from pathlib import Path

GO_WITH_GPL = {
    "0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0", "GPL-3.0-only",
    "ISC", "MIT", "MIT-0", "MPL-2.0", "MPL-2.0+", "Unicode-3.0", "Unlicense", "Zlib",
}  # fmt: skip
# Snix names its licence only at the top of its repository, which is not among the crates.
UNNAMED = {name: "GPL-3.0-only" for name in ("snix-eval", "snix-eval-builtin-macros", "snix-serde")}
LICENCE = re.compile(r"(un)?licen[cs]e|copying|copyright|notice|ftl\.txt", re.IGNORECASE)
NOT_SHIPPED = re.compile(r"test|example|bench|resources|vendored_python|vendor/|\.(rs|svg|py)$")


def linked(metadata):
    """The crates from elsewhere that end up in the program; those only for building do not."""
    dependencies = {node["id"]: node["deps"] for node in metadata["resolve"]["nodes"]}
    seen, left = set(), list(metadata["workspace_members"])
    while left:
        if (crate := left.pop()) not in seen:
            seen.add(crate)
            left += [
                dependency["pkg"]
                for dependency in dependencies[crate]
                if any(kind["kind"] is None for kind in dependency["dep_kinds"])
            ]
    crates = [package for package in metadata["packages"] if package["id"] in seen and package["source"]]
    return sorted(crates, key=lambda package: (package["name"], package["version"]))


def goes_with_gpl(expression):
    """Whether `MIT OR (Apache-2.0 AND ISC)` can be met with the licences known here."""
    expression = re.sub(r"\s+WITH\s+\S+", "", expression.replace("/", " OR "))
    words = re.findall(r"[()]|[^\s()]+", expression)
    known = {"(": "(", ")": ")", "OR": "or", "AND": "and"}
    return eval(" ".join(known.get(word, str(word in GO_WITH_GPL)) for word in words))


def texts(package, expression, standard):
    folder = Path(package["manifest_path"]).parent
    files = [
        path
        for directory, _, names in os.walk(folder)
        for name in names
        if LICENCE.match(name)
        and not NOT_SHIPPED.search(str((path := Path(directory, name)).relative_to(folder)))
    ]
    if not files:
        words = re.findall(r"[\w.-]+", expression)
        files = [standard / f"{word}.txt" for word in words if word in GO_WITH_GPL]
    assert files, f"no licence text for {package['name']}"
    return [path.read_text(errors="replace").strip() for path in sorted(files)]


def main():
    standard = Path(sys.argv[1])
    crates_of = defaultdict(list)
    print("Mailstronaut contains the crates below, and the standard library of Rust, which is under")
    print("MIT or Apache-2.0. The text of each licence follows, after the crates it is from.\n")
    for package in linked(json.load(sys.stdin)):
        name = f"{package['name']} {package['version']}"
        expression = package["license"] or UNNAMED[package["name"]]
        assert goes_with_gpl(expression), f"{name} is under {expression}"
        authors = ", ".join(re.sub(r"\s*<.*?>", "", author) for author in package["authors"])
        print(f"{name}: {expression}" + (f", by {authors}" if authors else ""))
        for text in texts(package, expression, standard):
            # The same text comes with other line breaks in many crates.
            crates_of[" ".join(text.split())].append((name, text))
    for uses in crates_of.values():
        print("\n" + "=" * 80)
        print(", ".join(dict.fromkeys(name for name, _ in uses)) + "\n")
        print(uses[0][1])


main()
