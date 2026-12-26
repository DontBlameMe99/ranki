#!/usr/bin/env python3
"""Nightly Anki and Ranki parity harness.

The commands are independent: plan resolves the run, stage runs one
fixture through one stage, report aggregates shards and prepares issue
payloads, tickets exports open issues from the Tangled tracker, and issues
applies or reviews those payloads. Anki is only imported by a short-lived
helper so this harness itself needs no third-party modules.
"""

from __future__ import annotations

import argparse
import glob
import hashlib
import json
import os
import re
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
import urllib.parse
import urllib.request
import zipfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

VERSION = 1
STAGES = ("import", "replay", "export", "reimport", "filtered")
STEPS = 48
DAYS = 30
LABEL = "ranki-anki-parity"
VERSION_RE = re.compile(r"^\d+\.\d+\.\d+$")


def numeric_version(value):
    return tuple(int(part) for part in re.findall(r"\d+", str(value)))
MISSING = object()
DEFAULT_FSRS6 = [
    0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722,
    0.1666, 0.796, 1.4835, 0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425,
    0.0912, 0.0658, 0.1542,
]


class HarnessError(Exception):
    pass


def fail(message):
    raise HarnessError(message)


def read_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def write_json(path, value):
    target = Path(path)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def digest(value):
    if isinstance(value, str):
        value = value.encode("utf-8")
    return hashlib.sha256(value).hexdigest()


def sha256_file(path):
    value = hashlib.sha256()
    with Path(path).open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            value.update(block)
    return value.hexdigest()


def run(command, env=None, cwd=None):
    result = subprocess.run(command, env=env, cwd=cwd, check=False,
                            capture_output=True, text=True)
    if result.returncode:
        tail = (result.stderr or result.stdout).strip().splitlines()[-12:]
        fail(f"{Path(command[0]).name} exited {result.returncode}: "
             + " | ".join(tail))
    return result.stdout


def first_line(value):
    for line in str(value).splitlines():
        if line.strip():
            return line.strip()
    return ""


def repository_name():
    value = os.environ.get("GITHUB_REPOSITORY", "").strip()
    if value:
        return value
    root = Path(__file__).resolve().parent.parent
    result = subprocess.run(["git", "remote", "get-url", "origin"], cwd=root,
                            check=False, capture_output=True, text=True)
    if result.returncode:
        return ""
    url = first_line(result.stdout)
    url = re.sub(r"^git@[^:]+:", "", url)
    url = re.sub(r"^https?://[^/]+/", "", url)
    url = url.removesuffix(".git")
    parts = url.split("/")
    return "/".join(parts[-2:]) if len(parts) >= 2 else ""


def pypi_version_key(value):
    if not VERSION_RE.match(value):
        return None
    return tuple(int(part) for part in value.split("."))


def wheel_score(filename):
    parts = filename[:-4].split("-")
    if len(parts) < 4:
        return -1
    python, abi, platform = parts[2], parts[3], "-".join(parts[4:])
    score = 0
    if python == f"cp{sys.version_info.major}{sys.version_info.minor}":
        score += 40
    elif abi == "abi3" or python.startswith("py"):
        score += 20
    machine = os.uname().machine.lower()
    machine = "x86_64" if machine == "amd64" else machine
    if platform.endswith(machine) or machine in platform:
        score += 10
    if "manylinux" in platform:
        score += 3
    if "musllinux" in platform:
        score += 1
    return score


def resolve_anki():
    url = "https://pypi.org/pypi/anki/json"
    with urllib.request.urlopen(url, timeout=30) as response:
        data = json.load(response)
    versions = [version for version, files in data.get("releases", {}).items()
                if pypi_version_key(version) and files]
    if not versions:
        fail("PyPI has no stable Anki release")
    version = max(versions, key=pypi_version_key)
    files = data["releases"][version]
    wheels = sorted((item for item in files if item["filename"].endswith(".whl")),
                    key=lambda item: (wheel_score(item["filename"]), item["filename"]),
                    reverse=True)
    if not wheels:
        fail(f"Anki {version} has no wheel")
    chosen = wheels[0]
    return {
        "version": version,
        "wheel": chosen["filename"],
        "wheel_url": chosen["url"],
        "wheel_sha256": chosen["digests"]["sha256"],
        "wheels": sorted(item["filename"] for item in wheels),
    }


def fixture_rows(directory):
    root = Path(directory).resolve()
    manifest_path = root / "manifest.json"
    manifest = read_json(manifest_path) if manifest_path.is_file() else {}
    if isinstance(manifest, dict) and isinstance(manifest.get("fixtures"), list):
        rows = manifest["fixtures"]
    elif isinstance(manifest, dict) and isinstance(manifest.get("decks"), list):
        rows = manifest["decks"]
    elif isinstance(manifest, dict):
        rows = [dict(value, key=key) for key, value in manifest.items()
                if isinstance(value, dict) and value.get("id")]
    else:
        rows = []
    if not rows:
        rows = [{"id": path.stem} for path in sorted((root / "decks").glob("*.apkg"))]
    decks = []
    seen = set()
    for row in rows:
        deck_id = str(row.get("id") or row.get("key") or "").strip()
        if not deck_id or deck_id in seen:
            continue
        seen.add(deck_id)
        package = root / "decks" / f"{deck_id}.apkg"
        metadata_path = root / "decks" / f"{deck_id}.json"
        if not package.is_file():
            fail(f"fixture package not found: {package}")
        metadata = read_json(metadata_path) if metadata_path.is_file() else {}
        if not isinstance(metadata, dict):
            metadata = {}
        metadata.update({key: value for key, value in row.items() if key != "key"})
        metadata["id"] = deck_id
        size = package.stat().st_size
        if not size:
            fail(f"fixture package is empty: {package}")
        actual = sha256_file(package)
        recorded = str(metadata.get("sha256", "")).strip()
        if recorded and recorded != actual:
            fail(f"fixture hash mismatch for {package}: "
                 f"{actual} != {recorded}")
        decks.append({
            "id": deck_id,
            "category": str(metadata.get("category", "")),
            "title": str(metadata.get("title", "")),
            "license": str(metadata.get("license", "")),
            "cards": metadata.get("cards"),
            "size": size,
            "path": str(package),
            "sha256": actual,
        })
    if not decks:
        fail(f"no fixtures found under {root}")
    return decks, str(manifest_path) if manifest_path.is_file() else None


def command_plan(args):
    date = datetime.strptime(args.date, "%Y-%m-%d").replace(tzinfo=timezone.utc)
    frozen = date.replace(hour=12)
    ranki_head = first_line(run(["git", "rev-parse", "HEAD"],
                                cwd=Path(__file__).resolve().parent.parent))
    decks, manifest = fixture_rows(args.fixtures)
    anki = resolve_anki()
    seeds = {stage: date.strftime("%Y%m%d") + "-" + stage for stage in STAGES}
    identity = {
        "date": args.date,
        "frozen_time": frozen.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "anki": anki,
        "ranki_sha": ranki_head,
        "decks": {deck["id"]: deck["sha256"] for deck in decks},
    }
    plan = {
        "version": VERSION,
        "id": digest(canonical(identity))[:20],
        "date": args.date,
        "frozen_time": identity["frozen_time"],
        "epoch": int(frozen.timestamp()),
        "seeds": seeds,
        "anki": anki,
        "ranki": {"sha": ranki_head},
        "fixtures": {
            "dir": str(Path(args.fixtures).resolve()),
            "manifest": manifest,
            "decks": decks,
        },
        "repository": repository_name(),
        "shards": [{"name": f"{stage}-{deck['id']}", "stage": stage, "deck": deck["id"]}
                   for stage in STAGES for deck in decks],
    }
    write_json(args.out, plan)
    print(plan["id"])
    return 0


ANKI_HELPER = r'''
import json
import os
import sys
import sqlite3

from anki.collection import Collection, ImportAnkiPackageRequest
from anki.decks_pb2 import FilteredDeckForUpdate
from anki.import_export_pb2 import ImportAnkiPackageOptions, ExportAnkiPackageOptions
from anki.scheduler.v3 import CardAnswer
import anki
from importlib.metadata import version as package_version


def queued(col, deck_id=None):
    seen = set()
    if deck_id is None:
        ids = [deck.id for deck in col.decks.all_names_and_ids()]
    else:
        ids = [deck_id]
    for selected in ids:
        col.decks.select(selected)
        for index, item in enumerate(col.sched.get_queued_cards(fetch_limit=100000).cards):
            card_id = int(item.card.id)
            if card_id in seen:
                continue
            seen.add(card_id)
            yield item, index == 0




def main():
    command = sys.argv[1]
    if command == "version":
        print(json.dumps({"version": package_version("anki")}))
        return
    path = sys.argv[2]
    col = Collection(path)
    try:
        if command == "import":
            col.set_config("fsrs", True)
            col.set_config("loadBalancerEnabled", True)
            request = ImportAnkiPackageRequest(
                package_path=sys.argv[3],
                options=ImportAnkiPackageOptions(
                    merge_notetypes=True, update_notes=0, update_notetypes=0,
                    with_scheduling=True, with_deck_configs=True))
            col.import_anki_package(request)
            print(json.dumps({"ok": True}))
        elif command == "due":
            cards = []
            deck_id = int(sys.argv[3]) if len(sys.argv) > 3 else None
            connection = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
            guids = {row[0]: row[1]
                     for row in connection.execute("SELECT id, guid FROM notes")}
            connection.close()
            for item, top in queued(col, deck_id):
                guid = str(guids.get(int(item.card.note_id), item.card.note_id))
                cards.append({"id": int(item.card.id), "guid": guid,
                              "ord": int(item.card.template_idx), "top": top})
            print(json.dumps({"cards": cards}))
        elif command == "answer":
            card_id = int(sys.argv[3])
            rating = int(sys.argv[4])
            answered_at = int(sys.argv[5])
            deck_id = int(sys.argv[6]) if len(sys.argv) > 6 else None
            for item, top in queued(col, deck_id):
                if not top or int(item.card.id) != card_id:
                    continue
                states = item.states
                chosen = [states.again, states.hard, states.good,
                          states.easy][rating - 1]
                col.sched.answer_card(CardAnswer(
                    card_id=card_id, current_state=states.current,
                    new_state=chosen, rating=rating - 1,
                    answered_at_millis=answered_at, milliseconds_taken=0))
                print(json.dumps({"ok": True}))
                break
            else:
                raise RuntimeError(f"card is not queued: {card_id}")
        elif command == "filtered_create":
            spec = json.loads(sys.argv[3])
            request = FilteredDeckForUpdate(name=spec["name"])
            config = request.config
            config.reschedule = bool(spec["reschedule"])
            for term in spec["search_terms"]:
                entry = config.search_terms.add()
                entry.search = term["search"]
                entry.limit = int(term["limit"])
                entry.order = int(term["order"])
            config.preview_again_secs = int(spec["preview_again_secs"])
            config.preview_hard_secs = int(spec["preview_hard_secs"])
            config.preview_good_secs = int(spec["preview_good_secs"])
            request.allow_empty = bool(spec.get("allow_empty", False))
            created = col.sched.add_or_update_filtered_deck(request)
            stored = col.sched.get_or_create_filtered_deck(created.id)
            print(json.dumps({"id": int(created.id), "name": stored.name}))
        elif command == "filtered_rebuild":
            deck_id = int(sys.argv[3])
            col.sched.rebuild_filtered_deck(deck_id)
            print(json.dumps({"ok": True, "id": deck_id}))
        elif command == "filtered_empty":
            deck_id = int(sys.argv[3])
            col.sched.empty_filtered_deck(deck_id)
            print(json.dumps({"ok": True, "id": deck_id}))
        elif command == "export":
            col.export_anki_package(
                out_path=sys.argv[3],
                options=ExportAnkiPackageOptions(
                    with_scheduling=True, with_deck_configs=True,
                    with_media=True, legacy=False),
                limit=None)
            print(json.dumps({"ok": True}))
        else:
            raise RuntimeError(f"unknown helper command: {command}")
    finally:
        col.close()


main()
'''


def faketime_library(env):
    candidates = [env.get("LIBFAKETIME"), env.get("FAKETIME_LIB")]
    for base in env.get("LD_LIBRARY_PATH", "").split(":"):
        if base:
            candidates.append(str(Path(base) / "libfaketime.so.1"))
    candidates.extend([
        "/usr/lib/x86_64-linux-gnu/faketime/libfaketime.so.1",
        "/usr/lib/aarch64-linux-gnu/faketime/libfaketime.so.1",
        "/usr/lib/faketime/libfaketime.so.1",
    ])
    for pattern in ("/nix/store/*-libfaketime-*/lib/libfaketime.so.1",):
        candidates.extend(sorted(glob.glob(pattern)))
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return str(Path(candidate).resolve())
    fail("libfaketime not found; set LIBFAKETIME to libfaketime.so.1")


def frozen_env(base, epoch, ranki_config=None):
    stamp = datetime.fromtimestamp(epoch, timezone.utc).strftime("%Y-%m-%d %H:%M:%S")
    env = base.copy()
    env.update({
        "TZ": "UTC",
        "FAKETIME": stamp,
        "FAKETIME_DONT_FAKE_MONOTONIC": "1",
        "FAKETIME_NO_CACHE": "1",
    })
    env["LD_PRELOAD"] = " ".join(part for part in
                                 [faketime_library(env), env.get("LD_PRELOAD", "")]
                                 if part)
    if ranki_config is not None:
        env["RANKI_CONFIG_DIR"] = str(ranki_config)
        env["RANKI_DEV_NOW_SECS"] = str(epoch)
    else:
        env.pop("RANKI_DEV_NOW_SECS", None)
    return env


def anki_python():
    return os.environ.get("ANKI_PYTHON") or sys.executable


def anki_call(helper, python, command, env, *arguments):
    environment = env.copy()
    extra = os.environ.get("ANKI_PYTHONPATH", "")
    if extra:
        environment["PYTHONPATH"] = ":".join(
            part for part in [extra, environment.get("PYTHONPATH", "")] if part)
    output = run([python, str(helper), command, *map(str, arguments)], env=environment)
    return json.loads(output)


def ranki_call(binary, data, env, *arguments):
    return run([str(binary), "--data-dir", str(data), "--no-sync",
                "--no-sync-auto", *map(str, arguments)], env=env)


def init_ranki(root):
    data = root / "ranki-data"
    config = root / "ranki-config"
    config.mkdir(parents=True, exist_ok=True)
    data.mkdir(parents=True, exist_ok=True)
    (config / "config.toml").write_text(
        "[scheduler]\nauto_optimize = false\n", encoding="utf-8")
    return data, config


def unicase(left, right):
    """Compare like Anki's unicase collation: case insensitive."""
    if isinstance(left, bytes) or isinstance(right, bytes):
        left = left.decode("utf-8", "surrogateescape") if isinstance(left, bytes) else left
        right = right.decode("utf-8", "surrogateescape") if isinstance(right, bytes) else right
    a, b = left.casefold(), right.casefold()
    return (a > b) - (a < b)


def sqlite_connection(path):
    if not Path(path).is_file():
        fail(f"collection not found: {path}")
    connection = sqlite3.connect(f"file:{Path(path).resolve()}?mode=ro", uri=True)
    connection.row_factory = sqlite3.Row
    connection.create_collation("unicase", unicase)
    return connection


def table_names(connection):
    return {row[0] for row in connection.execute(
        "SELECT name FROM sqlite_master WHERE type='table'")}



def norm_data(value):
    text = ptext(value)
    if not text:
        return "{}"
    try:
        return canonical(json.loads(text))
    except ValueError:
        return text

def json_blob(value, default=None):
    if not value:
        return {} if default is None else default
    if isinstance(value, (dict, list)):
        return value
    try:
        parsed = json.loads(value)
    except (TypeError, ValueError):
        return {} if default is None else default
    return parsed if isinstance(parsed, (dict, list)) else ({} if default is None else default)


def varint(data, pos):
    value = shift = 0
    while pos < len(data):
        byte = data[pos]
        pos += 1
        value |= (byte & 0x7F) << shift
        if byte < 0x80:
            return value, pos
        shift += 7
    fail("truncated protobuf varint")


def proto_fields(blob):
    fields = {}
    if not isinstance(blob, (bytes, bytearray)):
        return fields
    pos = 0
    while pos < len(blob):
        tag, pos = varint(blob, pos)
        number, wire = tag >> 3, tag & 7
        if wire == 0:
            value, pos = varint(blob, pos)
        elif wire == 1:
            value = struct.unpack_from("<d", blob, pos)[0]
            pos += 8
        elif wire == 2:
            size, pos = varint(blob, pos)
            value = bytes(blob[pos:pos + size])
            pos += size
        elif wire == 5:
            value = struct.unpack_from("<f", blob, pos)[0]
            pos += 4
        else:
            fail(f"unsupported protobuf wire type {wire}")
        fields.setdefault(number, []).append(value)
    return fields


def pget(fields, number, default=None):
    values = fields.get(number, [])
    return values[0] if values else default


def sget(mapping, key, default=None):
    value = mapping.get(key, default)
    return value[0] if isinstance(value, list) and value else (
        default if isinstance(value, list) else value)

def packed_ints(blob):
    if not isinstance(blob, bytes):
        return [int(blob)]
    values = []
    pos = 0
    while pos < len(blob):
        value, pos = varint(blob, pos)
        values.append(value)
    return values


def packed_floats(blob):
    if not isinstance(blob, bytes):
        return [float(blob)]
    if len(blob) % 4:
        fail("malformed packed float field")
    return list(struct.unpack(f"<{len(blob) // 4}f", blob))


def repeated_values(fields, number, packed):
    result = []
    for value in fields.get(number, []):
        result.extend(packed(value))
    return result


def ptext(value, default=""):
    if value is None:
        return default
    if isinstance(value, bytes):
        try:
            return value.decode("utf-8")
        except UnicodeDecodeError:
            return value.hex()
    return str(value)


def f32(value):
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return value
    return struct.unpack("<f", struct.pack("<f", float(value)))[0]


def dig(value, *path, default=None):
    for part in path:
        if not isinstance(value, dict) or part not in value:
            return default
        value = value[part]
    return value


def sub_config(blob):
    values = proto_fields(blob)
    known = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11}
    nested = values.get(5, [])
    if nested and not (known & set(values)):
        return proto_fields(nested[0])
    return values


def legacy_field_value(entry, key):
    """Reads a legacy field key, which Anki writes in camelCase."""
    camel = key.split("_")[0] + "".join(
        part.title() for part in key.split("_")[1:])
    return entry.get(key, entry.get(camel, False))


def norm_field(entry):
    config = entry.get("config", {})
    if isinstance(config, bytes):
        config = sub_config(config)
    return {
        "ord": int(entry.get("ord", 0)),
        "name": ptext(entry.get("name")),
        "sticky": bool(sget(config, 1, entry.get("sticky", False))),
        "rtl": bool(sget(config, 2, entry.get("rtl", False))),
        "font": ptext(sget(config, 3, entry.get("font", "Arial")), "Arial"),
        "size": int(sget(config, 4, entry.get("size", 20)) or 20),
        "description": ptext(sget(config, 5, entry.get("description", ""))),
        "plain_text": bool(sget(config, 6, legacy_field_value(entry, "plain_text"))),
        "collapsed": bool(sget(config, 7, entry.get("collapsed", False))),
        "exclude_from_search": bool(sget(config, 8, legacy_field_value(entry, "exclude_from_search"))),
        "tag": sget(config, 10, entry.get("tag")),
        "prevent_deletion": bool(sget(config, 11, legacy_field_value(entry, "prevent_deletion"))),
    }


def norm_template(entry):
    config = entry.get("config", {})
    if isinstance(config, bytes):
        config = sub_config(config)
    return {
        "ord": int(entry.get("ord", 0)),
        "name": ptext(entry.get("name")),
        "qfmt": ptext(sget(config, 1, entry.get("qfmt", ""))),
        "afmt": ptext(sget(config, 2, entry.get("afmt", ""))),
        "bqfmt": ptext(sget(config, 3, entry.get("bqfmt", ""))),
        "bafmt": ptext(sget(config, 4, entry.get("bafmt", ""))),
        "bfont": ptext(sget(config, 6, entry.get("bfont", ""))),
        "bsize": int(sget(config, 7, entry.get("bsize", 0)) or 0),
    }


def normalize_requirements(entries):
    result = []
    kinds = {0: "none", 1: "any", 2: "all"}
    for entry in entries or []:
        if isinstance(entry, bytes):
            values = proto_fields(entry)
            result.append([
                int(pget(values, 1, 0)),
                kinds.get(int(pget(values, 2, 0)), "none"),
                [int(value) for value in repeated_values(values, 3, packed_ints)],
            ])
        elif isinstance(entry, (list, tuple)) and len(entry) >= 3:
            result.append([int(entry[0]), str(entry[1]), [int(value) for value in entry[2]]])
    return sorted(result, key=canonical)


def norm_note_type(entry, name=None):
    config = entry.get("config", {})
    if isinstance(config, bytes):
        config = proto_fields(config)
        requirements = config.get(8, [])
        type_value = pget(config, 1, 0)
    else:
        requirements = entry.get("req", [])
        type_value = entry.get("type", 0)
    return {
        "name": ptext(name if name is not None else entry.get("name")),
        "type": int(type_value or 0),
        "sortf": int((pget(config, 2) if isinstance(config, dict) and 2 in config
                      else entry.get("sortf", 0)) or 0),
        "css": ptext(pget(config, 3) if isinstance(config, dict) and 3 in config
                     else entry.get("css", "")),
        "latex_pre": ptext(pget(config, 5) if isinstance(config, dict) and 5 in config
                           else entry.get("latexPre", "")),
        "latex_post": ptext(pget(config, 6) if isinstance(config, dict) and 6 in config
                            else entry.get("latexPost", "")),
        "latex_svg": bool(pget(config, 7, False) if isinstance(config, dict)
                          else entry.get("latexsvg", False)),
        "req": normalize_requirements(requirements),
        "fields": sorted([norm_field(item) for item in
                          (entry.get("flds", entry.get("fields", [])))],
                         key=lambda item: item["ord"]),
        "templates": sorted([norm_template(item) for item in
                             (entry.get("tmpls", entry.get("templates", [])))],
                            key=lambda item: item["ord"]),
    }


def norm_search_terms(entries):
    result = []
    for entry in entries or []:
        if isinstance(entry, bytes):
            values = proto_fields(entry)
            result.append({
                "search": ptext(pget(values, 1, "")),
                "limit": int(pget(values, 2, 0) or 0),
                "order": int(pget(values, 3, 0) or 0),
            })
        elif isinstance(entry, (list, tuple)) and len(entry) >= 3:
            result.append({
                "search": ptext(entry[1]),
                "limit": int(entry[0] or 0),
                "order": int(entry[2] or 0),
            })
    return result


def norm_filtered_deck(name, reschedule, terms, again, hard, good):
    return {
        "name": name,
        "kind": "filtered",
        "reschedule": bool(reschedule),
        "search_terms": terms,
        "preview_again_secs": int(again or 0),
        "preview_hard_secs": int(hard or 0),
        "preview_good_secs": int(good or 0),
    }


def normalize_deck(entry, name=None):
    deck_name = ptext(name if name is not None else entry.get("name")).replace("\x1f", "::")
    kind = entry.get("kind")
    if isinstance(kind, bytes):
        kind_fields = proto_fields(kind)
        filtered = pget(kind_fields, 2)
        if filtered is not None:
            values = proto_fields(filtered)
            return norm_filtered_deck(
                deck_name, pget(values, 1, False), norm_search_terms(values.get(2)),
                pget(values, 7, 0), pget(values, 5, 0), pget(values, 6, 0))
        normal = proto_fields(pget(kind_fields, 1, b"")) if 1 in kind_fields else {}
    elif isinstance(kind, dict):
        normal = kind.get("normal", {})
    else:
        if int(entry.get("dyn", 0) or 0):
            return norm_filtered_deck(
                deck_name, entry.get("resched", 0), norm_search_terms(entry.get("terms")),
                entry.get("previewAgainSecs"), entry.get("previewHardSecs"),
                entry.get("previewGoodSecs"))
        return {
            "name": deck_name,
            "kind": "normal",
            "description": ptext(entry.get("desc", "")),
            "extend_new": int(entry.get("extendNew", 0) or 0),
            "extend_review": int(entry.get("extendRev", 0) or 0),
            "markdown_description": bool(entry.get("mdDesc", False)),
            "new_limit": entry.get("newLimit"),
            "review_limit": entry.get("reviewLimit"),
            "desired_retention": f32(entry.get("desiredRetention")),
        }
    return {
        "name": deck_name,
        "kind": "normal",
        "description": ptext(pget(normal, 4, entry.get("desc", ""))),
        "extend_new": int(pget(normal, 2, entry.get("extendNew", 0)) or 0),
        "extend_review": int(pget(normal, 3, entry.get("extendRev", 0)) or 0),
        "markdown_description": bool(pget(normal, 5, entry.get("mdDesc", False))),
        "new_limit": pget(normal, 7, entry.get("newLimit")),
        "review_limit": pget(normal, 6, entry.get("reviewLimit")),
        "desired_retention": f32(pget(normal, 10, entry.get("desiredRetention"))),
    }


def normalize_deck_config(entry, name=None, proto=False):
    source = proto_fields(entry.get("config", b"")) if proto else {}
    legacy = entry if not proto else {}

    def value(number, *path, default=None, cast=None):
        if number in source:
            result = pget(source, number)
        else:
            result = dig(legacy, *path, default=default)
        if cast is f32 and isinstance(result, (int, float)) and not isinstance(result, bool):
            return f32(result)
        if cast is int and result is not None:
            return int(result)
        if cast is bool:
            return bool(result)
        return result

    def steps(number, *path):
        if number in source:
            return [f32(item) for item in repeated_values(source, number, packed_floats)]
        return [f32(item) for item in dig(legacy, *path, default=[]) or []]

    fsrs6 = steps(6, "fsrsParams6")
    if not fsrs6:
        fsrs6 = [f32(item) for item in DEFAULT_FSRS6]
    initial = value(11, "new", "initialFactor", default=2500)
    if 11 not in source and isinstance(initial, (int, float)):
        initial = f32(float(initial) / 1000.0)
    return {
        "name": ptext(name if name is not None else entry.get("name")),
        "learn_steps": steps(1, "new", "delays"),
        "relearn_steps": steps(2, "lapse", "delays"),
        "fsrs_params_4": steps(3, "fsrsParams4"),
        "fsrs_params_5": steps(5, "fsrsParams5"),
        "fsrs_params_6": fsrs6,
        "easy_days_percentages": steps(4, "easyDaysPercentages"),
        "new_per_day": value(9, "new", "perDay", default=20, cast=int),
        "reviews_per_day": value(10, "rev", "perDay", default=200, cast=int),
        "new_per_day_minimum": value(35, "newPerDayMinimum", default=0, cast=int),
        "initial_ease": f32(initial),
        "easy_multiplier": value(12, "rev", "ease4", default=2.5, cast=f32),
        "hard_multiplier": value(13, "rev", "hardFactor", default=1.2, cast=f32),
        "lapse_multiplier": value(14, "lapse", "mult", default=0.0, cast=f32),
        "interval_multiplier": value(15, "rev", "ivlFct", default=1.0, cast=f32),
        "maximum_review_interval": value(16, "rev", "maxIvl", default=36500, cast=int),
        "minimum_lapse_interval": value(17, "lapse", "minInt", default=1, cast=int),
        "graduating_interval_good": value(18, "new", "ints", default=[1, 4, 0], cast=int)
        if 18 in source else int(dig(legacy, "new", "ints", default=[1, 4, 0])[0]),
        "graduating_interval_easy": value(19, "new", "ints", default=[1, 4, 0], cast=int)
        if 19 in source else int(dig(legacy, "new", "ints", default=[1, 4, 0])[1]),
        "leech_action": value(21, "lapse", "leechAction", default=0, cast=int),
        "leech_threshold": value(22, "lapse", "leechFails", default=8, cast=int),
        "bury_new": value(27, "new", "bury", default=False, cast=bool),
        "bury_reviews": value(28, "rev", "bury", default=False, cast=bool),
        "bury_interday_learning": value(29, "buryInterdayLearning", default=False, cast=bool),
        "disable_autoplay": (bool(pget(source, 23, False)) if 23 in source
                             else not bool(legacy.get("autoplay", True))),
        "show_timer": (bool(pget(source, 25, False)) if 25 in source
                       else bool(legacy.get("timer", 0))),
        "stop_timer_on_answer": value(38, "stopTimerOnAnswer", default=False, cast=bool),
        "seconds_to_show_question": value(41, "secondsToShowQuestion", default=0.0, cast=f32),
        "seconds_to_show_answer": value(42, "secondsToShowAnswer", default=0.0, cast=f32),
        "wait_for_audio": value(44, "waitForAudio", default=True, cast=bool),
        "desired_retention": value(37, "desiredRetention", default=0.9, cast=f32),
        "ignore_revlogs_before_date": ptext(value(46, "ignoreRevlogsBeforeDate", default="")),
        "param_search": ptext(value(45, "weightSearch", default="")),
    }


def media_references(fields):
    found = set()
    pattern = re.compile(
        r"\[sound:([^\]]+)\]|(?:src|href)=[\"']([^\"']+)[\"']|"
        r"\[\[([^\]|]+\.(?:png|jpe?g|gif|webp|svg|mp3|ogg|wav))", re.I)
    for text in fields:
        for match in pattern.finditer(text or ""):
            name = next(part for part in match.groups() if part)
            if name.lower().startswith(("http:", "https:", "data:")):
                continue
            found.add(urllib.parse.unquote(name).strip())
    return sorted(found)


def inventory(directory, names=None):
    root = Path(directory)
    if not root.is_dir():
        return []
    if names is None:
        names = [path.name for path in root.iterdir() if path.is_file()]
    result = []
    for name in sorted(set(names)):
        path = root / Path(name).name
        if path.is_file():
            result.append([Path(name).name, sha256_file(path)])
    return result


def sqlite_snapshot(path, media_dir=None):
    connection = sqlite_connection(path)
    try:
        tables = table_names(connection)
        colrow = connection.execute(
            "SELECT conf, models, decks, dconf, tags FROM col WHERE id=1").fetchone()
        legacy = dict(zip(("conf", "models", "decks", "dconf", "tags"),
                          tuple(colrow) if colrow else (None,) * 5))
        models_json = json_blob(legacy["models"])
        decks_json = json_blob(legacy["decks"])
        dconf_json = json_blob(legacy["dconf"])
        tags_json = json_blob(legacy["tags"])

        note_types = {}
        type_names = {}
        if "notetypes" in tables:
            for row in connection.execute("SELECT id, name, config FROM notetypes"):
                name = ptext(row["name"])
                type_names[str(row["id"])] = name
                note_types[name] = norm_note_type({"config": row["config"]}, name)
            field_rows = {}
            if "fields" in tables:
                for row in connection.execute("SELECT ntid, ord, name, config FROM fields"):
                    field_rows.setdefault(str(row["ntid"]), []).append(dict(row))
            template_rows = {}
            if "templates" in tables:
                for row in connection.execute(
                        "SELECT ntid, ord, name, config FROM templates"):
                    template_rows.setdefault(str(row["ntid"]), []).append(dict(row))
            for key, name in type_names.items():
                note_types[name]["fields"] = sorted(
                    [norm_field(item) for item in field_rows.get(key, [])],
                    key=lambda item: item["ord"])
                note_types[name]["templates"] = sorted(
                    [norm_template(item) for item in template_rows.get(key, [])],
                    key=lambda item: item["ord"])
        else:
            for key, entry in models_json.items():
                name = ptext(entry.get("name", ""))
                type_names[str(key)] = name
                note_types[name] = norm_note_type(entry, name)

        deck_names = {}
        decks = {}
        if "decks" in tables:
            for row in connection.execute("SELECT id, name, common, kind FROM decks"):
                name = ptext(row["name"]).replace("\x1f", "::")
                deck_names[str(row["id"])] = name
                decks[name] = normalize_deck({
                    "common": row["common"], "kind": row["kind"]}, name)
        else:
            for key, entry in decks_json.items():
                name = ptext(entry.get("name", "")).replace("\x1f", "::")
                deck_names[str(key)] = name
                decks[name] = normalize_deck(entry, name)

        deck_configs = {}
        if "deck_config" in tables:
            for row in connection.execute("SELECT id, name, config FROM deck_config"):
                deck_configs[ptext(row["name"])] = normalize_deck_config(
                    {"config": row["config"]}, row["name"], proto=True)
        else:
            for key, entry in dconf_json.items():
                deck_configs[ptext(entry.get("name", key))] = normalize_deck_config(entry)

        tag_registry = {}
        if "tags" in tables:
            for row in connection.execute("SELECT tag, collapsed FROM tags"):
                tag_registry[ptext(row["tag"])] = bool(row["collapsed"])
        else:
            for name, collapsed in tags_json.items():
                tag_registry[str(name)] = bool(int(collapsed) if isinstance(collapsed, int)
                                               else collapsed)

        notes = {}
        card_keys = {}
        references = {}
        for row in connection.execute(
                "SELECT id, guid, mid, tags, flds, sfld, csum, flags, data FROM notes"):
            guid = ptext(row["guid"])
            fields = ptext(row["flds"]).split("\x1f")
            notes[guid] = {
                "note_type": type_names.get(str(row["mid"]), str(row["mid"])),
                "fields": fields,
                "sort_field": ptext(row["sfld"]),
                "checksum": int(row["csum"]),
                "flags": int(row["flags"]),
                "data": norm_data(row["data"]),
                "tags": sorted(tag for tag in ptext(row["tags"]).split() if tag),
            }
            card_keys[str(row["id"])] = guid
            references[guid] = media_references(fields)

        cards = {}
        for row in connection.execute(
                "SELECT id, nid, did, ord, type, queue, due, ivl, factor, reps, "
                "lapses, left, odue, odid, flags, data FROM cards"):
            guid = card_keys.get(str(row["nid"]), str(row["nid"]))
            queue = int(row["queue"])
            odid = int(row["odid"])
            cards[f"{guid}:{row['ord']}"] = {
                "deck": deck_names.get(str(row["did"]), str(row["did"])),
                "type": int(row["type"]),
                "queue": queue,
                "due": 0 if queue in (1, 4) else int(row["due"]),
                "interval": int(row["ivl"]),
                "factor": int(row["factor"]),
                "reps": int(row["reps"]),
                "lapses": int(row["lapses"]),
                "left": int(row["left"]),
                "odue": 0 if queue in (1, 4) else int(row["odue"]),
                "odid": 0 if odid == 0 else deck_names.get(str(odid), str(odid)),
                "flags": int(row["flags"]),
                "data": norm_data(row["data"]),
            }

        revlog = {}
        indexes = {}
        if "revlog" in tables:
            for row in connection.execute(
                    "SELECT id, cid, ease, ivl, lastIvl, factor, time, type "
                    "FROM revlog ORDER BY id"):
                card = connection.execute(
                    "SELECT nid, ord FROM cards WHERE id=?", (row["cid"],)).fetchone()
                if not card:
                    continue
                key = f"{card_keys.get(str(card['nid']), str(card['nid']))}:{card['ord']}"
                index = indexes.get(key, 0)
                indexes[key] = index + 1
                revlog[f"{key}:{index}"] = {
                    "ease": int(row["ease"]),
                    "interval": int(row["ivl"]),
                    "last_interval": int(row["lastIvl"]),
                    "factor": int(row["factor"]),
                    "time": int(row["time"]),
                    "type": int(row["type"]),
                }
        return {
            "version": VERSION,
            "notes": notes,
            "cards": cards,
            "revlog": revlog,
            "note_types": note_types,
            "decks": decks,
            "deck_configs": deck_configs,
            "tags": tag_registry,
            "media": inventory(media_dir) if media_dir else [],
            "media_references": references,
        }
    finally:
        connection.close()


def flatten(value, prefix=""):
    if isinstance(value, dict):
        for key in sorted(value):
            yield from flatten(value[key], f"{prefix}.{key}" if prefix else str(key))
    elif isinstance(value, list):
        for index, item in enumerate(value):
            yield from flatten(item, f"{prefix}.{index}")
    else:
        yield prefix, value


def encode(value):
    if value is MISSING:
        return "<missing>"
    return canonical(value)


def referenced_note_types(left, right):
    names = set()
    for snapshot in (left, right):
        for note in snapshot.get("notes", {}).values():
            if isinstance(note, dict) and note.get("note_type") is not None:
                names.add(note["note_type"])
    return names


def filter_note_types(snapshot, names):
    result = dict(snapshot)
    note_types = result.get("note_types")
    if isinstance(note_types, dict):
        result["note_types"] = {name: value for name, value in note_types.items()
                                if name in names}
    return result


def canonicalize_cloned_note_types(snapshot):
    """Fold a clone-only note type group onto its bare name.

    Anki clones a conflicting stock-named type as Basic+ and points the
    notes at the clone. Ranki merges the incoming type into Basic instead.
    When a side's notes reference exactly one + variant and never the bare
    name, rename that variant to the bare name and drop the bare entry, so
    content still compares exactly under the bare name. Groups whose notes
    reference the bare name or several variants keep their exact names.
    """
    note_types = snapshot.get("note_types")
    notes = snapshot.get("notes")
    if not isinstance(note_types, dict) or not isinstance(notes, dict):
        return snapshot
    referenced = {note.get("note_type") for note in notes.values()
                  if isinstance(note, dict)}
    variants = {}
    for name in note_types:
        if isinstance(name, str):
            base = name.rstrip("+")
            if base and base != name:
                variants.setdefault(base, set()).add(name)
    rewrite = {}
    for base, present in variants.items():
        if base not in note_types or base in referenced:
            continue
        used = {name for name in referenced
                if isinstance(name, str) and name != base
                and name.rstrip("+") == base}
        if len(used) == 1:
            variant = next(iter(used))
            if variant in present:
                rewrite[variant] = base
    if not rewrite:
        return snapshot
    result = dict(snapshot)
    result["notes"] = {
        guid: ({**note, "note_type": rewrite[note["note_type"]]}
               if isinstance(note, dict) and note.get("note_type") in rewrite
               else note)
        for guid, note in notes.items()}
    dropped = set(rewrite.values())
    canonical_types = {}
    for name, entry in note_types.items():
        if name in dropped:
            continue
        canonical = rewrite.get(name, name)
        if canonical != name and isinstance(entry, dict) and "name" in entry:
            entry = {**entry, "name": canonical}
        canonical_types[canonical] = entry
    result["note_types"] = canonical_types
    return result


def diff_snapshots(left, right, label):
    names = referenced_note_types(left, right)
    lfields = dict(flatten(canonicalize_cloned_note_types(
        filter_note_types(left, names))))
    rfields = dict(flatten(canonicalize_cloned_note_types(
        filter_note_types(right, names))))
    findings = []
    for field in sorted(set(lfields) | set(rfields)):
        a, b = lfields.get(field, MISSING), rfields.get(field, MISSING)
        if encode(a) == encode(b):
            continue
        parts = field.split(".")
        findings.append({
            "kind": "state",
            "stage": label,
            "field": field,
            "section": parts[0],
            "key": parts[1] if len(parts) > 1 else "",
            "left": a if a is not MISSING else None,
            "right": b if b is not MISSING else None,
            "note": f"{label}: {field} differs",
        })
    return findings


def ratings_for(seed):
    data = hashlib.sha256(seed.encode("utf-8")).digest()
    return [1 + data[index % len(data)] % 4 for index in range(STEPS)]


def replay_steps(epoch):
    base = datetime.fromtimestamp(epoch, timezone.utc)
    days = [round(index * (DAYS - 1) / (STEPS - 1)) for index in range(STEPS)]
    return [int((base + timedelta(days=day)).timestamp()) for day in days]


def select_key(seed, step, left, right):
    shared = sorted(set(left) & set(right))
    if not shared:
        return None
    return min(shared, key=lambda key: (digest(f"{seed}:{step}:{key}"), key))


def collection_created(path):
    connection = sqlite_connection(path)
    try:
        row = connection.execute("SELECT crt FROM col WHERE id=1").fetchone()
    finally:
        connection.close()
    if not row:
        fail(f"collection has no creation time: {path}")
    return int(row[0])


def align_creation_time(collection, created):
    connection = sqlite3.connect(collection)
    try:
        connection.execute("UPDATE col SET crt = ?1 WHERE id = 1", (created,))
        connection.commit()
    finally:
        connection.close()




def unique_note_type_names(path):
    """Give duplicate note type names in a package copy a name of their own.

    A package can carry two note types under one name. Anki walks them in hash
    order and suffixes the ones it renames, so the same package imports as
    `Basic+` on one run and `Basic_` on the next. Ranki has one answer, so the
    copy both sides read is renamed before either of them imports it.

    A member that is not plain SQLite, like a compressed `collection.anki21b`
    package, is left alone, so duplicates inside one keep Anki's coin flip.
    """
    package = Path(path)
    with zipfile.ZipFile(package) as archive:
        members = archive.infolist()
        renamed = {}
        for item in members:
            if not Path(item.filename).name.startswith("collection."):
                continue
            updated = unique_note_type_names_in(archive.read(item))
            if updated is not None:
                renamed[item.filename] = updated
        if not renamed:
            return
        staging = package.with_name(package.name + ".staging")
        try:
            with zipfile.ZipFile(staging, "w") as output:
                for item in members:
                    if item.filename in renamed:
                        output.writestr(item, renamed[item.filename])
                        continue
                    with archive.open(item) as source, output.open(item, "w") as target:
                        shutil.copyfileobj(source, target)
            staging.replace(package)
        finally:
            staging.unlink(missing_ok=True)


def unique_note_type_names_in(data):
    """Returns collection bytes with duplicate names suffixed, or None."""
    if not data.startswith(b"SQLite format 3"):
        return None
    with tempfile.TemporaryDirectory(prefix="anki-parity-notes-") as root:
        path = Path(root) / "collection.anki2"
        path.write_bytes(data)
        connection = sqlite3.connect(path)
        connection.create_collation("unicase", unicase)
        connection.row_factory = sqlite3.Row
        try:
            if "notetypes" in table_names(connection):
                rows = [(int(row["id"]), ptext(row["name"])) for row in
                        connection.execute("SELECT id, name FROM notetypes "
                                           "ORDER BY id")]
                models = None
            else:
                row = connection.execute(
                    "SELECT models FROM col WHERE id=1").fetchone()
                models = json_blob(row["models"]) if row else {}
                rows = [(int(key), ptext(models[key].get("name")))
                        for key in sorted(models, key=int)
                        if isinstance(models[key], dict)]
            renamed = duplicate_names(rows)
            if not renamed:
                return None
            if models is not None:
                for note_type_id, name in renamed:
                    models[str(note_type_id)]["name"] = name
                connection.execute("UPDATE col SET models = ?1 WHERE id = 1",
                                   (json.dumps(models),))
            else:
                connection.executemany(
                    "UPDATE notetypes SET name = ?2 WHERE id = ?1",
                    renamed)
            connection.commit()
        finally:
            connection.close()
        return path.read_bytes()


def duplicate_names(rows):
    """Returns the new names for the rows whose name is taken already.

    A suffixed name must not land on any other row's name either, including a
    row further down the list, so every original name counts as taken.
    """
    taken = {name.casefold() for _, name in rows}
    kept = set()
    renamed = []
    for note_type_id, name in rows:
        candidate = name.strip() or "Note type"
        if candidate.casefold() in kept:
            unique = f"{candidate} {note_type_id}"
            while unique.casefold() in taken:
                unique = f"{unique}+"
            taken.add(unique.casefold())
            renamed.append((note_type_id, unique))
        else:
            kept.add(candidate.casefold())
    return renamed


def import_pair(work, fixture, helper, python, base_env, plan):
    anki_collection = work / "anki" / "collection.anki2"
    anki_collection.parent.mkdir(parents=True, exist_ok=True)
    anki_call(helper, python, "import", base_env, anki_collection, fixture)
    ranki_data, ranki_config = init_ranki(work / "ranki")
    ranki_env = frozen_env(base_env, plan["epoch"], ranki_config)
    ranki_call(plan["ranki_bin"], ranki_data, ranki_env, "import", fixture)
    # Anki resets the creation time when it imports a package and Ranki keeps
    # the package's. One timeline keeps day numbers comparable.
    align_creation_time(ranki_data / "collection.anki2",
                        collection_created(anki_collection))
    return anki_collection, ranki_data, ranki_config


def ranki_due(binary, data, config, plan, epoch):
    env = frozen_env(plan["_base_env"], epoch, config)
    output = ranki_call(binary, data, env, "due", "--limit", "100000")
    found = {}
    connection = sqlite_connection(data / "collection.anki2")
    try:
        for line in output.splitlines():
            card_id = line.split("\t", 1)[0].strip()
            if not card_id.isdigit():
                continue
            row = connection.execute(
                "SELECT n.guid, c.ord FROM cards c JOIN notes n ON n.id=c.nid "
                "WHERE c.id=?", (int(card_id),)).fetchone()
            if row:
                found[f"{ptext(row['guid'])}:{row['ord']}"] = int(card_id)
    finally:
        connection.close()
    return found


FILTERED_ORDERS = {
    "oldest-reviewed-first": 0,
    "random": 1,
    "intervals-ascending": 2,
    "intervals-descending": 3,
    "lapses": 4,
    "added": 5,
    "due": 6,
    "reverse-added": 7,
}


def filtered_spec(name, search_terms, reschedule=True,
                  preview_again_secs=60, preview_hard_secs=600,
                  preview_good_secs=0):
    return {
        "name": name,
        "search_terms": search_terms,
        "reschedule": bool(reschedule),
        "preview_again_secs": int(preview_again_secs),
        "preview_hard_secs": int(preview_hard_secs),
        "preview_good_secs": int(preview_good_secs),
    }


def filtered_create_command(spec):
    terms = spec["search_terms"]
    first = terms[0]
    command = ["deck-filter", "create", "--name", spec["name"],
               "--search", first["search"],
               "--limit", str(int(first["limit"])),
               "--order", first["order"]]
    if len(terms) > 1:
        second = terms[1]
        command.extend(["--second-search", second["search"],
                        "--second-limit", str(int(second["limit"])),
                        "--second-order", second["order"]])
    if not spec["reschedule"]:
        command.append("--no-reschedule")
    command.extend(["--preview-again", str(spec["preview_again_secs"]),
                    "--preview-hard", str(spec["preview_hard_secs"]),
                    "--preview-good", str(spec["preview_good_secs"])])
    return command


def filtered_create_payload(spec):
    return {
        "name": spec["name"],
        "search_terms": [{"search": term["search"], "limit": int(term["limit"]),
                          "order": FILTERED_ORDERS[term["order"]]}
                         for term in spec["search_terms"]],
        "reschedule": spec["reschedule"],
        "preview_again_secs": spec["preview_again_secs"],
        "preview_hard_secs": spec["preview_hard_secs"],
        "preview_good_secs": spec["preview_good_secs"],
    }


def deck_id_by_name(collection, name):
    connection = sqlite_connection(collection)
    try:
        if "decks" in table_names(connection):
            entries = connection.execute("SELECT id, name FROM decks").fetchall()
        else:
            colrow = connection.execute(
                "SELECT decks FROM col WHERE id=1").fetchone()
            decks = json_blob(colrow[0]) if colrow else {}
            entries = [(entry.get("id", key), entry.get("name", ""))
                       for key, entry in decks.items()]
    finally:
        connection.close()
    wanted = name.casefold()
    for deck_id, stored in entries:
        if ptext(stored).replace("\x1f", "::").casefold() == wanted:
            return int(deck_id)
    fail(f"deck not found: {name}")


def card_id_for(collection, guid, ord_value):
    connection = sqlite_connection(collection)
    try:
        row = connection.execute(
            "SELECT c.id FROM cards c JOIN notes n ON n.id=c.nid "
            "WHERE n.guid=? AND c.ord=?", (guid, int(ord_value))).fetchone()
    finally:
        connection.close()
    if not row:
        fail(f"card not found: {guid}:{ord_value}")
    return int(row[0])


def filtered_scenario(plan, helper, python, anki_collection, ranki_bin,
                      ranki_data, ranki_config, base_env):
    epoch = plan["epoch"]
    ranki_db = ranki_data / "collection.anki2"
    findings = []
    notes = {"decks": {}, "answered": []}

    def env_at(offset):
        return frozen_env(base_env, epoch + offset, ranki_config)

    def checkpoint(label):
        findings.extend(diff_snapshots(
            sqlite_snapshot(anki_collection, anki_collection.parent / "collection.media"),
            sqlite_snapshot(ranki_db, ranki_data / "collection.media"),
            label))

    def anki_deck(name):
        return notes["decks"][name]["anki"]

    def create(spec):
        name = spec["name"]
        anki_call(helper, python, "filtered_create", env_at(0), anki_collection,
                  json.dumps(filtered_create_payload(spec)))
        ranki_call(ranki_bin, ranki_data, env_at(0), *filtered_create_command(spec))
        notes["decks"][name] = {"anki": deck_id_by_name(anki_collection, name),
                                "ranki": deck_id_by_name(ranki_db, name)}

    def empty(name):
        anki_call(helper, python, "filtered_empty", env_at(0), anki_collection,
                  anki_deck(name))
        ranki_call(ranki_bin, ranki_data, env_at(0), "deck-filter", "empty", name)

    def rebuild(name):
        anki_call(helper, python, "filtered_rebuild", env_at(0), anki_collection,
                  anki_deck(name))
        ranki_call(ranki_bin, ranki_data, env_at(0), "deck-filter", "rebuild", name)

    def answer(name, rating, offset):
        env = env_at(offset)
        cards = anki_call(helper, python, "due", env, anki_collection,
                          anki_deck(name))["cards"]
        top = next((item for item in cards if item.get("top")), None)
        record = {"deck": name, "epoch": epoch + offset, "rating": rating,
                  "card": None}
        if top is not None:
            anki_call(helper, python, "answer", env, anki_collection, top["id"],
                      rating, (epoch + offset) * 1000, anki_deck(name))
            ranki_call(ranki_bin, ranki_data, env, "answer",
                       card_id_for(ranki_db, top["guid"], top["ord"]), rating)
            record["card"] = f"{top['guid']}:{top['ord']}"
        notes["answered"].append(record)

    create(filtered_spec("Parity filtered",
                         [{"search": "", "limit": 20, "order": "due"}]))
    checkpoint("filtered build")
    for rating, offset in ((3, 0), (3, 3600), (1, 7200)):
        answer("Parity filtered", rating, offset)
    checkpoint("filtered answers")
    empty("Parity filtered")
    checkpoint("filtered empty")
    rebuild("Parity filtered")
    checkpoint("filtered rebuild")
    empty("Parity filtered")
    checkpoint("filtered handed back")
    create(filtered_spec("Parity preview",
                         [{"search": "", "limit": 10, "order": "added"}],
                         reschedule=False))
    checkpoint("preview build")
    for rating, offset in ((1, 3 * 3600), (4, 4 * 3600)):
        answer("Parity preview", rating, offset)
    checkpoint("preview answers")
    return findings, notes


def run_stage(plan, stage, deck, ranki_bin, work, base_env):
    fixture_source = Path(deck["path"])
    fixture = work / "fixture.apkg"
    shutil.copyfile(fixture_source, fixture)
    unique_note_type_names(fixture)
    helper = work / "anki_helper.py"
    helper.write_text(ANKI_HELPER, encoding="utf-8")
    python = anki_python()
    version = anki_call(helper, python, "version", base_env)["version"]
    notes = {"anki_version": version, "stage": stage, "deck": deck["id"]}
    findings = []
    if numeric_version(version) != numeric_version(plan["anki"]["version"]):
        findings.append({"kind": "manifest", "stage": stage, "field": "anki_version",
                         "note": f"installed Anki {version} != planned {plan['anki']['version']}",
                         "left": version, "right": plan["anki"]["version"]})
    plan = dict(plan, ranki_bin=ranki_bin, _base_env=base_env)
    anki_collection, ranki_data, ranki_config = import_pair(
        work, fixture, helper, python, base_env, plan)

    if stage == "replay":
        seed = plan["seeds"]["replay"]
        ratings = ratings_for(seed)
        steps = replay_steps(plan["epoch"])
        answered = []
        for index, (rating, epoch) in enumerate(zip(ratings, steps)):
            env = frozen_env(base_env, epoch)
            anki_due = anki_call(helper, python, "due", env, anki_collection)["cards"]
            left = {f"{item['guid']}:{item['ord']}": item["id"] for item in anki_due if item.get("top")}
            right = ranki_due(ranki_bin, ranki_data, ranki_config, plan, epoch)
            key = select_key(seed, index, left, right)
            if key is None:
                answered.append({"step": index, "epoch": epoch, "rating": rating,
                                 "card": None})
                continue
            anki_call(helper, python, "answer", env, anki_collection, left[key],
                      rating, epoch * 1000)
            ranki_env = frozen_env(base_env, epoch, ranki_config)
            ranki_call(ranki_bin, ranki_data, ranki_env, "answer", right[key], rating)
            answered.append({"step": index, "epoch": epoch, "rating": rating, "card": key})
        notes.update({"ratings": ratings, "steps": steps, "answered": answered})
        findings.extend(diff_snapshots(
            sqlite_snapshot(anki_collection, anki_collection.parent / "collection.media"),
            sqlite_snapshot(ranki_data / "collection.anki2", ranki_data / "collection.media"),
            "after replay"))
    elif stage == "import":
        findings.extend(diff_snapshots(
            sqlite_snapshot(anki_collection, anki_collection.parent / "collection.media"),
            sqlite_snapshot(ranki_data / "collection.anki2", ranki_data / "collection.media"),
            "after import"))
    elif stage == "filtered":
        stage_findings, stage_notes = filtered_scenario(
            plan, helper, python, anki_collection, ranki_bin, ranki_data,
            ranki_config, base_env)
        findings.extend(stage_findings)
        notes.update(stage_notes)
    elif stage in ("export", "reimport"):
        anki_export = work / "anki.apkg"
        ranki_export = work / "ranki.apkg"
        anki_call(helper, python, "export", base_env, anki_collection, anki_export)
        ranki_call(ranki_bin, ranki_data,
                   frozen_env(base_env, plan["epoch"], ranki_config),
                   "export", ranki_export)
        notes["exports"] = {
            "anki_sha256": sha256_file(anki_export),
            "ranki_sha256": sha256_file(ranki_export),
        }
        if stage == "export":
            imported = {}
            for name, package in (("anki", anki_export), ("ranki", ranki_export)):
                target = work / f"export-{name}"
                target.mkdir(exist_ok=True)
                nested = target / "fixture.apkg"
                shutil.copyfile(package, nested)
                collection = target / "collection.anki2"
                anki_call(helper, python, "import", base_env, collection, nested)
                imported[name] = sqlite_snapshot(
                    collection, collection.parent / "collection.media")
            findings.extend(diff_snapshots(
                imported["anki"], imported["ranki"], "export"))
        else:
            for name, package in (("anki", anki_export), ("ranki", ranki_export)):
                target = work / f"reimport-{name}"
                target.mkdir(exist_ok=True)
                nested = target / "fixture.apkg"
                shutil.copyfile(package, nested)
                a_collection, r_data, r_config = import_pair(
                    target, nested, helper, python, base_env, plan)
                findings.extend(diff_snapshots(
                    sqlite_snapshot(a_collection, a_collection.parent / "collection.media"),
                    sqlite_snapshot(r_data / "collection.anki2", r_data / "collection.media"),
                    f"reimport {name} export"))
    return findings, notes


def command_stage(args):
    plan = read_json(args.plan)
    if plan.get("version") != VERSION:
        fail("unsupported plan version")
    if args.stage not in STAGES:
        fail(f"unknown stage {args.stage}")
    deck = next((item for item in plan["fixtures"]["decks"]
                 if str(item["id"]) == str(args.deck)), None)
    if deck is None:
        fail(f"deck {args.deck} is not in the plan")
    ranki_bin = Path(args.ranki_bin).resolve()
    if not ranki_bin.is_file() or not os.access(ranki_bin, os.X_OK):
        fail(f"ranki binary is not executable: {ranki_bin}")
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix=f"parity-{args.stage}-{args.deck}-",
                                 dir=out.parent.resolve()))
    findings, notes = [], {}
    try:
        base_env = frozen_env(os.environ.copy(), plan["epoch"])
        findings, notes = run_stage(plan, args.stage, deck, ranki_bin, work, base_env)
    except Exception as error:
        findings = [{
            "kind": "harness", "stage": args.stage, "field": "error",
            "note": f"{type(error).__name__}: {error}",
            "left": None, "right": str(error),
        }]
    finally:
        shutil.rmtree(work, ignore_errors=True)
    write_json(out, {
        "version": VERSION,
        "manifest": {
            "plan_id": plan["id"],
            "stage": args.stage,
            "deck": deck["id"],
            "deck_hash": deck["sha256"],
            "seed": plan["seeds"][args.stage],
            "frozen_time": plan["frozen_time"],
            "epoch": plan["epoch"],
            "date": plan["date"],
            "anki_version": plan["anki"]["version"],
            "ranki_sha": plan["ranki"]["sha"],
            "repository": plan.get("repository", ""),
            "ranki_bin": str(ranki_bin),
        },
        "notes": notes,
        "findings": findings,
        "failed": bool(findings),
    })
    return 1 if findings else 0


def signature_for(findings):
    parts = sorted({f"{item.get('kind', '')}|{item.get('field', '')}"
                    for item in findings})
    return "\n".join(parts)


def issue_family(stage, deck_hash, signature):
    return digest(f"{stage}|{deck_hash}|{signature}")


def markdown_table(findings):
    lines = ["| Field | Left | Right | Note |", "| :--- | :--- | :--- | :--- |"]
    for item in findings[:40]:
        cells = [str(item.get(key, "")) for key in ("field", "left", "right", "note")]
        cells = [cell.replace("|", "\\|").replace("\n", " ")[:400] for cell in cells]
        lines.append("| " + " | ".join(cells) + " |")
    if len(findings) > 40:
        lines.append(f"| ... | {len(findings) - 40} more findings | | |")
    return "\n".join(lines)


def repro_lines(plan, stage, deck):
    return [
        "Repro:",
        "```sh",
        f"python3 .tangled/scripts/anki_parity.py plan --date {plan['date']} \\",
        "  --fixtures .tangled/anki-parity/fixtures --out anki-parity/plan/plan.json",
        "python3 .tangled/scripts/anki_parity.py stage \\",
        "  --plan anki-parity/plan/plan.json \\",
        f"  --stage {stage} --deck {deck} \\",
        "  --ranki-bin target/release/ranki --out report.json",
        "```",
    ]


def issue_payload(report, plan, findings, occurrences, repository):
    manifest = report["manifest"]
    signature = signature_for(findings)
    key = issue_family(manifest["stage"], manifest["deck_hash"], signature)
    first = findings[0] if findings else {"field": "unknown", "note": ""}
    marker = f"<!-- {LABEL}:{key} -->"
    body = "\n".join([
        marker,
        f"Anki parity finding for stage `{manifest['stage']}`, deck `{manifest['deck']}`.",
        "",
        f"- Key: `{key}`",
        f"- Seed: `{manifest['seed']}`",
        f"- Frozen time: `{manifest['frozen_time']}`",
        f"- Anki version: `{manifest['anki_version']}`",
        f"- Ranki SHA: `{manifest['ranki_sha']}`",
        f"- Deck hash: `{manifest['deck_hash']}`",
        f"- Occurrences: {occurrences}",
        f"- First differing field: `{first['field']}`",
        f"- Anki value: `{first.get('left')}`",
        f"- Ranki value: `{first.get('right')}`",
        "",
        *repro_lines(plan, manifest["stage"], manifest["deck"]),
        "",
        markdown_table(findings),
        "",
        "This issue is updated while the finding signature persists and closed when "
        "the signature disappears.",
    ])
    return {
        "key": key,
        "state": "open",
        "repository": repository,
        "stage": manifest["stage"],
        "deck": manifest["deck"],
        "deck_hash": manifest["deck_hash"],
        "signature": signature,
        "occurrences": occurrences,
        "title": f"[{LABEL}] {manifest['stage']} deck {manifest['deck']}: {first['field']}",
        "body": body,
    }


def close_payload(previous, repository, plan):
    seed = plan.get("seeds", {}).get(
        previous["stage"], plan["date"].replace("-", "") + "-" + previous["stage"])
    body = "\n".join([
        f"<!-- {LABEL}:{previous['key']} -->",
        f"Anki parity finding for stage `{previous['stage']}`, deck "
        f"`{previous['deck']}` no longer reproduces.",
        "",
        f"- Key: `{previous['key']}`",
        f"- Seed: `{seed}`",
        f"- Frozen time: `{plan['frozen_time']}`",
        f"- Anki version: `{plan['anki']['version']}`",
        f"- Ranki SHA: `{plan['ranki']['sha']}`",
        f"- Deck hash: `{previous.get('deck_hash', '')}`",
        f"- Occurrences: {previous.get('occurrences', 0)}",
        f"- Closed on run: `{plan['date']}`",
        "",
        *repro_lines(plan, previous["stage"], previous["deck"]),
    ])
    return {
        "key": previous["key"],
        "state": "closed",
        "repository": repository,
        "stage": previous["stage"],
        "deck": previous["deck"],
        "deck_hash": previous.get("deck_hash", ""),
        "signature": previous.get("signature", ""),
        "occurrences": previous.get("occurrences", 0),
        "title": previous["title"],
        "body": body,
    }


def command_report(args):
    plan = read_json(args.plan)
    if plan.get("version") != VERSION:
        fail("unsupported plan version")
    reports_dir = Path(args.reports)
    payload_dir = Path(args.issues_dir)
    payload_dir.mkdir(parents=True, exist_ok=True)
    previous_dir = Path(args.previous) if args.previous else payload_dir
    expected = [(shard["stage"], str(shard["deck"])) for shard in plan["shards"]]
    missing, invalid, loaded = [], [], []
    for stage, deck in expected:
        path = reports_dir / f"{stage}-{deck}.json"
        if not path.is_file():
            missing.append(str(path))
            continue
        try:
            report = read_json(path)
            manifest = report["manifest"]
            if (manifest.get("plan_id") != plan["id"]
                    or manifest.get("stage") != stage
                    or manifest.get("deck") != deck
                    or manifest.get("frozen_time") != plan["frozen_time"]
                    or manifest.get("anki_version") != plan["anki"]["version"]
                    or manifest.get("ranki_sha") != plan["ranki"]["sha"]):
                raise ValueError("report manifest does not match the plan")
            expected_hash = next(item["sha256"] for item in plan["fixtures"]["decks"]
                                 if str(item["id"]) == deck)
            if manifest.get("deck_hash") != expected_hash:
                raise ValueError("report deck hash does not match the plan")
        except Exception as error:
            invalid.append(f"{path}: {error}")
            continue
        loaded.append((stage, deck, report))
    complete = not missing and not invalid

    previous = {}
    if previous_dir.is_dir():
        for path in sorted(previous_dir.glob("*.json")):
            try:
                payload = read_json(path)
                if payload.get("key") and payload.get("state") == "open":
                    previous[payload["key"]] = payload
            except Exception:
                continue

    current = {}
    payloads = []
    findings_total = 0
    for stage, deck, report in loaded:
        findings = report.get("findings", [])
        findings_total += len(findings)
        if not findings:
            continue
        payload = issue_payload(report, plan, findings,
                                previous.get(issue_family(
                                    stage, report["manifest"]["deck_hash"],
                                    signature_for(findings)), {}).get("occurrences", 0) + 1,
                                plan.get("repository", ""))
        if payload["key"] in current:
            continue
        current[payload["key"]] = payload
        write_json(payload_dir / f"{payload['key']}.json", payload)
        payloads.append(payload)

    closed = []
    if complete:
        for key, payload in sorted(previous.items()):
            if key not in current:
                record = close_payload(payload, plan.get("repository", ""), plan)
                write_json(payload_dir / f"{key}.json", record)
                closed.append(key)

    failed = sorted({f"{stage}-{deck}" for stage, deck, report in loaded
                     if report.get("failed") or report.get("findings")})
    summary = {
        "version": VERSION,
        "plan_id": plan["id"],
        "date": plan["date"],
        "frozen_time": plan["frozen_time"],
        "seed_base": plan["date"].replace("-", ""),
        "seeds": dict(plan.get("seeds", {})),
        "ranki_sha": plan["ranki"]["sha"],
        "complete": complete,
        "missing": missing,
        "invalid": invalid,
        "reports": len(loaded),
        "expected_reports": len(expected),
        "findings": findings_total,
        "failed_shards": failed,
        "issue_keys": sorted(current),
        "closed_issue_keys": closed,
        "stale_closure_skipped": bool(missing or invalid),
        "failed": bool(missing or invalid or failed or findings_total),
    }
    write_json(args.out, summary)
    lines = [
        f"# Anki parity {plan['date']}",
        "",
        f"Status: {'FAIL' if summary['failed'] else 'PASS'}",
        f"Shards: {len(loaded)}/{len(expected)}",
        f"Findings: {findings_total}",
        "",
    ]
    for stage in STAGES:
        seed = plan.get("seeds", {}).get(stage)
        if seed is not None:
            lines.append(f"- Seed {stage}: `{seed}`")
    lines.append("")
    lines.extend(f"- Missing: `{item}`" for item in missing)
    lines.extend(f"- Invalid: `{item}`" for item in invalid)
    lines.extend(f"- Failed: `{item}`" for item in failed)
    lines.extend(f"- Issue: `{key}`" for key in summary["issue_keys"])
    lines.extend(f"- Closed: `{key}`" for key in closed)
    Path(args.summary_md).parent.mkdir(parents=True, exist_ok=True)
    Path(args.summary_md).write_text("\n".join(lines) + "\n", encoding="utf-8")
    return 1 if summary["failed"] else 0


def validate_payload(payload, label):
    if not isinstance(payload, dict):
        fail(f"{label} must be an object")
    for key in ("key", "state", "title", "body"):
        if not isinstance(payload.get(key), str) or not payload[key]:
            fail(f"{label}.{key} must be a non-empty string")
    if payload["state"] not in ("open", "closed"):
        fail(f"{label}.state must be open or closed")
    marker = f"<!-- {LABEL}:{payload['key']} -->"
    if marker not in payload["body"]:
        fail(f"{label}.body is missing the issue marker")
    return payload


MARKER_RE = re.compile(rf"<!-- {re.escape(LABEL)}:([0-9a-f]+) -->")


def tangled_client():
    import tangled_api

    return tangled_api


def ticket_payload(record):
    value = record.get("value")
    if not isinstance(value, dict) or value.get("targetBranch"):
        return None
    body = ((value.get("body") or {}).get("text") or "")
    marker = MARKER_RE.search(body)
    if not marker:
        return None
    title = ((value.get("title") or {}).get("text") or "")
    stage_match = re.search(
        r"Anki parity finding for stage `([^`]+)`, deck `([^`]+)`", body)
    if stage_match:
        stage, deck = stage_match.group(1), stage_match.group(2)
    else:
        title_match = re.match(
            rf"\[{re.escape(LABEL)}\] (.+) deck ([^:]+): ", title)
        stage, deck = ((title_match.group(1), title_match.group(2))
                       if title_match else ("", ""))
    hash_match = re.search(r"- Deck hash: `([0-9a-f]+)`", body)
    occurrences_match = re.search(r"- Occurrences: (\d+)", body)
    return {
        "key": marker.group(1),
        "state": str(value.get("state") or "open"),
        "title": title,
        "body": body,
        "stage": stage,
        "deck": deck,
        "deck_hash": hash_match.group(1) if hash_match else "",
        "signature": "",
        "occurrences": int(occurrences_match.group(1)) if occurrences_match else 0,
    }


def command_tickets(args):
    records = tangled_client().list_repo_records("org.tangled.track.ticket")
    written = 0
    seen = set()
    for record in records:
        payload = ticket_payload(record)
        if not payload or payload["state"] != "open" or payload["key"] in seen:
            continue
        seen.add(payload["key"])
        write_json(Path(args.out) / f"{payload['key']}.json", payload)
        written += 1
    print(f"exported {written} open parity ticket(s)")
    return 0


def command_issues(args):
    payload_dir = Path(args.payloads)
    if not payload_dir.is_dir():
        fail(f"payload directory not found: {payload_dir}")
    payloads = []
    for path in sorted(payload_dir.glob("*.json")):
        payloads.append(validate_payload(read_json(path), str(path)))
    if not args.apply:
        for payload in payloads:
            print(json.dumps(payload, ensure_ascii=False, sort_keys=True))
        print(f"dry-run: validated {len(payloads)} payload(s), no network calls")
        return 0
    client = tangled_client()
    records = client.list_repo_records("org.tangled.track.ticket")
    existing = {}
    for record in records:
        value = record.get("value") if isinstance(record, dict) else None
        if not isinstance(value, dict) or value.get("targetBranch"):
            continue
        marker = MARKER_RE.search(((value.get("body") or {}).get("text") or ""))
        if marker and marker.group(1) not in existing:
            existing[marker.group(1)] = record
    now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    for payload in payloads:
        key = payload["key"]
        record = existing.get(key)
        value = (record or {}).get("value") or {}
        uri = str((record or {}).get("uri") or "")
        rkey = uri.rsplit("/", 1)[-1] if uri else ""
        ticket = dict(value) if isinstance(value, dict) else {}
        ticket.update({
            "$type": "org.tangled.track.ticket",
            "title": {"$type": "org.tangled.markup.markdown#inline",
                      "text": payload["title"]},
            "body": {"$type": "org.tangled.markup.markdown",
                     "text": payload["body"]},
            "state": payload["state"],
            "createdAt": str(value.get("createdAt") or now),
        })
        if payload["state"] == "open":
            if record and rkey:
                client.put_repo_record("org.tangled.track.ticket", rkey, ticket)
                print(f"updated {key}")
            else:
                created = client.create_repo_record(
                    "org.tangled.track.ticket", ticket)
                print(f"opened {key} as {created.get('uri', '')}")
        elif record and rkey and value.get("state") == "open":
            client.put_repo_record("org.tangled.track.ticket", rkey, ticket)
            print(f"closed {key}")
        else:
            print(f"skip {key}: no open issue")
    print(f"applied {len(payloads)} issue payload(s)")
    return 0


def parse_args(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    plan = commands.add_parser("plan", help="resolve the run plan")
    plan.add_argument("--date", required=True, help="UTC run date, YYYY-MM-DD")
    plan.add_argument("--fixtures", required=True, help="fixture directory")
    plan.add_argument("--out", required=True, help="plan JSON path")
    stage = commands.add_parser("stage", help="run one stage for one deck")
    stage.add_argument("--plan", required=True, help="plan JSON path")
    stage.add_argument("--stage", required=True, choices=STAGES, help="stage name")
    stage.add_argument("--deck", required=True, help="fixture deck id")
    stage.add_argument("--ranki-bin", required=True, help="path to the ranki binary")
    stage.add_argument("--out", required=True, help="report JSON path")
    report = commands.add_parser("report", help="aggregate shard reports")
    report.add_argument("--plan", required=True, help="plan JSON path")
    report.add_argument("--reports", required=True, help="directory of shard reports")
    report.add_argument("--out", required=True, help="summary JSON path")
    report.add_argument("--issues-dir", required=True, help="issue payload directory")
    report.add_argument("--previous", help="directory of previous issue payloads")
    report.add_argument("--summary-md", required=True, help="summary Markdown path")
    tickets = commands.add_parser("tickets", help="export open parity issues from the Tangled tracker")
    tickets.add_argument("--out", required=True, help="payload directory")
    issues = commands.add_parser("issues", help="apply or review issue payloads")
    issues.add_argument("--payloads", required=True, help="issue payload directory")
    mode = issues.add_mutually_exclusive_group(required=True)
    mode.add_argument("--apply", action="store_true", help="apply to the Tangled tracker")
    mode.add_argument("--dry-run", action="store_true", help="validate and print only")
    return parser.parse_args(argv)


def main(argv=None):
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.command == "plan":
        return command_plan(args)
    if args.command == "stage":
        return command_stage(args)
    if args.command == "report":
        return command_report(args)
    if args.command == "tickets":
        return command_tickets(args)
    if args.command == "issues":
        return command_issues(args)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (HarnessError, OSError, ValueError, KeyError, json.JSONDecodeError,
            subprocess.SubprocessError) as error:
        print(f"anki-parity: {error}", file=sys.stderr)
        sys.exit(2)
