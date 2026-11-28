"""Writes the cargo source-replacement config for a vendored dependency tree.

Usage: vendor-config.py Cargo.lock <vendor dir> > config.toml
"""

import sys
import tomllib

lock = tomllib.load(open(sys.argv[1], "rb"))
vendor = sys.argv[2]

git_sources = sorted(
    {
        package["source"]
        for package in lock["package"]
        if package.get("source", "").startswith("git+")
    }
)

print("[source.crates-io]")
print('replace-with = "vendored-sources"')
for source in git_sources:
    url, _, rev = source.removeprefix("git+").partition("#")
    git, _, query = url.partition("?")
    print()
    print(f'[source."{source}"]')
    print(f'git = "{git}"')
    for pair in query.split("&"):
        if pair:
            key, _, value = pair.partition("=")
            print(f'{key} = "{value}"')
    print('replace-with = "vendored-sources"')
print()
print("[source.vendored-sources]")
print(f'directory = "{vendor}"')
