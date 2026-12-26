#!/usr/bin/env python3
import argparse
import datetime
import json
import os
import subprocess
import sys
import time
import urllib.parse

PDS = os.environ.get("TANGLED_PDS_URL", "https://pds.dontblameme.dev")
HANDLE = os.environ.get("TANGLED_APP_HANDLE", "bot.dontblameme.dev")
KNOT = os.environ.get("TANGLED_REPO_KNOT") or os.environ.get("TANGLED_KNOT_URL")
if KNOT and not KNOT.startswith("http"):
    KNOT = "https://" + KNOT
REPO_DID = os.environ.get("TANGLED_REPO_REPO_DID")
APP_PASSWORD = os.environ.get("TANGLED_APP_PASSWORD")


def fail(message):
    print(message, file=sys.stderr)
    raise SystemExit(1)


def curl(method, url, data=None, token=None, auth="Bearer", allow_status=False):
    cmd = ["curl", "-sS", "-X", method, "-A", "tangled-ci/1.0"]
    if token:
        cmd += ["-H", f"Authorization: {auth} {token}"]
    if data is not None:
        cmd += ["-H", "Content-Type: application/json", "--data-binary", "@-"]
    status_file = None
    if allow_status:
        status_file = "/proc/self/fd/3"
        cmd += ["-w", "\n%{http_code}"]
    cmd.append(url)
    proc = subprocess.run(cmd, input=json.dumps(data) if data is not None else None,
                          text=True, capture_output=True)
    body = proc.stdout
    if proc.returncode != 0:
        fail(f"curl {method} {url} failed: {proc.stderr.strip()}")
    if allow_status:
        body, _, status = body.rpartition("\n")
        try:
            status = int(status)
        except ValueError:
            fail(f"unexpected curl status for {method} {url}: {status!r}")
        return status, body
    try:
        return json.loads(body) if body else {}
    except json.JSONDecodeError:
        fail(f"invalid JSON from {method} {url}: {body[:300]}")


def login():
    if not APP_PASSWORD:
        fail("TANGLED_APP_PASSWORD is missing")
    result = curl("POST", f"{PDS}/xrpc/com.atproto.server.createSession",
                  {"identifier": HANDLE, "password": APP_PASSWORD})
    return result["accessJwt"], result["did"]


def service_token(access, aud, lxm):
    query = urllib.parse.urlencode({"aud": aud, "lxm": lxm})
    result = curl("GET", f"{PDS}/xrpc/com.atproto.server.getServiceAuth?{query}", token=access)
    return result["token"]


def parse_at_uri(uri):
    if not uri.startswith("at://"):
        fail(f"not an AT URI: {uri}")
    rest = uri[len("at://"):]
    repo, collection, rkey = rest.split("/", 2)
    return repo, collection, rkey


def resolve_ticket(ticket):
    if not ticket:
        ticket = os.environ.get("TANGLED_PR_AT_URI") or os.environ.get("PR_AT_URI")
    if not ticket:
        fail("no ticket specified and TANGLED_PR_AT_URI is unset")
    if not ticket.startswith("at://"):
        if not REPO_DID:
            fail("TANGLED_REPO_REPO_DID is required for a ticket number")
        ticket = f"at://{REPO_DID}/org.tangled.track.ticket/{ticket}"
    return ticket


def get_ticket_record(ticket, access=None):
    uri = resolve_ticket(ticket)
    repo, collection, rkey = parse_at_uri(uri)
    query = urllib.parse.urlencode({"repo": repo, "collection": collection, "rkey": rkey})
    token = service_token(access, repo, "com.atproto.repo.getRecord") if access else None
    result = curl("GET", f"{KNOT}/xrpc/com.atproto.repo.getRecord?{query}", token=token)
    return uri, result["cid"], result["value"]


def list_comments(access, repo_did, ticket_uri, marker, owner_did):
    matches = []
    cursor = None
    list_token = service_token(access, repo_did, "com.atproto.repo.listRecords")
    while True:
        params = {"repo": repo_did, "collection": "org.tangled.feed.comment", "limit": "100"}
        if cursor:
            params["cursor"] = cursor
        result = curl("GET", f"{KNOT}/xrpc/com.atproto.repo.listRecords?{urllib.parse.urlencode(params)}", token=list_token)
        for record in result.get("records", []):
            value = record.get("value", {})
            if value.get("x-tngl-editor") != owner_did:
                continue
            if (value.get("subject") or {}).get("uri") != ticket_uri:
                continue
            text = (value.get("body") or {}).get("text", "")
            if marker and marker not in text:
                continue
            matches.append((record["uri"], record["cid"], value))
        cursor = result.get("cursor")
        if not cursor:
            break
    return matches


def delete_comment(access, owner_did, uri):
    repo, collection, rkey = parse_at_uri(uri)
    token = service_token(access, repo, "com.atproto.repo.deleteRecord")
    curl("POST", f"{KNOT}/xrpc/com.atproto.repo.deleteRecord", {
        "repo": repo,
        "collection": collection,
        "rkey": rkey,
    }, token=token)

def list_repo_records(collection):
    if not REPO_DID or not KNOT:
        fail("TANGLED_REPO_REPO_DID and TANGLED_REPO_KNOT are required")
    records = []
    cursor = None
    while True:
        params = {"repo": REPO_DID, "collection": collection, "limit": "100"}
        if cursor:
            params["cursor"] = cursor
        result = curl("GET", f"{KNOT}/xrpc/com.atproto.repo.listRecords?{urllib.parse.urlencode(params)}")
        records.extend(result.get("records", []))
        cursor = result.get("cursor")
        if not cursor:
            return records


def create_repo_record(collection, record):
    if not REPO_DID or not KNOT:
        fail("TANGLED_REPO_REPO_DID and TANGLED_REPO_KNOT are required")
    access, _ = login()
    token = service_token(access, REPO_DID, "com.atproto.repo.createRecord")
    return curl("POST", f"{KNOT}/xrpc/com.atproto.repo.createRecord", {
        "repo": REPO_DID,
        "collection": collection,
        "record": record,
    }, token=token)


def put_repo_record(collection, rkey, record):
    if not REPO_DID or not KNOT:
        fail("TANGLED_REPO_REPO_DID and TANGLED_REPO_KNOT are required")
    access, _ = login()
    token = service_token(access, REPO_DID, "com.atproto.repo.putRecord")
    payload = {
        "repo": REPO_DID,
        "collection": collection,
        "rkey": rkey,
        "record": record,
    }
    return curl("POST", f"{KNOT}/xrpc/com.atproto.repo.putRecord", payload, token=token)


def delete_repo_records(collection, rkeys):
    if not REPO_DID or not KNOT:
        fail("TANGLED_REPO_REPO_DID and TANGLED_REPO_KNOT are required")
    access, _ = login()
    token = service_token(access, REPO_DID, "com.atproto.repo.deleteRecord")
    for rkey in rkeys:
        curl("POST", f"{KNOT}/xrpc/com.atproto.repo.deleteRecord", {
            "repo": REPO_DID,
            "collection": collection,
            "rkey": rkey,
        }, token=token)
        print(f"deleted {collection}/{rkey}")


def upsert_comment(ticket, body, marker):
    access, owner_did = login()
    repo_did = REPO_DID
    if not repo_did or not KNOT:
        fail("TANGLED_REPO_REPO_DID and TANGLED_REPO_KNOT are required")
    ticket_uri, ticket_cid, _ = get_ticket_record(ticket, access)
    matches = list_comments(access, repo_did, ticket_uri, marker, owner_did)
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    record = {
        "$type": "org.tangled.feed.comment",
        "subject": {"$type": "com.atproto.repo.strongRef", "uri": ticket_uri, "cid": ticket_cid},
        "body": {"$type": "org.tangled.markup.markdown", "text": body.strip()},
        "createdAt": now,
    }
    if matches:
        uri, _, existing = matches[0]
        _, collection, rkey = parse_at_uri(uri)
        if existing.get("createdAt"):
            record["createdAt"] = existing["createdAt"]
        token = service_token(access, repo_did, "com.atproto.repo.putRecord")
        curl("POST", f"{KNOT}/xrpc/com.atproto.repo.putRecord", {
            "repo": repo_did,
            "collection": collection,
            "rkey": rkey,
            "record": record,
        }, token=token)
        print(f"updated comment {uri}")
    else:
        token = service_token(access, repo_did, "com.atproto.repo.createRecord")
        result = curl("POST", f"{KNOT}/xrpc/com.atproto.repo.createRecord", {
            "repo": repo_did,
            "collection": "org.tangled.feed.comment",
            "record": record,
        }, token=token)
        print(f"created comment {result.get('uri')}")


def delete_comments(ticket, marker):
    access, owner_did = login()
    if not REPO_DID or not KNOT:
        fail("TANGLED_REPO_REPO_DID and TANGLED_REPO_KNOT are required")
    ticket_uri, _, _ = get_ticket_record(ticket, access)
    matches = list_comments(access, REPO_DID, ticket_uri, marker, owner_did)
    for uri, _, _ in matches:
        delete_comment(access, owner_did, uri)
        print(f"deleted comment {uri}")
    if not matches:
        print("no matching comment to delete")


def create_issue(args):
    access, owner_did = login()
    if not REPO_DID or not KNOT:
        fail("TANGLED_REPO_REPO_DID and TANGLED_REPO_KNOT are required")
    body = read_body(args)
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    record = {
        "$type": "org.tangled.track.ticket",
        "title": {"$type": "org.tangled.markup.markdown#inline", "text": args.title},
        "body": {"$type": "org.tangled.markup.markdown", "text": body},
        "createdAt": now,
        "state": "open",
    }
    token = service_token(access, REPO_DID, "com.atproto.repo.createRecord")
    result = curl("POST", f"{KNOT}/xrpc/com.atproto.repo.createRecord", {
        "repo": REPO_DID,
        "collection": "org.tangled.track.ticket",
        "record": record,
    }, token=token)
    print(result.get("uri", ""))


def report_issue(args):
    access, owner_did = login()
    if not REPO_DID or not KNOT:
        fail("TANGLED_REPO_REPO_DID and TANGLED_REPO_KNOT are required")
    body = read_body(args)
    marker = "<!-- ranki-performance -->"
    matches = []
    for record in list_repo_records("org.tangled.track.ticket"):
        value = record.get("value") or {}
        if value.get("targetBranch"):
            continue
        text = ((value.get("body") or {}).get("text") or "")
        if marker in text:
            matches.append(record)
    record = next(
        (item for item in matches if (item.get("value") or {}).get("state") == "open"),
        matches[0] if matches else None,
    )
    if record is not None:
        value = record.get("value") or {}
        uri = record.get("uri") or ""
        rkey = uri.rsplit("/", 1)[-1] if uri else ""
        if value.get("state") != "open" and rkey:
            ticket = dict(value)
            ticket["state"] = "open"
            put_repo_record("org.tangled.track.ticket", rkey, ticket)
            print(f"reopened {uri}")
        if uri:
            upsert_comment(uri, body, marker)
            print(f"reported on {uri}")
            return
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    record = {
        "$type": "org.tangled.track.ticket",
        "title": {"$type": "org.tangled.markup.markdown#inline", "text": args.title},
        "body": {"$type": "org.tangled.markup.markdown", "text": body},
        "createdAt": now,
        "state": "open",
    }
    token = service_token(access, REPO_DID, "com.atproto.repo.createRecord")
    result = curl("POST", f"{KNOT}/xrpc/com.atproto.repo.createRecord", {
        "repo": REPO_DID,
        "collection": "org.tangled.track.ticket",
        "record": record,
    }, token=token)
    print(f"created issue {result.get('uri', '')}")


def read_body(args):
    if getattr(args, "body_file", None):
        with open(args.body_file, encoding="utf-8") as stream:
            return stream.read()
    return getattr(args, "body", "") or ""


def spindle_info():
    override = os.environ.get("TANGLED_SPINDLE_URL")
    if override:
        return None, override.rstrip("/")
    if not KNOT or not REPO_DID:
        fail("TANGLED_REPO_KNOT and TANGLED_REPO_REPO_DID are required")
    query = urllib.parse.urlencode({
        "repo": REPO_DID,
        "collection": "org.tangled.repo.manifest",
        "rkey": "self",
    })
    result = curl("GET", f"{KNOT}/xrpc/com.atproto.repo.getRecord?{query}")
    did = (result.get("value") or {}).get("spindle") or ""
    if not did.startswith("did:web:"):
        fail(f"unsupported spindle DID: {did}")
    host = urllib.parse.unquote(did[len("did:web:"):])
    return did, "https://" + host


def trigger_pipeline(args):
    if not REPO_DID:
        fail("TANGLED_REPO_REPO_DID is required")
    if args.revision:
        sha = args.revision
    else:
        proc = subprocess.run(
            ["git", "rev-parse", "HEAD"], text=True, capture_output=True
        )
        if proc.returncode != 0:
            fail(f"cannot resolve HEAD: {proc.stderr.strip()}")
        sha = proc.stdout.strip()
    inputs = []
    for item in args.input:
        key, sep, value = item.partition("=")
        if not sep or not key:
            fail(f"invalid input: {item}")
        inputs.append({"key": key, "value": value})
    event = {
        "$type": "org.tangled.ci.trigger.manual",
        "repo": REPO_DID,
        "commit": sha,
    }
    if args.ref:
        event["ref"] = args.ref
    if args.workflow:
        event["workflows"] = args.workflow
    if inputs:
        event["inputs"] = inputs
    spindle_did, spindle_url = spindle_info()
    access, _ = login()
    token = service_token(access, spindle_did or spindle_url, "org.tangled.event.notifyEvent")
    result = curl(
        "POST",
        f"{spindle_url}/xrpc/org.tangled.event.notifyEvent",
        {"repo": REPO_DID, "event": event},
        token=token,
    )
    pipelines = ((result.get("ci") or {}).get("pipelines") or [])
    if pipelines:
        print(pipelines[0])


def wait_workflow(args):
    if not REPO_DID:
        fail("TANGLED_REPO_REPO_DID is required")
    _, spindle_url = spindle_info()
    terminal = {"success", "failed", "timeout", "cancelled"}
    deadline = time.monotonic() + args.timeout
    last = None
    while True:
        query = urllib.parse.urlencode({"repo": REPO_DID, "pipeline": args.pipeline})
        result = curl("GET", f"{spindle_url}/xrpc/org.tangled.ci.getPipeline?{query}")
        workflow = next(
            (
                item
                for item in result.get("workflows", [])
                if item.get("name") == args.workflow or item.get("id") == args.workflow
            ),
            None,
        )
        status = (workflow or {}).get("status") or "missing"
        if status != last:
            print(f"{args.workflow}: {status}", flush=True)
            last = status
        if status in terminal:
            if status == "success":
                return
            fail(f"workflow {args.workflow} ended with {status}")
        if time.monotonic() >= deadline:
            fail(f"timed out waiting for {args.workflow} in pipeline {args.pipeline}")
        time.sleep(2)


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="cmd", required=True)
    c = sub.add_parser("comment")
    c.add_argument("--ticket", default=None)
    c.add_argument("--body", default="")
    c.add_argument("--body-file")
    c.add_argument("--marker", default="")
    c.add_argument("--delete", action="store_true")
    p = sub.add_parser("pr-context")
    p.add_argument("--ticket", default=None)
    p.add_argument("--body-out")
    p.add_argument("--target-branch-out")
    i = sub.add_parser("issue-create")
    i.add_argument("--title", required=True)
    i.add_argument("--body", default="")
    i.add_argument("--body-file")
    r = sub.add_parser("issue-report")
    r.add_argument("--title", required=True)
    r.add_argument("--body", default="")
    r.add_argument("--body-file")
    t = sub.add_parser("trigger")
    t.add_argument("--revision", default=None)
    t.add_argument("--ref", default="")
    t.add_argument("--workflow", action="append", default=[])
    t.add_argument("--input", action="append", default=[])
    w = sub.add_parser("wait-workflow")
    w.add_argument("--pipeline", required=True)
    w.add_argument("--workflow", required=True)
    w.add_argument("--timeout", type=int, default=780)
    d = sub.add_parser("delete-record")
    d.add_argument("--collection", required=True)
    d.add_argument("--rkey", action="append", required=True)
    args = parser.parse_args()
    if args.cmd == "comment":
        if args.delete:
            delete_comments(args.ticket, args.marker)
        else:
            upsert_comment(args.ticket, read_body(args), args.marker)
    elif args.cmd == "pr-context":
        access = None
        if APP_PASSWORD:
            access, _ = login()
        _, _, value = get_ticket_record(args.ticket, access)
        if args.body_out:
            with open(args.body_out, "w", encoding="utf-8") as stream:
                stream.write(((value.get("body") or {}).get("text") or ""))
        else:
            print(((value.get("body") or {}).get("text") or ""))
        if args.target_branch_out:
            with open(args.target_branch_out, "w", encoding="utf-8") as stream:
                stream.write((value.get("targetBranch") or "") + "\n")
    elif args.cmd == "issue-create":
        create_issue(args)
    elif args.cmd == "issue-report":
        report_issue(args)
    elif args.cmd == "trigger":
        trigger_pipeline(args)
    elif args.cmd == "wait-workflow":
        wait_workflow(args)
    elif args.cmd == "delete-record":
        delete_repo_records(args.collection, args.rkey)

if __name__ == "__main__":
    main()
