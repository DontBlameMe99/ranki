#!/usr/bin/env bash
set -eo pipefail
if [ "$#" -lt 3 ]; then
  echo "usage: $0 <tag> <version> <commit-oid>" >&2
  exit 2
fi
tag="$1"
version="$2"
oid="$3"
: "${GITHUB_RELEASE_TOKEN:?GITHUB_RELEASE_TOKEN secret is missing}"
api="https://api.github.com/repos/DontBlameMe99/ranki"
assets="$(curl -fsS \
  -H "Authorization: Bearer $GITHUB_RELEASE_TOKEN" \
  -H "User-Agent: tangled-ci" \
  -H "Accept: application/vnd.github+json" \
  "$api/releases/tags/$tag" | jq -r '.assets[]?.name')"
for asset in "ranki-$version-linux-x86_64.tar.gz" "ranki-$version-android.apk"; do
  if ! grep -Fxq "$asset" <<<"$assets"; then
    echo "Release asset $asset is not published yet; skipping finalize trigger"
    exit 0
  fi
done
python3 .tangled/scripts/tangled_api.py trigger \
  --revision "$oid" \
  --ref "refs/tags/$tag" \
  --workflow release-finalize.yml
