#!/usr/bin/env python3
"""Fail when non-test Rust code suppresses a lint with allow or expect."""

import pathlib
import re
import subprocess
import sys


ROOT = pathlib.Path(__file__).resolve().parent.parent
TEST_MODULE = re.compile(
    r"#\[cfg\(test\)\]\s*(?:#\[(?:[^\[\]]|\[[^\]]*\])*\]\s*)*"
    r"mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;"
)
MODULE = re.compile(r"\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;")
LINT_WORD = re.compile(r"\b(?:allow|expect)\s*\(")


def rust_files() -> list[pathlib.Path]:
    output = subprocess.check_output(
        [
            "git",
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "*.rs",
        ],
        cwd=ROOT,
        text=True,
    )
    return [ROOT / line for line in output.splitlines() if line]


def blank(text: list[str], start: int, end: int) -> None:
    for index in range(start, end):
        if text[index] != "\n":
            text[index] = " "


def mask_non_code(source: str) -> str:
    text = list(source)
    i = 0
    length = len(source)
    while i < length:
        char = source[i]
        if char == "/" and i + 1 < length:
            if source[i + 1] == "/":
                end = source.find("\n", i)
                end = length if end == -1 else end
                blank(text, i, end)
                i = end
                continue
            if source[i + 1] == "*":
                depth = 1
                end = i + 2
                while end < length and depth:
                    if source.startswith("/*", end):
                        depth += 1
                        end += 2
                    elif source.startswith("*/", end):
                        depth -= 1
                        end += 2
                    else:
                        end += 1
                blank(text, i, end)
                i = end
                continue
        if char in "rbc":
            raw = i + 1 if char in "bc" and i + 1 < length and source[i + 1] == "r" else i
            if source[raw] == "r":
                quote = raw + 1
                while quote < length and source[quote] == "#":
                    quote += 1
                if quote < length and source[quote] == '"':
                    hashes = quote - raw - 1
                    close = '"' + "#" * hashes
                    end = source.find(close, quote + 1)
                    end = length if end == -1 else end + len(close)
                    blank(text, i, end)
                    i = end
                    continue
        if char == '"':
            end = i + 1
            while end < length:
                if source[end] == "\\":
                    end += 2
                elif source[end] == '"':
                    end += 1
                    break
                else:
                    end += 1
            blank(text, i, end)
            i = end
            continue
        if char == "'":
            if i + 1 < length and source[i + 1] == "\\":
                end = i + 2
                while end < length and source[end] not in "'\n":
                    end += 1
                if end < length and source[end] == "'":
                    end += 1
                blank(text, i, end)
                i = end
                continue
            if i + 2 < length and source[i + 2] == "'":
                blank(text, i, i + 3)
                i += 3
                continue
        i += 1
    return "".join(text)


def skip_bracket(text: str, start: int) -> int:
    depth = 1
    i = start
    while i < len(text) and depth:
        if text[i] == "[":
            depth += 1
        elif text[i] == "]":
            depth -= 1
        i += 1
    return i


def skip_block(text: str, start: int) -> int:
    depth = 1
    i = start + 1
    while i < len(text) and depth:
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
        i += 1
    return i


def attributes(code: str):
    i = 0
    length = len(code)
    while i < length:
        if code[i] == "#":
            cursor = i + 1
            while cursor < length and code[cursor].isspace():
                cursor += 1
            if cursor < length and code[cursor] == "!":
                cursor += 1
                while cursor < length and code[cursor].isspace():
                    cursor += 1
            if cursor < length and code[cursor] == "[":
                end = skip_bracket(code, cursor + 1)
                yield i, end, code[i:end]
                i = end
                continue
        i += 1


def item_end(code: str, start: int) -> int:
    i = start
    depth = 0
    while i < len(code):
        char = code[i]
        if char in "([":
            depth += 1
        elif char in ")]":
            depth = max(0, depth - 1)
        elif depth == 0 and char == "{":
            return skip_block(code, i)
        elif depth == 0 and char == ";":
            return i + 1
        i += 1
    return len(code)


def test_regions(code: str) -> list[tuple[int, int]]:
    regions = []
    for start, end, attribute in attributes(code):
        if re.fullmatch(r"#!?\[\s*cfg\s*\(\s*test\s*\)\s*\]", attribute):
            regions.append((start, item_end(code, end)))
    return regions


def inside(regions: list[tuple[int, int]], position: int) -> bool:
    return any(start <= position < end for start, end in regions)


def violations_in(source: str) -> list[tuple[int, str]]:
    code = mask_non_code(source)
    regions = test_regions(code)
    found = []
    for start, _end, attribute in attributes(code):
        if not LINT_WORD.search(attribute) or inside(regions, start):
            continue
        line = source.count("\n", 0, start) + 1
        found.append((line, source.splitlines()[line - 1].strip()))
    return found


def module_path(source: pathlib.Path, name: str) -> list[pathlib.Path]:
    if source.name in ("lib.rs", "main.rs", "mod.rs"):
        base = source.parent
    else:
        base = source.parent / source.stem
    return [base / f"{name}.rs", base / name / "mod.rs"]


def mark_test_modules(
    source: pathlib.Path,
    code: str,
    test_files: set[pathlib.Path],
    seen: set[pathlib.Path],
) -> None:
    if source in seen:
        return
    seen.add(source)
    pattern = MODULE if source in test_files else TEST_MODULE
    for match in pattern.finditer(code):
        name = match.group(1)
        for candidate in module_path(source, name):
            if candidate.exists():
                test_files.add(candidate)
                mark_test_modules(
                    candidate,
                    mask_non_code(candidate.read_text()),
                    test_files,
                    seen,
                )
                break


def self_test() -> bool:
    cases = [
        ("#[expect(clippy::too_many_lines)]\nfn x() {}\n", 1),
        ("#[inline] #[expect(clippy::foo)]\nfn x() {}\n", 1),
        ("# [expect(clippy::foo)]\nfn x() {}\n", 1),
        ("// #[cfg(test)]\n#[expect(clippy::foo)]\nfn x() {}\n", 1),
        ("/* #[cfg(test)] */\n#[allow(clippy::foo)]\nfn x() {}\n", 1),
        (
            '#[cfg(test)]\nmod tests {\n    #[expect(clippy::foo)]\n}\n'
            '#[expect(clippy::bar)]\nfn x() {}\n',
            1,
        ),
        (
            'const TEXT: &str = "#[cfg(test)] #[expect(clippy::foo)]";\n'
            '#[expect(clippy::bar)]\nfn x() {}\n',
            1,
        ),
        ("#[cfg_attr(not(test), expect(clippy::foo))]\nfn x() {}\n", 1),
        ('#[doc = "expect(clippy::foo)"]\nfn x() {}\n', 0),
    ]
    ok = True
    for source, expected in cases:
        found = violations_in(source)
        if len(found) != expected:
            print(
                f"self-test failed: expected {expected} violations, "
                f"found {len(found)} in {source!r}"
            )
            ok = False
    return ok


def main(argv: list[str]) -> int:
    if argv == ["--self-test"]:
        return 0 if self_test() else 1
    prefixes = [ROOT / arg for arg in argv]
    files = rust_files()
    codes = {path: mask_non_code(path.read_text()) for path in files}
    test_files = {
        path
        for path in files
        if "tests" in path.relative_to(ROOT).parts
        or path.name in ("tests.rs", "test_support.rs")
    }
    seen: set[pathlib.Path] = set()
    for source in files:
        mark_test_modules(source, codes[source], test_files, seen)

    violations = []
    for path in files:
        if prefixes and not any(
            prefix in path.parents or path == prefix for prefix in prefixes
        ):
            continue
        if path in test_files:
            continue
        for line, snippet in violations_in(path.read_text()):
            violations.append((path.relative_to(ROOT), line, snippet))

    if not violations:
        return 0
    for path, line, snippet in violations:
        print(f"{path}:{line}: {snippet}")
    print(f"{len(violations)} lint attribute(s) outside tests")
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
