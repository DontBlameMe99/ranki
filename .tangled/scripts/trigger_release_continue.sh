#!/usr/bin/env bash
set -eo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: $0 <workflow> <commit> <attempt>" >&2
  exit 2
fi

workflow="$1"
commit="$2"
attempt="$3"
limit="${RELEASE_BUILD_MAX_ATTEMPTS:-6}"

if ! [[ "$attempt" =~ ^[0-9]+$ ]]; then
  echo "invalid release build attempt: $attempt" >&2
  exit 2
fi
next=$((attempt + 1))
if (( next > limit )); then
  echo "release build $workflow did not finish within $limit attempts" >&2
  exit 1
fi

ref="${TANGLED_REF:-refs/heads/${TANGLED_REPO_DEFAULT_BRANCH:-main}}"
pipeline=""
args=(
  --revision "$commit"
  --ref "$ref"
  --workflow release-continue.yml
  --input "PIPELINE=${TANGLED_PIPELINE_ID:?}"
  --input "WORKFLOW=$workflow"
  --input "COMMIT=$commit"
  --input "REF=$ref"
  --input "ATTEMPT=$next"
)
if [ "${TANGLED_INPUT_REBUILD_TAG:-0}" = "1" ]; then
  args+=(--input "REBUILD_TAG=1")
fi
for _ in 1 2 3; do
  if pipeline="$(python3 .tangled/scripts/tangled_api.py trigger "${args[@]}")"; then
    break
  fi
  sleep 5
done
if [ -z "$pipeline" ]; then
  echo "could not schedule $workflow continuation" >&2
  exit 1
fi
echo "scheduled $workflow attempt $next in pipeline $pipeline"
