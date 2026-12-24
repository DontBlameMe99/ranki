#!/usr/bin/env bash
set -eo pipefail

repo_slug="DontBlameMe99/ranki"
repo_url="${TANGLED_REPO_URL:-https://knot.dontblameme.dev/dontblameme.dontblameme.dev/ranki}"
pipeline_kind="${TANGLED_PIPELINE_KIND:-}"

git fetch --tags --force --quiet
tag="${TANGLED_INPUT_TAG:-}"
ref_name="${TANGLED_REF_NAME:-}"
if [ -n "$tag" ]; then
  :
elif [[ "$ref_name" == v* ]]; then
  tag="$ref_name"
else
  tag="$(git tag --list 'v*' --sort=-v:refname | head -n1)"
fi
if [ -z "$tag" ] || [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "invalid release tag: $tag" >&2
  exit 1
fi
version="${tag#v}"

: "${GITHUB_RELEASE_TOKEN:?GITHUB_RELEASE_TOKEN secret is missing}"
: "${TANGLED_APP_PASSWORD:?TANGLED_APP_PASSWORD secret is missing}"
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
mkdir -p "$work/dist"

api="https://api.github.com/repos/$repo_slug"
auth=(-H "Authorization: Bearer $GITHUB_RELEASE_TOKEN" -H "User-Agent: tangled-ci")
required=(
  "ranki-$version-linux-x86_64.tar.gz"
  "ranki-$version-macos-aarch64.tar.gz"
  "ranki-$version-windows-x86_64.zip"
  "ranki-$version-android.apk"
)
all_assets=("${required[@]}" SHA256SUMS)

if [ "$pipeline_kind" = "schedule" ]; then
  timeout_seconds=0
  poll_seconds=0
else
  timeout_seconds="${RELEASE_ASSET_TIMEOUT_SECONDS:-600}"
  poll_seconds="${RELEASE_ASSET_POLL_SECONDS:-15}"
fi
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
  if [ "$pipeline_kind" = "schedule" ]; then
    echo "release assets for $tag are not ready:$missing"
    exit 0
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
remote_latest="$(git ls-remote "$repo_url" refs/tags/latest | cut -f1)"
finalized=true
for name in "${all_assets[@]}"; do
  if ! grep -Fxq "$name" <<<"$asset_names" || ! grep -Fxq "$name" "$work/names.txt"; then
    finalized=false
  fi
done
if [ "$remote_latest" != "$oid" ]; then
  finalized=false
fi
if [ "$finalized" = "true" ]; then
  echo "release $tag is already finalized"
  exit 0
fi

for name in "${required[@]}"; do
  asset_url="$(printf '%s' "$release_json" | jq -r --arg name "$name" \
    '.assets[] | select(.name == $name) | .url' | head -n1)"
  curl -fsSL "${auth[@]}" -H "Accept: application/octet-stream" \
    "$asset_url" -o "$work/dist/$name"
done
(cd "$work/dist" && sha256sum -- ranki-* > SHA256SUMS && cat SHA256SUMS)

.tangled/scripts/publish_github_release.sh "$repo_slug" "$tag" "Ranki $tag" - "$work/dist/SHA256SUMS"

upload_tangled_asset() {
  local file="$1" content_type="$2" name
  name="$(basename "$file")"
  if grep -Fxq "$name" "$work/names.txt"; then
    echo "Tangled artifact $name is already attached to $tag"
    return
  fi
  .tangled/scripts/upload_artifact.sh "$file" "$content_type" "$oid" "$name"
}

upload_tangled_asset "$work/dist/ranki-$version-linux-x86_64.tar.gz" application/gzip
upload_tangled_asset "$work/dist/ranki-$version-macos-aarch64.tar.gz" application/gzip
upload_tangled_asset "$work/dist/ranki-$version-windows-x86_64.zip" application/zip
upload_tangled_asset "$work/dist/ranki-$version-android.apk" application/vnd.android.package-archive
upload_tangled_asset "$work/dist/SHA256SUMS" application/octet-stream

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

nix_cmd=(nix --extra-experimental-features 'nix-command flakes'
  --option extra-substituters https://ranki.cachix.org
  --option extra-trusted-public-keys ranki.cachix.org-1:HdY7BA6Tc2OMjMlsT/G37gVMOcPPCdRNs5FDX+SRP5k=)
flake_url="git+$repo_url"
result="$work/result"
"${nix_cmd[@]}" build --print-build-logs -o "$result" \
  "$flake_url?rev=$oid#packages.x86_64-linux.default"
cachix authtoken "$CACHIX_AUTH_TOKEN"
cachix push ranki "$result"
cachix pin ranki "$tag" "$result" --keep-revisions 1

highest="$(git tag --list 'v*' --sort=-v:refname | head -n1)"
if [ "$tag" != "$highest" ]; then
  echo "tag $tag is not the newest version tag ($highest), leaving latest unchanged"
  exit 0
fi

goat account login -u dontblameme.dontblameme.dev -p "$TANGLED_APP_PASSWORD" >/dev/null
tok="$(goat account service-auth --aud "$TANGLED_REPO_REPO_DID" --lxm org.tangled.git.receivePack)"
old_latest="$(git ls-remote "$repo_url" refs/tags/latest | cut -f1)"
git -c tag.gpgsign=false tag -f latest "$oid"
if [ -n "$old_latest" ]; then
  git -c http.extraHeader="Authorization: Bearer $tok" push \
    --force-with-lease="refs/tags/latest:$old_latest" "$repo_url" "refs/tags/latest"
else
  git -c http.extraHeader="Authorization: Bearer $tok" push "$repo_url" "refs/tags/latest"
fi
new_latest="$(git ls-remote "$repo_url" refs/tags/latest | cut -f1)"
if [ "$new_latest" != "$oid" ]; then
  echo "latest tag moved to $new_latest instead of $oid" >&2
  exit 1
fi
cachix pin ranki latest "$result" --keep-revisions 1
echo "finalized $tag with the full artifact set"
