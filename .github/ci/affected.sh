#!/usr/bin/env bash
# Whether the job that runs this has anything to check: `affected.sh core` for the core's
# checks, `affected.sh desk` for Paja Desk's. It sets AFFECTED=true or false for the job's
# later steps, which run only when it is true.
#
# Only a pull request skips anything: every push to main checks everything. A pull request's
# checkout is the merge commit GitHub made, whose first parent is the base it merges into, so
# the files it changes are the diff between the two, a moved file by both its paths. Markdown
# outside the code's own trees changes neither the core nor Desk, files under desk/ only Desk,
# and anything else both (Desk builds on the core). When the diff can't be read, everything
# runs.
set -euo pipefail

want=${1:?usage: affected.sh core|desk}
case "$want" in
  core | desk) ;;
  *) echo "affected.sh: unknown part '$want'; use core or desk" >&2; exit 2 ;;
esac

decide() {
  echo "AFFECTED=$1" >> "$GITHUB_ENV"
  echo "$2"
  if [ "$1" = false ]; then
    echo "::notice::$want checks skipped: $2"
  fi
}

if [ "${GITHUB_EVENT_NAME:-}" != pull_request ]; then
  decide true "a ${GITHUB_EVENT_NAME:-local} run checks everything"
  exit 0
fi
if ! git rev-parse -q --verify HEAD^2 >/dev/null; then
  decide true "HEAD is not the pull request's merge commit, so everything runs"
  exit 0
fi
if ! files=$(git diff --no-renames --name-only HEAD^1 HEAD) || [ -z "$files" ]; then
  decide true "the pull request's changed files couldn't be read, so everything runs"
  exit 0
fi

core=false
desk=false
while IFS= read -r file; do
  case "$file" in
    crates/* | plugin/*) core=true ;;
    desk/*) desk=true ;;
    *.md | LICENSE) ;;
    *) core=true ;;
  esac
done <<< "$files"
if [ "$core" = true ]; then
  desk=true
fi

if [ "${!want}" = true ]; then
  decide true "the pull request changes files the $want checks cover"
else
  decide false "the pull request changes no file the $want checks cover"
fi
