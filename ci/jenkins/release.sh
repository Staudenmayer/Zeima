#!/usr/bin/env bash
# The shell steps of release.yml (ci/jenkins/release.Jenkinsfile).
# Usage: bash ci/jenkins/release.sh <step>     (TAG_NAME is set by Jenkins)
#   check-addon-key   the vendor's addon publisher key rule
#   check-glibc       the Linux build machine is not newer than ubuntu-22.04
#   create-release    needs GH_TOKEN and GH_REPO; a final release starts as a draft
#   hide-release      needs GH_TOKEN and GH_REPO; turns a published final release into a draft while its assets change
#                     and notes on the release that it was published
#   finalize          needs GH_TOKEN and GH_REPO; publishes a draft final release if that is safe; writes
#                     .release/result. ZEIMA_FINALIZE=publish after a successful upload, else (restore) it only
#                     publishes again what hide-release hid
#   upload-assets     needs GH_TOKEN and GH_REPO; uploads release-assets/*
#   fetch-release     needs GH_TOKEN and GH_REPO; writes .release/ for latest.json
#   upload-json       needs GH_TOKEN and GH_REPO; uploads .release/latest.json
#   upload-addons     needs GH_TOKEN and GH_REPO; uploads addons/dist/*.zip
set -euo pipefail
: "${TAG_NAME:?only tag builds can release}"

scripts="$(cd "$(dirname "$0")/../../scripts" && pwd)"
# In the release notes (invisible when rendered) while a release that was published is a draft. It is kept on GitHub,
# so it outlives a failed build, a lost agent and the workspace.
published_marker='<!-- zeima-release: was published -->'

result() {
  mkdir -p .release
  echo "$1" >.release/result
}

case "${1:-}" in
  check-addon-key)
    # Without the vendor's addon publisher key compiled in, every signed addon is at best "server trusted"
    # (docs/addons.md). A final release must have it; a pre-release only warns.
    if [[ -z "${ZEIMA_ADDON_VENDOR_KEYS:-}" ]]; then
      if [[ "$TAG_NAME" == *-* ]]; then
        echo "WARNING: ZEIMA_ADDON_VENDOR_KEYS is not set: signed addons will only ever show as 'server trusted' in this build."
      elif [[ "${ZEIMA_ALLOW_RELEASE_WITHOUT_ADDON_KEY:-}" == true ]]; then
        echo "WARNING: Releasing without ZEIMA_ADDON_VENDOR_KEYS because ZEIMA_ALLOW_RELEASE_WITHOUT_ADDON_KEY is true."
      else
        echo "ERROR: ZEIMA_ADDON_VENDOR_KEYS (Jenkins environment variable) is empty. Set it (docs/releasing.md, 'Addon publisher keys'), or set ZEIMA_ALLOW_RELEASE_WITHOUT_ADDON_KEY=true to release without one." >&2
        exit 1
      fi
    fi ;;
  check-glibc)
    # AppImage, deb and rpm only run on systems with at least the build machine's glibc: ubuntu-22.04 has 2.35.
    glibc=$(getconf GNU_LIBC_VERSION | awk '{print $2}')
    if [[ "$(printf '%s\n2.35\n' "$glibc" | sort -V | tail -n1)" != 2.35 ]]; then
      echo "ERROR: glibc $glibc is newer than 2.35 (ubuntu-22.04); release builds from this agent would not run on older systems." >&2
      exit 1
    fi
    echo "glibc $glibc" ;;
  create-release)
    if gh release view "$TAG_NAME" >/dev/null 2>&1; then
      echo "The release $TAG_NAME exists already."
      exit 0
    fi
    # The updater reads releases/latest/download/latest.json: a final release stays a draft (never "latest") until
    # its latest.json is uploaded and complete. A pre-release is never "latest" and is published at once.
    if [[ "$TAG_NAME" == *-* ]]; then flags=(--prerelease); else flags=(--draft); fi
    gh release create "$TAG_NAME" --verify-tag --title "Zeima $TAG_NAME" \
      --notes "See the assets below to download and install." "${flags[@]}" ;;
  hide-release)
    if [[ "$TAG_NAME" == *-* ]]; then exit 0; fi
    # Replacing an asset deletes it first, and the old latest.json points at asset ids: while this runs,
    # "latest" falls back to the previous release.
    draft=$(gh release view "$TAG_NAME" --json isDraft --jq .isDraft)
    if [[ "$draft" == false ]]; then
      body=$(gh release view "$TAG_NAME" --json body --jq .body)
      body=${body//"$published_marker"/}
      # One call: it is never a draft without the note.
      gh release edit "$TAG_NAME" --draft=true --notes "$body"$'\n'"$published_marker"
      echo "$TAG_NAME is a draft while its assets are replaced."
    fi ;;
  finalize)
    if [[ "$TAG_NAME" == *-* ]]; then exit 0; fi
    rm -rf .release/final
    mkdir -p .release/final
    state=.release/final/release.json
    gh release view "$TAG_NAME" --json assets,body,isDraft >"$state"
    if [[ "$(jq -r .isDraft "$state")" != true ]]; then
      echo "$TAG_NAME is published; nothing to do."
      result published
      exit 0
    fi
    body=$(jq -r .body "$state")
    was_published=false
    if [[ "$body" == *"$published_marker"* ]]; then was_published=true; fi
    mode=${ZEIMA_FINALIZE:-restore}
    if [[ "$mode" != publish && "$was_published" != true ]]; then
      echo "NOT PUBLISHED: the run did not finish; $TAG_NAME was not published before and stays a draft."
      result "draft: the run did not finish"
      exit 0
    fi
    # Never publish a latest.json that points at assets which are gone (an upload that stopped half way).
    if ! jq -e 'any(.assets[]; .name == "latest.json")' "$state" >/dev/null; then
      problem="it has no latest.json"
    else
      gh release download "$TAG_NAME" --pattern latest.json --dir .release/final
      problem=$(node "$scripts/release-assets.mjs" broken "$TAG_NAME" "$state" .release/final/latest.json)
    fi
    if [[ -n "$problem" ]]; then
      echo "NOT PUBLISHED: $TAG_NAME stays a draft: $problem. Build the affected platforms again (PLATFORMS=...)."
      result "draft: $problem"
      exit 0
    fi
    missing=$(node "$scripts/release-assets.mjs" missing "$TAG_NAME" "$state" .release/final/latest.json)
    if [[ -n "$missing" && "$was_published" != true && "${ALLOW_PARTIAL:-false}" != true ]]; then
      echo "NOT PUBLISHED: $TAG_NAME has no complete assets for: $missing. It stays a draft and is not \"latest\"." \
        "Build the missing platforms (PLATFORMS=...), or set ALLOW_PARTIAL to publish without them."
      result "draft: missing $missing"
      exit 0
    fi
    # Publishing an older version again must not move "latest" back.
    published=$(gh api "repos/$GH_REPO/releases" --paginate \
      --jq '.[] | select((.draft or .prerelease) | not) | .tag_name')
    newest=$(printf '%s\n%s\n' "$published" "$TAG_NAME" | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+(\+.*)?$' | sort -V | tail -n1)
    if [[ "$newest" == "$TAG_NAME" ]]; then latest=true; else latest=false; fi
    gh release edit "$TAG_NAME" --draft=false --latest="$latest" --notes "${body//$'\n'"$published_marker"/}"
    echo "Published $TAG_NAME (latest: $latest)${missing:+, WITHOUT: $missing}."
    result "published${missing:+ without $missing}" ;;
  *) echo "unknown step: ${1:-}" >&2; exit 2 ;;
esac
