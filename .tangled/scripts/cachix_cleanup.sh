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
repo_url="${TANGLED_REPO_URL:-https://knot.dontblameme.dev/dontblameme.dontblameme.dev/ranki}"
flake_url="git+$repo_url"

git fetch --tags --force --quiet

nix_cmd=(nix --extra-experimental-features 'nix-command flakes'
  --option extra-substituters https://ranki.cachix.org
  --option extra-trusted-public-keys ranki.cachix.org-1:HdY7BA6Tc2OMjMlsT/G37gVMOcPPCdRNs5FDX+SRP5k=)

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

ensure_pin() {
  local pin="$1" ref="$2" store_path built
  store_path="$(pin_path "$pin")"
  built="$("${nix_cmd[@]}" build --no-link --print-out-paths \
    "$flake_url?ref=$ref#packages.x86_64-linux.default")"
  if [ "$store_path" = "$built" ] && live "$built"; then
    echo "pin $pin already covers $built"
    return
  fi
  if [ -z "$store_path" ]; then
    echo "pin $pin is missing. Pinning $built from $ref."
  elif [ "$store_path" != "$built" ]; then
    echo "pin $pin covers $store_path; updating to $built from $ref."
  else
    echo "pin $pin covers $built, which is no longer in the cache. Republishing it."
  fi
  cachix push ranki "$built"
  cachix pin ranki "$pin" "$built" --keep-revisions 1
}

ensure_pin main refs/heads/main

if git rev-parse --quiet --verify refs/tags/latest >/dev/null; then
  latest_ref=refs/tags/latest
else
  latest_tag="$(git tag --list 'v*' --sort=-v:refname | head -n1)"
  if [ -z "$latest_tag" ]; then
    echo "no latest or version tag exists, so no release root could be pinned" >&2
    exit 1
  fi
  latest_ref="refs/tags/$latest_tag"
fi
ensure_pin latest "$latest_ref"

commit="$(git rev-parse "$latest_ref^{commit}")"
version="$(git tag --list 'v*' --points-at "$commit" --sort=-v:refname | head -n1 || true)"
if [ -n "$version" ]; then
  built="$("${nix_cmd[@]}" build --no-link --print-out-paths \
    "$flake_url?rev=$commit#packages.x86_64-linux.default")"
  if [ "$(pin_path latest)" != "$built" ]; then
    cachix push ranki "$built"
    cachix pin ranki latest "$built" --keep-revisions 1
  fi
  if [ "$(pin_path "$version")" != "$built" ]; then
    cachix pin ranki "$version" "$built" --keep-revisions 1
  fi
fi

if [ "$dry_run" = "true" ]; then
  echo "dry run: pins ensured, nothing cleared"
else
  curl -fsS -X POST \
    -H "Authorization: Bearer $CACHIX_AUTH_TOKEN" \
    https://app.cachix.org/api/v1/cache/ranki/clear
  echo "cleared every unpinned path from the ranki cache"
fi

for pin in main latest; do
  store_path="$(cachix pins get ranki "$pin" --json | jq -r '.lastRevision.storePath')"
  hash="$(basename "$store_path" | cut -d- -f1)"
  code="$(curl -sS -o /dev/null -w '%{http_code}' "https://ranki.cachix.org/$hash.narinfo")"
  echo "pin $pin: $store_path narinfo HTTP $code"
  if [ "$code" != "200" ]; then
    echo "pin $pin no longer resolves in the cache" >&2
    exit 1
  fi
done
