#!/usr/bin/env bash
set -eo pipefail

repo_slug="DontBlameMe99/ranki"
repo_url="${TANGLED_REPO_URL:-https://knot.dontblameme.dev/did:plc:wytgvfd5w6moy5ewhzrnevu3}"

git fetch --tags --force --quiet
tag="${TANGLED_REF_NAME:-}"
if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "invalid release tag: $tag" >&2
  exit 1
fi
version="${tag#v}"

: "${GITHUB_RELEASE_TOKEN:?GITHUB_RELEASE_TOKEN secret is missing}"
: "${TANGLED_REPO_REPO_DID:?TANGLED_REPO_REPO_DID is missing}"
: "${TANGLED_REPO_KNOT:?TANGLED_REPO_KNOT is missing}"
: "${CACHIX_AUTH_TOKEN:?CACHIX_AUTH_TOKEN secret is missing. Add it to the repository secrets}"

if ! git rev-parse --quiet --verify "refs/tags/$tag^{commit}" >/dev/null; then
  echo "tag $tag does not exist" >&2
  exit 1
fi
oid="$(git rev-parse "refs/tags/$tag^{commit}")"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

nix_cmd=(nix --extra-experimental-features 'nix-command flakes'
  --option extra-substituters https://ranki.cachix.org
  --option extra-trusted-public-keys ranki.cachix.org-1:HdY7BA6Tc2OMjMlsT/G37gVMOcPPCdRNs5FDX+SRP5k=)
flake_url="git+$repo_url"
result="$work/result"
"${nix_cmd[@]}" build --print-build-logs -o "$result" \
  "$flake_url?rev=$oid#packages.x86_64-linux.default"
deps="$("${nix_cmd[@]}" build --no-link --print-out-paths "$flake_url?rev=$oid#packages.x86_64-linux.deps")"
cachix authtoken "$CACHIX_AUTH_TOKEN"
cachix push ranki "$result"
cachix push ranki "$deps"
cachix pin ranki "$tag" "$result" --keep-revisions 1
cachix pin ranki deps "$deps" --keep-revisions 1

api="https://api.github.com/repos/$repo_slug"
auth=(-H "Authorization: Bearer $GITHUB_RELEASE_TOKEN" -H "User-Agent: tangled-ci")
binaries=(
  "ranki-$version-linux-x86_64.tar.gz"
  "ranki-$version-android.apk"
)
checksums=()
for name in "${binaries[@]}"; do
  checksums+=("$name.sha256")
done
required=("${binaries[@]}" "${checksums[@]}")
all_assets=("${required[@]}" SHA256SUMS)

timeout_seconds="${RELEASE_ASSET_TIMEOUT_SECONDS:-1500}"
poll_seconds="${RELEASE_ASSET_POLL_SECONDS:-15}"
deadline=$((SECONDS + timeout_seconds))
release_json=""
missing=""
while :; do
  missing=""
  if release_json="$(curl -fsS "${auth[@]}" "$api/releases/tags/$tag" 2>/dev/null)"; then
    asset_names="$(printf '%s' "$release_json" | jq -r '.assets[]?.name')"
    for name in "${required[@]}"; do
      if ! grep -Fxq "$name" <<<"$asset_names"; then
        missing="$missing $name"
      fi
    done
  else
    missing=" release $tag is not published yet"
  fi
  if [ -z "$missing" ]; then
    break
  fi
  if [ "$SECONDS" -ge "$deadline" ]; then
    echo "timed out after ${timeout_seconds}s waiting for GitHub release assets:$missing" >&2
    exit 1
  fi
  sleep "$poll_seconds"
done

xrpc="https://$TANGLED_REPO_KNOT/xrpc"
list_tangled_artifacts() {
  local cursor="" page="$work/page.json"
  : > "$work/names.txt"
  while :; do
    local args=(-fsS --http1.1 --retry 5 --retry-delay 3 --retry-connrefused --retry-all-errors -G
      --data-urlencode "repo=$TANGLED_REPO_REPO_DID"
      --data-urlencode "collection=org.tangled.repo.artifact"
      --data-urlencode "limit=100")
    if [ -n "$cursor" ]; then
      args+=(--data-urlencode "cursor=$cursor")
    fi
    curl "${args[@]}" "$xrpc/com.atproto.repo.listRecords" > "$page"
    jq -r --arg oid "$oid" \
      '.records[]? | select(.value.subject.oid == $oid) | .value.name' "$page" >> "$work/names.txt"
    cursor="$(jq -r '.cursor // empty' "$page")"
    [ -n "$cursor" ] || break
  done
}

list_tangled_artifacts

for name in "${checksums[@]}"; do
  asset_url="$(printf '%s' "$release_json" | jq -r --arg name "$name" \
    '.assets[] | select(.name == $name) | .url' | head -n1)"
  if [ -z "$asset_url" ] || [ "$asset_url" = "null" ]; then
    echo "GitHub release asset $name is missing from tag $tag" >&2
    exit 1
  fi
  curl -fsSL "${auth[@]}" -H "Accept: application/octet-stream" \
    "$asset_url" -o "$work/$name"
  if ! grep -Eq "^[0-9a-f]{64}  ${name%.sha256}$" "$work/$name"; then
    echo "invalid checksum file $name in tag $tag" >&2
    exit 1
  fi
done
: > "$work/SHA256SUMS"
for name in "${checksums[@]}"; do
  cat "$work/$name" >> "$work/SHA256SUMS"
done
LC_ALL=C sort -k2 -o "$work/SHA256SUMS" "$work/SHA256SUMS"
cat "$work/SHA256SUMS"

.tangled/scripts/publish_github_release.sh "$repo_slug" "$tag" "Ranki $tag" - "$work/SHA256SUMS"

upload_tangled_asset() {
  local file="$1" content_type="$2" name
  name="$(basename "$file")"
  if grep -Fxq "$name" "$work/names.txt"; then
    echo "Tangled artifact $name is already attached to $tag"
    return
  fi
  .tangled/scripts/upload_artifact.sh "$file" "$content_type" "$oid" "$name"
}

upload_tangled_asset "$work/SHA256SUMS" application/octet-stream

list_tangled_artifacts
for name in "${all_assets[@]}"; do
  if ! grep -Fxq "$name" "$work/names.txt"; then
    echo "Tangled artifact $name is missing from tag $tag" >&2
    exit 1
  fi
done
release_json="$(curl -fsS "${auth[@]}" "$api/releases/tags/$tag")"
asset_names="$(printf '%s' "$release_json" | jq -r '.assets[]?.name')"
for name in "${all_assets[@]}"; do
  if ! grep -Fxq "$name" <<<"$asset_names"; then
    echo "GitHub release asset $name is missing from tag $tag" >&2
    exit 1
  fi
done


echo "finalized $tag with the full artifact set"
