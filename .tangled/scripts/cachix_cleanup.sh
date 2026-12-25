#!/usr/bin/env bash
set -eo pipefail

dry_run="${TANGLED_INPUT_DRY_RUN:-}"
if [ -z "$dry_run" ]; then
  case "${TANGLED_PIPELINE_KIND:-}" in
    schedule|scheduled) dry_run=false ;;
    *) dry_run=true ;;
  esac
else
  dry_run="$(printf '%s' "$dry_run" | tr '[:upper:]' '[:lower:]')"
  case "$dry_run" in
    true|1|yes|on) dry_run=true ;;
    false|0|no|off) dry_run=false ;;
    *) echo "invalid DRY_RUN: $dry_run" >&2; exit 1 ;;
  esac
fi

: "${CACHIX_AUTH_TOKEN:?CACHIX_AUTH_TOKEN secret is missing. Add it to the repository secrets}"

cachix authtoken "$CACHIX_AUTH_TOKEN"

pin_path() {
  cachix pins get ranki "$1" --json 2>/dev/null \
    | jq -r '.lastRevision.storePath // empty' || true
}

live() {
  local hash code
  hash="$(basename "$1" | cut -d- -f1)"
  code="$(curl -sS -o /dev/null -w '%{http_code}' "https://ranki.cachix.org/$hash.narinfo" || true)"
  [ "$code" = "200" ]
}

if git rev-parse --quiet --verify refs/tags/latest >/dev/null; then
  latest_ref=refs/tags/latest
else
  latest_tag="$(git tag --list 'v*' --sort=-v:refname | head -n1)"
  if [ -z "$latest_tag" ]; then
    echo "no latest or version tag exists, so there is no release pin to keep" >&2
    exit 1
  fi
  latest_ref="refs/tags/$latest_tag"
fi
commit="$(git rev-parse "$latest_ref^{commit}")"
version="$(git tag --list 'v*' --points-at "$commit" --sort=-v:refname | head -n1 || true)"

pins=(latest)
if [ -n "$version" ]; then
  pins+=("$version")
fi
if [ -n "$(pin_path deps)" ]; then
  pins+=(deps)
fi

for pin in "${pins[@]}"; do
  store_path="$(pin_path "$pin")"
  if [ -z "$store_path" ]; then
    echo "pin $pin is missing; publish the release before clearing the cache" >&2
    exit 1
  fi
  if ! live "$store_path"; then
    echo "pin $pin covers $store_path, which is not in the cache" >&2
    exit 1
  fi
  echo "pin $pin covers $store_path"
done

if [ "$dry_run" = "true" ]; then
  echo "dry run: pins checked, nothing cleared"
else
  curl -fsS -X POST \
    -H "Authorization: Bearer $CACHIX_AUTH_TOKEN" \
    https://app.cachix.org/api/v1/cache/ranki/clear
  echo "cleared every unpinned path from the ranki cache"

  for pin in "${pins[@]}"; do
    store_path="$(pin_path "$pin")"
    if [ -z "$store_path" ] || ! live "$store_path"; then
      echo "pin $pin no longer resolves in the cache" >&2
      exit 1
    fi
  done
fi
