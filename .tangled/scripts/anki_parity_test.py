"""Tests for the nightly Anki parity harness.

The harness never needs Anki for these: every test works on the plan, report
and issue payload contracts.
"""

import hashlib
import json
import sqlite3
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

import anki_parity as harness

SHA = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"


def plan_fixture(deck="471314658", date="2026-12-01"):
    return {
        "version": harness.VERSION,
        "id": "plan",
        "date": date,
        "frozen_time": "2026-12-01T12:00:00Z",
        "epoch": 1796126400,
        "seeds": {stage: date.replace("-", "") + "-" + stage
                  for stage in harness.STAGES},
        "anki": {"version": "26.9.4"},
        "ranki": {"sha": "b" * 40},
        "fixtures": {
            "dir": ".",
            "manifest": None,
            "decks": [{"id": deck, "category": "geography", "title": "Deck",
                       "license": "CC0-1.0", "cards": 1, "size": 1,
                       "path": "deck.apkg", "sha256": SHA}],
        },
        "repository": "owner/repo",
        "shards": [{"name": f"{stage}-{deck}", "stage": stage, "deck": deck}
                   for stage in harness.STAGES],
    }


def report_fixture(plan, stage="replay", findings=None):
    deck = plan["fixtures"]["decks"][0]
    return {
        "version": harness.VERSION,
        "manifest": {
            "plan_id": plan["id"],
            "stage": stage,
            "deck": deck["id"],
            "deck_hash": deck["sha256"],
            "seed": plan["seeds"][stage],
            "frozen_time": plan["frozen_time"],
            "epoch": plan["epoch"],
            "date": plan["date"],
            "anki_version": plan["anki"]["version"],
            "ranki_sha": plan["ranki"]["sha"],
            "repository": plan["repository"],
            "ranki_bin": "ranki",
        },
        "notes": {},
        "findings": findings or [],
        "failed": bool(findings),
    }


def finding(field, left=1, right=2):
    return {"kind": "state", "stage": "after replay", "field": field,
            "section": "cards", "key": "key", "left": left, "right": right,
            "note": f"{field} differs"}


def varint(value):
    out = b""
    while True:
        byte = value & 0x7F
        value >>= 7
        out += bytes([byte | (0x80 if value else 0)])
        if not value:
            return out


def proto_varint(number, value):
    return varint(number << 3) + varint(value)


def proto_bytes(number, payload):
    return varint(number << 3 | 2) + varint(len(payload)) + payload


def filtered_kind(reschedule, search_terms, again=0, hard=0, good=0):
    body = proto_varint(1, 1 if reschedule else 0)
    for search, limit, order in search_terms:
        body += proto_bytes(2, proto_bytes(1, search.encode())
                            + proto_varint(2, limit) + proto_varint(3, order))
    body += proto_varint(5, hard) + proto_varint(6, good) + proto_varint(7, again)
    return proto_bytes(2, body)


class HarnessTest(unittest.TestCase):
    def write(self, root, name, value):
        path = Path(root) / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value), encoding="utf-8")
        return path

    def report(self, *arguments):
        return harness.main(["report", *map(str, arguments)])

    def test_fixture_rows_read_the_manifest(self):
        digest = hashlib.sha256(b"package").hexdigest()
        with tempfile.TemporaryDirectory() as root:
            (Path(root) / "decks").mkdir()
            (Path(root) / "decks" / "7.apkg").write_bytes(b"package")
            self.write(root, "decks/7.json",
                       {"id": 7, "category": "geography", "title": "Real deck"})
            self.write(root, "manifest.json",
                       {"schema": 1, "fixtures": [
                           {"id": 7, "file": "7.apkg", "sha256": digest}]})
            decks, manifest = harness.fixture_rows(root)
        self.assertEqual(manifest, str(Path(root).resolve() / "manifest.json"))
        self.assertEqual([deck["id"] for deck in decks], ["7"])
        self.assertEqual(decks[0]["title"], "Real deck")
        self.assertEqual(decks[0]["category"], "geography")
        self.assertEqual(decks[0]["sha256"], digest)

    def test_fixture_rows_reject_a_changed_package(self):
        with tempfile.TemporaryDirectory() as root:
            (Path(root) / "decks").mkdir()
            (Path(root) / "decks" / "7.apkg").write_bytes(b"package")
            self.write(root, "manifest.json", {"fixtures": [
                {"id": 7, "sha256": "0" * 64}]})
            with self.assertRaises(harness.HarnessError):
                harness.fixture_rows(root)

    def test_fixture_rows_fail_on_a_missing_package(self):
        with tempfile.TemporaryDirectory() as root:
            self.write(root, "manifest.json", {"fixtures": [{"id": 9}]})
            with self.assertRaises(harness.HarnessError):
                harness.fixture_rows(root)

    def test_ratings_and_days_are_reproducible(self):
        first = harness.ratings_for("20261201-replay")
        second = harness.ratings_for("20261201-replay")
        self.assertEqual(first, second)
        self.assertEqual(len(first), harness.STEPS)
        self.assertTrue(all(1 <= rating <= 4 for rating in first))
        self.assertNotEqual(first, harness.ratings_for("20261202-replay"))

        steps = harness.replay_steps(1796126400)
        self.assertEqual(steps, sorted(steps))
        self.assertEqual(steps[0], 1796126400)
        self.assertEqual(steps[-1] - steps[0],
                         (harness.DAYS - 1) * 86400)

    def test_payload_carries_the_night_identity(self):
        plan = plan_fixture()
        report = report_fixture(plan, findings=[finding("cards.key.data")])
        payload = harness.issue_payload(report, plan, report["findings"], 3,
                                       plan["repository"])
        harness.validate_payload(payload, "payload")
        body = payload["body"]
        for expected in (plan["seeds"]["replay"], plan["frozen_time"],
                         plan["anki"]["version"], plan["ranki"]["sha"],
                         SHA, "cards.key.data", "- Occurrences: 3"):
            self.assertIn(expected, body)
        self.assertIn(f"<!-- {harness.LABEL}:{payload['key']} -->", body)
        self.assertEqual(payload["title"],
                         f"[{harness.LABEL}] replay deck 471314658: cards.key.data")

    def test_issue_key_survives_a_new_night(self):
        tonight = plan_fixture(date="2026-12-01")
        tomorrow = plan_fixture(date="2026-12-02")
        findings = [finding("cards.key.data")]
        first = harness.issue_payload(
            report_fixture(tonight, findings=findings), tonight, findings, 1, "o/r")
        second = harness.issue_payload(
            report_fixture(tomorrow, findings=findings), tomorrow, findings, 1, "o/r")
        self.assertEqual(first["key"], second["key"])
        self.assertIn(tomorrow["seeds"]["replay"], second["body"])
        self.assertIn(tomorrow["frozen_time"], second["body"])

    def test_validate_payload_rejects_a_missing_marker(self):
        plan = plan_fixture()
        payload = harness.issue_payload(
            report_fixture(plan, findings=[finding("cards.key.data")]),
            plan, [finding("cards.key.data")], 1, plan["repository"])
        payload["body"] = payload["body"].replace(harness.LABEL, "other")
        with self.assertRaises(harness.HarnessError):
            harness.validate_payload(payload, "payload")

    def test_diff_reports_only_changed_leaves(self):
        left = {"cards": {"a:0": {"due": 1, "data": "{}"}},
                "notes": {"a": {"fields": ["x"]}}}
        right = {"cards": {"a:0": {"due": 2, "data": "{}"}},
                 "notes": {"a": {"fields": ["x"]}}}
        findings = harness.diff_snapshots(left, right, "after replay")
        self.assertEqual([item["field"] for item in findings],
                         ["cards.a:0.due"])
        self.assertEqual(findings[0]["left"], 1)
        self.assertEqual(findings[0]["right"], 2)

    def test_filtered_deck_normalizes_its_definition(self):
        kind = filtered_kind(True, [("deck:Default", 20, 6), ("", 5, 5)],
                             again=60, hard=600)
        self.assertEqual(harness.normalize_deck({"kind": kind}, "Parity filtered"), {
            "name": "Parity filtered",
            "kind": "filtered",
            "reschedule": True,
            "search_terms": [{"search": "deck:Default", "limit": 20, "order": 6},
                             {"search": "", "limit": 5, "order": 5}],
            "preview_again_secs": 60,
            "preview_hard_secs": 600,
            "preview_good_secs": 0,
        })

    def test_a_changed_filtered_definition_shows_up_in_a_diff(self):
        left = {"decks": {"Parity filtered": harness.normalize_deck(
            {"kind": filtered_kind(True, [("deck:Default", 20, 6)])},
            "Parity filtered")}}
        right = {"decks": {"Parity filtered": harness.normalize_deck(
            {"kind": filtered_kind(False, [("", 20, 6)])},
            "Parity filtered")}}
        fields = [item["field"]
                  for item in harness.diff_snapshots(left, right, "filtered build")]
        self.assertIn("decks.Parity filtered.reschedule", fields)
        self.assertIn("decks.Parity filtered.search_terms.0.search", fields)

    def test_legacy_filtered_deck_normalizes_the_same_definition(self):
        deck = harness.normalize_deck({
            "id": 7, "name": "Parity filtered", "dyn": 1, "resched": 1,
            "terms": [[20, "deck:Default", 6]],
            "previewAgainSecs": 60, "previewHardSecs": 600,
        }, "Parity filtered")
        self.assertEqual(deck, {
            "name": "Parity filtered",
            "kind": "filtered",
            "reschedule": True,
            "search_terms": [{"search": "deck:Default", "limit": 20, "order": 6}],
            "preview_again_secs": 60,
            "preview_hard_secs": 600,
            "preview_good_secs": 0,
        })

    def test_normal_deck_keeps_its_fields(self):
        kind = proto_bytes(1, proto_varint(2, 1) + proto_bytes(4, b"every card")
                           + proto_varint(6, 30) + proto_varint(7, 25))
        self.assertEqual(harness.normalize_deck({"kind": kind}, "Default"), {
            "name": "Default",
            "kind": "normal",
            "description": "every card",
            "extend_new": 1,
            "extend_review": 0,
            "markdown_description": False,
            "new_limit": 25,
            "review_limit": 30,
            "desired_retention": None,
        })
        self.assertEqual(harness.normalize_deck({
            "id": 1, "name": "Default", "desc": "every card", "extendNew": 1,
            "newLimit": 25, "reviewLimit": 30,
        }, "Default"), harness.normalize_deck({"kind": kind}, "Default"))

    def test_filtered_stage_builds_the_same_deck_on_both_sides(self):
        self.assertEqual(harness.STAGES[-1], "filtered")
        spec = harness.filtered_spec(
            "Parity preview", [{"search": "", "limit": 10, "order": "added"}],
            reschedule=False)
        self.assertEqual(harness.filtered_create_command(spec), [
            "deck-filter", "create", "--name", "Parity preview", "--search", "",
            "--limit", "10", "--order", "added", "--no-reschedule",
            "--preview-again", "60", "--preview-hard", "600",
            "--preview-good", "0"])
        self.assertEqual(harness.filtered_create_payload(spec), {
            "name": "Parity preview",
            "search_terms": [{"search": "", "limit": 10, "order": 5}],
            "reschedule": False,
            "preview_again_secs": 60,
            "preview_hard_secs": 600,
            "preview_good_secs": 0,
        })
        timed = harness.filtered_spec(
            "Parity filtered", [{"search": "is:due", "limit": 20, "order": "due"}],
            preview_again_secs=120, preview_good_secs=30)
        self.assertEqual(harness.filtered_create_command(timed)[-6:], [
            "--preview-again", "120", "--preview-hard", "600",
            "--preview-good", "30"])
        self.assertEqual(harness.filtered_create_payload(timed)["search_terms"],
                         [{"search": "is:due", "limit": 20, "order": 6}])

    def test_plan_adds_a_filtered_shard_per_deck(self):
        plan = plan_fixture()
        self.assertEqual([(shard["stage"], shard["deck"]) for shard in plan["shards"]],
                         [(stage, "471314658") for stage in harness.STAGES])
        self.assertIn("filtered", plan["seeds"])

    def test_report_reopens_and_closes_one_issue(self):
        plan = plan_fixture()
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            self.write(root, "plan.json", plan)
            findings = [finding("cards.key.data"), finding("cards.key.factor")]
            for night in ("one", "two"):
                for stage in harness.STAGES:
                    reports = findings if stage == "replay" else []
                    self.write(root, f"{night}/reports/{stage}-471314658.json",
                               report_fixture(plan, stage, reports))
            first = self.report(
                "--plan", root / "plan.json", "--reports", root / "one/reports",
                "--out", root / "one/summary.json", "--issues-dir",
                root / "one/issues", "--summary-md", root / "one/summary.md")
            self.assertEqual(first, 1)
            key = harness.issue_family(
                "replay", SHA,
                harness.signature_for([finding("cards.key.data"),
                                       finding("cards.key.factor")]))
            opened = json.loads((root / "one/issues" / f"{key}.json").read_text())
            self.assertEqual((opened["state"], opened["occurrences"]), ("open", 1))

            self.report(
                "--plan", root / "plan.json", "--reports", root / "two/reports",
                "--out", root / "two/summary.json", "--issues-dir",
                root / "two/issues", "--previous", root / "one/issues",
                "--summary-md", root / "two/summary.md")
            again = json.loads((root / "two/issues" / f"{key}.json").read_text())
            self.assertEqual((again["state"], again["occurrences"]), ("open", 2))

            for stage in harness.STAGES:
                self.write(root, f"three/reports/{stage}-471314658.json",
                           report_fixture(plan, stage))
            clean = self.report(
                "--plan", root / "plan.json", "--reports", root / "three/reports",
                "--out", root / "three/summary.json", "--issues-dir",
                root / "three/issues", "--previous", root / "two/issues",
                "--summary-md", root / "three/summary.md")
            self.assertEqual(clean, 0)
            closed = json.loads((root / "three/issues" / f"{key}.json").read_text())
            self.assertEqual(closed["state"], "closed")
            summary = json.loads((root / "three/summary.json").read_text())
            self.assertEqual(summary["closed_issue_keys"], [key])
            self.assertFalse(summary["failed"])

    def test_report_keeps_issues_open_when_a_shard_is_missing(self):
        plan = plan_fixture()
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            self.write(root, "plan.json", plan)
            findings = [finding("cards.key.data")]
            self.write(root, "one/reports/replay-471314658.json",
                       report_fixture(plan, "replay", findings))
            self.report(
                "--plan", root / "plan.json", "--reports", root / "one/reports",
                "--out", root / "one/summary.json", "--issues-dir",
                root / "one/issues", "--summary-md", root / "one/summary.md")
            empty = self.report(
                "--plan", root / "plan.json", "--reports", root / "missing",
                "--out", root / "two/summary.json", "--issues-dir",
                root / "two/issues", "--previous", root / "one/issues",
                "--summary-md", root / "two/summary.md")
            self.assertEqual(empty, 1)
            summary = json.loads((root / "two/summary.json").read_text())
            self.assertFalse(summary["complete"])
            self.assertTrue(summary["stale_closure_skipped"])
            self.assertEqual(summary["closed_issue_keys"], [])
            self.assertEqual(list((root / "two/issues").glob("*.json")), [])

    def test_report_rejects_a_report_from_another_plan(self):
        plan = plan_fixture()
        stale = report_fixture(plan, "replay", [finding("cards.key.data")])
        stale["manifest"]["frozen_time"] = "2026-11-30T12:00:00Z"
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            self.write(root, "plan.json", plan)
            self.write(root, "reports/replay-471314658.json", stale)
            status = self.report(
                "--plan", root / "plan.json", "--reports", root / "reports",
                "--out", root / "summary.json", "--issues-dir", root / "issues",
                "--summary-md", root / "summary.md")
            summary = json.loads((root / "summary.json").read_text())
        self.assertEqual(status, 1)
        self.assertEqual(len(summary["invalid"]), 1)
        self.assertEqual(len(summary["missing"]), len(harness.STAGES) - 1)
        self.assertEqual(summary["reports"], 0)


def ranki_shaped_collection(path):
    """A collection shaped like Ranki's: decks in col JSON, no decks table."""
    connection = sqlite3.connect(path)
    connection.execute(
        "CREATE TABLE col (id integer primary key, crt integer, mod integer, "
        "scm integer, ver integer, dty integer, usn integer, ls integer, "
        "conf text, models text, decks text, dconf text, tags text)")
    decks = {"1": {"id": 1, "name": "Default"},
             "42": {"id": 42, "name": "Home"}}
    connection.execute(
        "INSERT INTO col (id, conf, models, decks, dconf, tags) "
        "VALUES (1, '{}', '{}', ?, '{}', '{}')", (json.dumps(decks),))
    connection.execute(
        "CREATE TABLE notes (id integer primary key, guid text, mid integer, "
        "mod integer, usn integer, tags text, flds text, sfld text, "
        "csum integer, flags integer, data text)")
    connection.execute(
        "INSERT INTO notes VALUES (1, 'guid-one', 1, 0, 0, '', 'front\x1fback', "
        "'front', 1, 0, '')")
    connection.execute(
        "CREATE TABLE cards (id integer primary key, nid integer, did integer, "
        "ord integer, mod integer, usn integer, type integer, queue integer, "
        "due integer, ivl integer, factor integer, reps integer, lapses integer, "
        "left integer, odue integer, odid integer, flags integer, data text)")
    connection.execute(
        "INSERT INTO cards VALUES (10, 1, 42, 0, 0, 0, 2, 2, 5, 3, 2500, 1, 0, 0, 0, 42, 0, '')")
    connection.commit()
    connection.close()
    return path


def schema18_collection(path):
    """A collection with the normalized notetypes, fields and templates."""
    connection = sqlite3.connect(path)
    connection.execute(
        "CREATE TABLE col (id integer primary key, crt integer, mod integer, "
        "scm integer, ver integer, dty integer, usn integer, ls integer, "
        "conf text, models text, decks text, dconf text, tags text)")
    connection.execute(
        "INSERT INTO col (id, conf, models, decks, dconf, tags) "
        "VALUES (1, '{}', '{}', '{}', '{}', '{}')")
    connection.execute(
        "CREATE TABLE notetypes (id integer primary key, name text, config blob)")
    connection.execute(
        "INSERT INTO notetypes VALUES (1, 'Basic', x'')")
    connection.execute(
        "INSERT INTO notetypes VALUES (1437702140123, 'Basic+', x'')")
    connection.execute(
        "CREATE TABLE fields (ntid integer, ord integer, name text, config blob)")
    connection.execute("INSERT INTO fields VALUES (1, 0, 'Front', x'')")
    connection.execute("INSERT INTO fields VALUES (1, 1, 'Back', x'')")
    connection.execute(
        "CREATE TABLE templates (ntid integer, ord integer, name text, config blob)")
    connection.execute("INSERT INTO templates VALUES (1, 0, 'Card 1', x'')")
    connection.execute(
        "CREATE TABLE notes (id integer primary key, guid text, mid integer, "
        "mod integer, usn integer, tags text, flds text, sfld text, "
        "csum integer, flags integer, data text)")
    connection.execute(
        "CREATE TABLE cards (id integer primary key, nid integer, did integer, "
        "ord integer, mod integer, usn integer, type integer, queue integer, "
        "due integer, ivl integer, factor integer, reps integer, lapses integer, "
        "left integer, odue integer, odid integer, flags integer, data text)")
    connection.commit()
    connection.close()
    return path


class LegacyFieldTest(unittest.TestCase):
    def test_a_legacy_field_reads_anki_camel_case_keys(self):
        legacy = harness.norm_field({
            "ord": 0,
            "name": "Front",
            "config": {},
            "plainText": True,
            "excludeFromSearch": True,
            "preventDeletion": True,
        })
        self.assertTrue(legacy["plain_text"])
        self.assertTrue(legacy["exclude_from_search"])
        self.assertTrue(legacy["prevent_deletion"])

    def test_a_legacy_field_defaults_to_false(self):
        legacy = harness.norm_field({"ord": 0, "name": "Front", "config": {}})
        self.assertFalse(legacy["plain_text"])
        self.assertFalse(legacy["exclude_from_search"])
        self.assertFalse(legacy["prevent_deletion"])


class CollectionShapeTest(unittest.TestCase):
    def test_deck_lookup_reads_the_collection_json(self):
        with tempfile.TemporaryDirectory() as root:
            path = ranki_shaped_collection(Path(root) / "collection.anki2")
            self.assertEqual(harness.deck_id_by_name(path, "Home"), 42)

    def test_a_filtered_card_reports_its_home_deck_by_name(self):
        with tempfile.TemporaryDirectory() as root:
            path = ranki_shaped_collection(Path(root) / "collection.anki2")
            snapshot = harness.sqlite_snapshot(path)
        card = snapshot["cards"]["guid-one:0"]
        self.assertEqual(card["deck"], "Home")
        self.assertEqual(card["odid"], "Home")

    def test_note_types_differing_by_a_plus_stay_separate(self):
        with tempfile.TemporaryDirectory() as root:
            path = schema18_collection(Path(root) / "collection.anki2")
            snapshot = harness.sqlite_snapshot(path)
        self.assertEqual(sorted(snapshot["note_types"]), ["Basic", "Basic+"])

def legacy_package(path, models):
    """A package holding a schema 11 collection with the given models."""
    collection = path.parent / "legacy.anki2"
    connection = sqlite3.connect(collection)
    connection.execute(
        "CREATE TABLE col (id integer primary key, conf text, models text, "
        "decks text, dconf text, tags text)")
    connection.execute(
        "INSERT INTO col (id, conf, models, decks, dconf, tags) "
        "VALUES (1, '{}', ?, '{}', '{}', '{}')", (json.dumps(models),))
    connection.commit()
    connection.close()
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("collection.anki2", collection.read_bytes())
        archive.writestr("0", b"media")
    return path


def modern_package(path, names):
    """A package holding a collection with the normalized notetype table."""
    collection = path.parent / "modern.anki2"
    connection = sqlite3.connect(collection)
    connection.execute(
        "CREATE TABLE notetypes (id integer primary key, name text, config blob)")
    connection.executemany(
        "INSERT INTO notetypes (id, name, config) VALUES (?, ?, x'')",
        [(index, name) for index, name in enumerate(names, start=1)])
    connection.commit()
    connection.close()
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("collection.anki21", collection.read_bytes())
    return path


def packaged_models(package):
    """The legacy model names of a package, keyed by model id."""
    (models,) = packaged_query(package, "collection.anki2",
                               "SELECT models FROM col WHERE id=1")[0]
    return {key: entry.get("name") for key, entry in json.loads(models).items()}


def packaged_note_types(package):
    """The normalized note type names of a package, in id order."""
    return [name for (name,) in packaged_query(
        package, "collection.anki21",
        "SELECT name FROM notetypes ORDER BY id")]


def packaged_query(package, member, statement):
    with zipfile.ZipFile(package) as archive:
        data = archive.read(member)
    with tempfile.TemporaryDirectory() as root:
        collection = Path(root) / "collection.anki2"
        collection.write_bytes(data)
        connection = sqlite3.connect(collection)
        try:
            return connection.execute(statement).fetchall()
        finally:
            connection.close()


class DuplicateNoteTypeTest(unittest.TestCase):
    def test_a_legacy_package_renames_the_later_duplicate(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            package = legacy_package(root / "deck.apkg", {
                "1437702140123": {"id": 1437702140123, "name": "Basic"},
                "1342703682212": {"id": 1342703682212, "name": "Basic"},
                "1": {"id": 1, "name": "Cloze"},
            })
            harness.unique_note_type_names(package)
            names = packaged_models(package)
            self.assertEqual(names["1"], "Cloze")
            self.assertEqual(names["1342703682212"], "Basic")
            self.assertEqual(names["1437702140123"], "Basic 1437702140123")
            with zipfile.ZipFile(package) as archive:
                self.assertEqual(archive.read("0"), b"media")

    def test_a_modern_package_renames_the_later_duplicate(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            package = modern_package(root / "deck.apkg", ["Basic", "Basic"])
            harness.unique_note_type_names(package)
            self.assertEqual(packaged_note_types(package),
                             ["Basic", "Basic 2"])

    def test_unique_names_leave_the_package_alone(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            package = legacy_package(root / "deck.apkg", {
                "1": {"id": 1, "name": "Basic"},
            })
            before = harness.sha256_file(package)
            harness.unique_note_type_names(package)
            self.assertEqual(harness.sha256_file(package), before)

    def test_a_suffixed_name_avoids_a_later_row(self):
        rows = [(1, "Basic"), (2, "Basic"), (3, "Basic 2")]
        self.assertEqual(harness.duplicate_names(rows), [(2, "Basic 2+")])


class FilteredOrderTest(unittest.TestCase):
    def test_the_first_deck_hands_its_cards_back_before_the_preview_builds(self):
        ranki_calls = []

        def anki_call(_helper, _python, command, _env, *_arguments):
            if command == "filtered_create":
                return {"id": 1, "name": "Parity"}
            if command == "due":
                return {"cards": []}
            return {"ok": True}

        def ranki_call(_binary, _data, _env, *arguments):
            ranki_calls.append(arguments)
            return ""

        with mock.patch.multiple(
                harness,
                anki_call=anki_call,
                ranki_call=ranki_call,
                frozen_env=lambda env, _epoch, _config=None: env,
                deck_id_by_name=lambda _collection, _name: 1,
                sqlite_snapshot=lambda _path, _media=None: {}):
            harness.filtered_scenario(
                plan_fixture(), Path("helper.py"), "python", Path("anki"),
                Path("ranki"), Path("data"), Path("config"), {})

        rebuilt = [index for index, arguments in enumerate(ranki_calls)
                   if arguments[:3] == ("deck-filter", "rebuild",
                                        "Parity filtered")]
        handed_back = [index for index, arguments in enumerate(ranki_calls)
                       if arguments[:3] == ("deck-filter", "empty",
                                            "Parity filtered")]
        previews = [index for index, arguments in enumerate(ranki_calls)
                    if arguments[:2] == ("deck-filter", "create")
                    and "Parity preview" in arguments]
        self.assertEqual(len(previews), 1)
        self.assertTrue(handed_back)
        self.assertLess(rebuilt[-1], handed_back[-1])
        self.assertLess(handed_back[-1], previews[0])



def unicase_deck_collection(path):
    """A collection whose decks table carries Anki's collation and index."""
    connection = sqlite3.connect(path)
    connection.create_collation(
        "unicase",
        lambda a, b: (a.casefold() > b.casefold())
        - (a.casefold() < b.casefold()))
    connection.execute(
        "CREATE TABLE decks (id integer primary key, "
        "name text NOT NULL COLLATE unicase)")
    connection.execute("CREATE UNIQUE INDEX idx_decks_name ON decks (name)")
    connection.executemany(
        "INSERT INTO decks (id, name) VALUES (?, ?)",
        [(1, "Default"), (2, "Zebra"), (3, "apple"), (4, "Parity filtered")])
    connection.commit()
    connection.close()
    return path


class UnicaseIndexTest(unittest.TestCase):
    def test_deck_lookup_reads_a_unicase_indexed_deck(self):
        with tempfile.TemporaryDirectory() as root:
            path = unicase_deck_collection(Path(root) / "collection.anki2")
            self.assertEqual(harness.deck_id_by_name(path, "apple"), 3)
            self.assertEqual(harness.deck_id_by_name(path, "Default"), 1)

    def test_deck_lookup_ignores_case(self):
        with tempfile.TemporaryDirectory() as root:
            path = unicase_deck_collection(Path(root) / "collection.anki2")
            self.assertEqual(harness.deck_id_by_name(path, "APPLE"), 3)

    def test_a_seek_on_a_unicase_index_finds_the_row(self):
        with tempfile.TemporaryDirectory() as root:
            path = unicase_deck_collection(Path(root) / "collection.anki2")
            connection = harness.sqlite_connection(path)
            try:
                for probe in ("apple", "APPLE", "Default"):
                    row = connection.execute(
                        "SELECT id FROM decks WHERE name = ?", (probe,)
                    ).fetchone()
                    self.assertIsNotNone(row, f"the seek missed {probe}")
            finally:
                connection.close()


def note_type_entry(name, css="", latex_pre="", templates=None):
    return {
        "name": name,
        "css": css,
        "latex_pre": latex_pre,
        "templates": templates if templates is not None else [],
    }


def cloned_snapshot(note_types, references):
    return {
        "notes": {guid: {"note_type": name}
                  for guid, name in references.items()},
        "note_types": note_types,
    }


class ClonedNoteTypeTest(unittest.TestCase):
    def test_a_merged_clone_matches_the_bare_type(self):
        templates = [{"qfmt": "{{Front}}", "afmt": "{{Back}}"}]
        anki = cloned_snapshot({
            "Basic": note_type_entry(
                "Basic", css="builtin", latex_pre="builtin",
                templates=[{"qfmt": "builtin"}]),
            "Basic+": note_type_entry(
                "Basic+", css="incoming", latex_pre="incoming",
                templates=templates),
        }, {"guid-one": "Basic+"})
        ranki = cloned_snapshot({
            "Basic": note_type_entry(
                "Basic", css="incoming", latex_pre="incoming",
                templates=templates),
        }, {"guid-one": "Basic"})
        self.assertEqual(
            harness.diff_snapshots(anki, ranki, "after import"), [])
        self.assertEqual(anki["notes"]["guid-one"]["note_type"], "Basic+")
        self.assertEqual(sorted(anki["note_types"]), ["Basic", "Basic+"])

    def test_a_merged_clone_still_reports_a_css_difference(self):
        templates = [{"qfmt": "{{Front}}", "afmt": "{{Back}}"}]
        anki = cloned_snapshot({
            "Basic": note_type_entry("Basic", css="builtin"),
            "Basic+": note_type_entry(
                "Basic+", css="incoming", latex_pre="incoming",
                templates=templates),
        }, {"guid-one": "Basic+"})
        ranki = cloned_snapshot({
            "Basic": note_type_entry(
                "Basic", css="changed", latex_pre="incoming",
                templates=templates),
        }, {"guid-one": "Basic"})
        findings = harness.diff_snapshots(anki, ranki, "after import")
        self.assertEqual([item["field"] for item in findings],
                         ["note_types.Basic.css"])
        self.assertEqual(findings[0]["left"], "incoming")
        self.assertEqual(findings[0]["right"], "changed")
        self.assertFalse(any(item["field"].endswith(".note_type")
                             for item in findings))

    def test_a_group_with_both_names_referenced_keeps_exact_names(self):
        def side(clone_css):
            return cloned_snapshot({
                "Basic": note_type_entry("Basic", css="builtin"),
                "Basic+": note_type_entry("Basic+", css=clone_css),
            }, {"guid-one": "Basic", "guid-two": "Basic+"})

        findings = harness.diff_snapshots(
            side("incoming"), side("changed"), "after import")
        self.assertEqual([item["field"] for item in findings],
                         ["note_types.Basic+.css"])

    def test_both_sides_cloning_compare_exactly(self):
        def side(css):
            return cloned_snapshot(
                {"Basic+": note_type_entry("Basic+", css=css)},
                {"guid-one": "Basic+"})

        self.assertEqual(harness.diff_snapshots(
            side("incoming"), side("incoming"), "after import"), [])
        findings = harness.diff_snapshots(
            side("incoming"), side("changed"), "after import")
        self.assertEqual([item["field"] for item in findings],
                         ["note_types.Basic+.css"])

    def test_a_double_plus_clone_canonicalizes(self):
        templates = [{"qfmt": "{{Front}}", "afmt": "{{Back}}"}]
        anki = cloned_snapshot({
            "Basic": note_type_entry("Basic", css="builtin"),
            "Basic++": note_type_entry(
                "Basic++", css="incoming", latex_pre="incoming",
                templates=templates),
        }, {"guid-one": "Basic++"})
        ranki = cloned_snapshot({
            "Basic": note_type_entry(
                "Basic", css="incoming", latex_pre="incoming",
                templates=templates),
        }, {"guid-one": "Basic"})
        self.assertEqual(
            harness.diff_snapshots(anki, ranki, "after import"), [])

    def test_multiple_referenced_variants_keep_exact_names(self):
        def side(double_css):
            return cloned_snapshot({
                "Basic": note_type_entry("Basic", css="builtin"),
                "Basic+": note_type_entry("Basic+", css="incoming"),
                "Basic++": note_type_entry("Basic++", css=double_css),
            }, {"guid-one": "Basic+", "guid-two": "Basic++"})

        findings = harness.diff_snapshots(
            side("incoming"), side("changed"), "after import")
        self.assertEqual([item["field"] for item in findings],
                         ["note_types.Basic++.css"])


class TangledIssueTest(unittest.TestCase):
    def ticket(self, key="abc123", state="open", target_branch=None):
        value = {
            "$type": "org.tangled.track.ticket",
            "state": state,
            "title": {"text": "[ranki-anki-parity] replay deck 7: cards.count"},
            "body": {"text": "\n".join([
                f"<!-- ranki-anki-parity:{key} -->",
                "Anki parity finding for stage `replay`, deck `7`.",
                "",
                f"- Deck hash: `{SHA}`",
                "- Occurrences: 2",
            ])},
        }
        if target_branch is not None:
            value["targetBranch"] = target_branch
        return {"uri": f"at://did:plc:repo/org.tangled.track.ticket/{key}",
                "cid": "bafyreicid", "value": value}

    def test_ticket_payload_reads_an_open_issue(self):
        payload = harness.ticket_payload(self.ticket())
        self.assertEqual(payload["key"], "abc123")
        self.assertEqual(payload["stage"], "replay")
        self.assertEqual(payload["deck"], "7")
        self.assertEqual(payload["deck_hash"], SHA)
        self.assertEqual(payload["occurrences"], 2)

    def test_ticket_payload_skips_pull_requests_and_other_tickets(self):
        self.assertIsNone(harness.ticket_payload(
            self.ticket(target_branch="main")))
        other = self.ticket()
        other["value"]["body"]["text"] = "no parity marker"
        self.assertIsNone(harness.ticket_payload(other))

    def test_tickets_exports_open_issues(self):
        client = mock.Mock()
        client.list_repo_records.return_value = [
            self.ticket(key="abc123"),
            self.ticket(key="def456", state="closed"),
            self.ticket(key="aaa999", target_branch="main"),
        ]
        with tempfile.TemporaryDirectory() as root:
            with mock.patch.object(harness, "tangled_client", return_value=client):
                self.assertEqual(harness.main(["tickets", "--out", root]), 0)
            files = sorted(path.name for path in Path(root).glob("*.json"))
            self.assertEqual(files, ["abc123.json"])

    def test_issues_apply_creates_and_closes_tickets(self):
        client = mock.Mock()
        existing = self.ticket(key="dead01")
        existing["value"]["tangledLabels"] = {"tag": {"$type": "org.tangled.label.definition"}}
        existing["value"]["x-tngl-editor"] = "did:plc:editor"
        client.list_repo_records.return_value = [existing]
        client.create_repo_record.return_value = {"uri": "at://new"}
        with tempfile.TemporaryDirectory() as root:
            payloads = Path(root) / "payloads"
            payloads.mkdir()
            for key, state in (("beef02", "open"), ("dead01", "closed")):
                body = f"<!-- ranki-anki-parity:{key} -->\nbody"
                (payloads / f"{key}.json").write_text(json.dumps({
                    "key": key, "state": state, "title": f"title {key}",
                    "body": body,
                }), encoding="utf-8")
            with mock.patch.object(harness, "tangled_client", return_value=client):
                self.assertEqual(harness.main(
                    ["issues", "--payloads", str(payloads), "--apply"]), 0)
        created = client.create_repo_record.call_args.args[1]
        self.assertEqual(created["state"], "open")
        client.put_repo_record.assert_called_once()
        rkey, record = client.put_repo_record.call_args.args[1:3]
        self.assertEqual(rkey, "dead01")
        self.assertEqual(record["state"], "closed")
        self.assertTrue(record["createdAt"])
        self.assertEqual(record["tangledLabels"], existing["value"]["tangledLabels"])
        self.assertEqual(record["x-tngl-editor"], "did:plc:editor")


if __name__ == "__main__":
    unittest.main()
