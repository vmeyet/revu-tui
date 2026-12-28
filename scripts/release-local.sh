#!/bin/bash
# Finishes a release whose Apple Silicon build gets no GitHub runner: builds it on this Mac, takes the
# other builds from the tag's Release run, then publishes what release.yml would have.
#
#   scripts/release-local.sh v1.2.3 [--dry-run]
set -euo pipefail

REPO=vmeyet/revu-tui
TAP=vmeyet/homebrew-tap
FORMULA=Formula/revu.rb
TARGET=aarch64-apple-darwin
POLL_SECONDS=30

say() { echo "==> $*" >&2; }
die() {
  echo "error: $*" >&2
  exit 1
}

check_arguments() {
  [[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || die "usage: $0 v1.2.3 [--dry-run]"
  [[ -z "$OPTION" || "$OPTION" == --dry-run ]] || die "unknown option $OPTION, only --dry-run exists"
}

check_machine() {
  [[ "$(uname -sm)" == "Darwin arm64" ]] || die "this needs an Apple Silicon Mac"
  local tool
  for tool in brew cargo dist gh git jq rustup; do
    command -v "$tool" >/dev/null || die "$tool is not installed"
  done
}

check_write_access() {
  local repo
  for repo in "$REPO" "$TAP"; do
    [[ "$(gh api "repos/$repo" --jq .permissions.push)" == true ]] || die "gh is not logged in with write access to $repo"
  done
}

check_tag_exists() {
  local found
  found=$(git ls-remote --tags "https://github.com/$REPO.git" "refs/tags/$TAG")
  [[ -n "$found" ]] || die "tag $TAG is not on $REPO"
}

check_dist_version() {
  local wanted installed
  wanted=$(sed -n 's/^cargo-dist-version = "\(.*\)"/\1/p' "$SOURCE/dist-workspace.toml")
  installed=$(dist --version | awk '{print $2}')
  [[ "$installed" == "$wanted" ]] || die "$TAG needs dist $wanted, this Mac has $installed"
}

# Prints "absent", "draft" or "published". Any other failure of gh stops the script.
release_state() {
  local answer
  if answer=$(gh release view "$TAG" --repo "$REPO" --json isDraft --jq 'if .isDraft then "draft" else "published" end' 2>&1); then
    echo "$answer"
  elif [[ "$answer" == "release not found" ]]; then
    echo absent
  else
    die "cannot read the release $TAG: $answer"
  fi
}

find_run() {
  gh run list --repo "$REPO" --workflow release.yml --branch "$TAG" --event push --limit 1 --json databaseId --jq '.[0].databaseId // empty'
}

read_run() {
  gh run view "$RUN_ID" --repo "$REPO" --json status,jobs --jq '
    {status, builds: [.jobs[] | select(.name | startswith("build-local-artifacts (")) | {target: (.name | capture("\\((?<target>.+)\\)").target), status, conclusion}]}'
}

is_built_by_github() {
  jq -e --arg target "$TARGET" '.builds | any(.target == $target and (.status == "in_progress" or .conclusion == "success"))' <<<"$1" >/dev/null
}

leave_to_github_if_it_builds() {
  is_built_by_github "$1" || return 0
  if [[ -n "$DRY_RUN" ]]; then
    say "GitHub has its own $TARGET build: a real run would stop here"
    return 0
  fi
  say "GitHub got a Mac for $TARGET, so the release is its to finish: https://github.com/$REPO/actions/runs/$RUN_ID"
  exit 0
}

# Paths of this Mac's home end up in panic messages and C asserts unless both compilers rewrite them.
build_on_this_mac() {
  say "building $TARGET"
  (
    cd "$SOURCE"
    export RUSTFLAGS="--remap-path-prefix=$HOME=~"
    export CFLAGS="-ffile-prefix-map=$HOME=~"
    dist build --tag="$TAG" --artifacts=local --target="$TARGET" --output-format=json >"$WORK/local.json"
  )
  cp "$WORK/local.json" "$DISTRIB/$TARGET-dist-manifest.json"
  if grep -q /Users/ "$DISTRIB/revu-$TARGET/revu"; then
    die "the binary still holds paths under /Users/"
  fi
}

wait_for_other_builds() {
  local run failed pending
  while true; do
    if ! run=$(read_run); then
      sleep "$POLL_SECONDS"
      continue
    fi
    leave_to_github_if_it_builds "$run"
    failed=$(jq -r --arg target "$TARGET" '[.builds[] | select(.target != $target and .status == "completed" and .conclusion != "success").target] | join(", ")' <<<"$run")
    [[ -z "$failed" ]] || die "GitHub could not build $failed, try: gh run rerun $RUN_ID --failed --repo $REPO"
    pending=$(jq -r --arg target "$TARGET" 'if .builds == [] then "plan" else [.builds[] | select(.target != $target and .status != "completed").target] | join(", ") end' <<<"$run")
    [[ -n "$pending" ]] || break
    [[ "$(jq -r .status <<<"$run")" != completed ]] || die "run $RUN_ID ended before any build started"
    say "$(date +%H:%M:%S) waiting for GitHub: $pending"
    sleep "$POLL_SECONDS"
  done
  OTHER_TARGETS=$(jq -r --arg target "$TARGET" '.builds[].target | select(. != $target)' <<<"$run")
}

run_status() { gh run view "$RUN_ID" --repo "$REPO" --json status --jq .status; }

stop_run() {
  [[ "$(run_status)" != completed ]] || return 0
  say "cancelling run $RUN_ID so it cannot publish too"
  gh run cancel "$RUN_ID" --repo "$REPO"
  until [[ "$(run_status)" == completed ]]; do sleep 5; done
}

download_other_builds() {
  say "downloading the other builds"
  local target
  mkdir "$WORK/downloads"
  for target in $OTHER_TARGETS; do
    gh run download "$RUN_ID" --repo "$REPO" --name "artifacts-build-local-$target" --dir "$WORK/downloads"
  done
  cp "$WORK/downloads"/* "$DISTRIB/"
}

# release.yml gathers the same files: every build's archives, the global ones, then dist-manifest.json.
assemble_assets() {
  say "assembling the release"
  (
    cd "$SOURCE"
    dist build --tag="$TAG" --artifacts=global --output-format=json >"$WORK/global.json"
    cp "$WORK/global.json" "$DISTRIB/global-dist-manifest.json"
    dist host --tag="$TAG" --steps=upload --steps=release --output-format=json >"$WORK/host.json"
  )

  mkdir "$ASSETS"
  cp "$WORK/downloads"/* "$ASSETS/"
  jq -r '.upload_files[]' "$WORK/local.json" "$WORK/global.json" | while IFS= read -r file; do cp "$file" "$ASSETS/"; done
  rm -f "$ASSETS"/*-dist-manifest.json
  cp "$WORK/host.json" "$ASSETS/dist-manifest.json"
  jq -r .announcement_github_body "$WORK/host.json" >"$WORK/notes.md"
}

release_title() { jq -r .announcement_title "$WORK/host.json"; }
is_prerelease() { jq -r .announcement_is_prerelease "$WORK/host.json"; }

print_release() {
  say "would publish $TAG on $REPO"
  echo "title:      $(release_title)"
  echo "prerelease: $(is_prerelease)"
  echo "notes:      $WORK/notes.md"
  echo "assets:     $ASSETS"
  ls "$ASSETS"
}

publish_release() {
  [[ "$(release_state)" == absent ]] || die "a release $TAG appeared meanwhile, run this again to finish the tap"
  say "publishing $TAG"
  gh release create "$TAG" --repo "$REPO" --verify-tag --prerelease="$(is_prerelease)" \
    --title "$(release_title)" --notes-file "$WORK/notes.md" "$ASSETS"/*
}

formula_version() { sed -n 's/^  version "\(.*\)"/\1/p' "$1"; }

# Takes the formula from the published release, so a second run can finish a tap the first one missed.
update_tap() {
  if [[ "$(gh release view "$TAG" --repo "$REPO" --json isPrerelease --jq .isPrerelease)" == true ]]; then
    say "$TAG is a prerelease: the tap stays as it is"
    return
  fi
  local tap="$WORK/tap" version="${TAG#v}" current newest
  gh repo clone "$TAP" "$tap" -- --quiet --depth 1
  current=$(formula_version "$tap/$FORMULA")
  newest=$(printf '%s\n' "$current" "$version" | sort -V | tail -1)
  if [[ "$newest" == "$current" ]]; then
    say "the tap already has $current: nothing to do"
    return
  fi

  say "updating the tap from $current to $version"
  gh release download "$TAG" --repo "$REPO" --pattern revu.rb --output "$tap/$FORMULA" --clobber
  (
    cd "$tap"
    brew style --except-cops FormulaAudit/Homepage,FormulaAudit/Desc,FormulaAuditStrict --fix "$FORMULA" || true
    git add "$FORMULA"
    git -c user.name="axo bot" -c user.email="admin+bot@axo.dev" -c commit.gpgsign=false commit --quiet -m "revu $version"
    git push --quiet
  )
}

finish_published_release() {
  say "$TAG is already released"
  [[ -z "$RUN_ID" || "$(run_status)" == completed ]] || die "GitHub is still finishing run $RUN_ID, let it"
  update_tap
}

release_from_this_mac() {
  [[ -n "$RUN_ID" ]] || die "no Release run for $TAG yet"
  leave_to_github_if_it_builds "$(read_run)"
  git -c advice.detachedHead=false clone --quiet --depth 1 --branch "$TAG" "https://github.com/$REPO.git" "$SOURCE"
  check_dist_version
  build_on_this_mac
  wait_for_other_builds
  [[ -n "$DRY_RUN" ]] || stop_run
  download_other_builds
  assemble_assets
  if [[ -n "$DRY_RUN" ]]; then
    print_release
    return
  fi
  publish_release
  update_tap
}

TAG=${1:-}
OPTION=${2:-}
check_arguments
DRY_RUN=$OPTION
check_machine
check_write_access
check_tag_exists

WORK=$(mktemp -d)
[[ -n "$DRY_RUN" ]] || trap 'rm -rf "$WORK"' EXIT
SOURCE=$WORK/source
DISTRIB=$SOURCE/target/distrib
ASSETS=$WORK/assets
RUN_ID=$(find_run)
STATE=$(release_state)

if [[ -n "$DRY_RUN" || "$STATE" == absent ]]; then
  release_from_this_mac
elif [[ "$STATE" == draft ]]; then
  die "$TAG has a draft release, delete it first: gh release delete $TAG --repo $REPO"
else
  finish_published_release
fi
