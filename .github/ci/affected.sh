#!/usr/bin/env bash
# Whether the job that runs this has anything to check: `affected.sh core` for the core's
# checks, the only part CI checks. It sets AFFECTED=true or false for the job's later steps,
# which run only when it is true.
#
# Only a pull request skips anything: every push to main checks everything. A pull request's
# checkout is the merge commit GitHub made, whose first parent is the base it merges into, so
# the files it changes are the diff between the two, a moved file by both its paths. Markdown
# outside the code's own trees and anything under archive/ (kept, never built) change nothing;
# anything else changes the core. When the diff can't be read, everything runs.
set -euo pipefail

want=${1:?usage: affected.sh core}
case "$want" in
  core) ;;
  *) echo "affected.sh: unknown part '$want'; use core (Paja Desk is archived and has no checks)" >&2; exit 2 ;;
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
while IFS= read -r file; do
  case "$file" in
    archive/*) ;;
    crates/* | plugin/*) core=true ;;
    *.md | LICENSE) ;;
    *) core=true ;;
  esac
done <<< "$files"

if [ "${!want}" = true ]; then
  decide true "the pull request changes files the $want checks cover"
else
  decide false "the pull request changes no file the $want checks cover"
fi
