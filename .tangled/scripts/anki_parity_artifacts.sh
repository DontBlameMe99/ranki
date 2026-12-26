#!/usr/bin/env bash
# Shared helpers for the nightly Anki parity workflows.

artifact_records_tsv() {
  : "${TANGLED_REPO_REPO_DID:?TANGLED_REPO_REPO_DID is missing}"
  : "${TANGLED_REPO_KNOT:?TANGLED_REPO_KNOT is missing}"
  local xrpc cursor page
  local -a args
  xrpc="https://$TANGLED_REPO_KNOT/xrpc"
  cursor=""
  while :; do
    args=(-fsS --http1.1 --retry 5 --retry-delay 3 --retry-connrefused --retry-all-errors -G
      --data-urlencode "repo=$TANGLED_REPO_REPO_DID"
      --data-urlencode "collection=org.tangled.repo.artifact"
      --data-urlencode "limit=100")
    if [ -n "$cursor" ]; then
      args+=(--data-urlencode "cursor=$cursor")
    fi
    page="$(curl "${args[@]}" "$xrpc/com.atproto.repo.listRecords")"
    printf '%s' "$page" | jq -r '.records[]? | [.value.name, .value.artifact.ref["$link"], (.value.createdAt // ""), (.uri | split("/") | last), (.value.subject.oid // "")] | @tsv'
    cursor="$(printf '%s' "$page" | jq -r '.cursor // empty')"
    [ -n "$cursor" ] || break
  done
}

artifact_cid_from_tsv() {
  local tsv="$1" name="$2" oid="$3"
  awk -F '\t' -v name="$name" -v oid="$oid" \
    '$1 == name && $5 == oid { print $2; exit }' "$tsv"
}

artifact_download() {
  local cid="$1" out="$2" xrpc
  : "${TANGLED_REPO_REPO_DID:?TANGLED_REPO_REPO_DID is missing}"
  : "${TANGLED_REPO_KNOT:?TANGLED_REPO_KNOT is missing}"
  xrpc="https://$TANGLED_REPO_KNOT/xrpc"
  mkdir -p "$(dirname "$out")"
  curl -fsS --http1.1 --retry 5 --retry-delay 3 --retry-connrefused --retry-all-errors \
    "$xrpc/com.atproto.sync.getBlob?did=$TANGLED_REPO_REPO_DID&cid=$cid" -o "$out"
}

artifact_fetch() {
  local name="$1" oid="$2" out="$3" cid
  cid="$(artifact_records_tsv | awk -F '\t' -v name="$name" -v oid="$oid" \
    '$1 == name && $5 == oid { print $2; exit }')"
  [ -n "$cid" ] || { echo "artifact not found: $name for $oid" >&2; return 1; }
  artifact_download "$cid" "$out"
}

parity_fetch_fixtures() {
  local probe ref url
  probe=.tangled/anki-parity/fixtures/decks/1911754661.apkg
  if [ -s "$probe" ] && ! head -c 40 "$probe" | grep -q 'git-lfs'; then
    return 0
  fi
  : "${TANGLED_REPO_KNOT:?TANGLED_REPO_KNOT is missing}"
  : "${TANGLED_REPO_REPO_DID:?TANGLED_REPO_REPO_DID is missing}"
  ref=refs/heads/anki-parity-lfs
  url="https://$TANGLED_REPO_KNOT/$TANGLED_REPO_REPO_DID/info/lfs"
  git update-ref "$ref" HEAD
  git symbolic-ref HEAD "$ref"
  git lfs install --local >/dev/null
  git -c "lfs.url=$url" lfs fetch origin "$ref"
  git -c "lfs.url=$url" lfs checkout
}
