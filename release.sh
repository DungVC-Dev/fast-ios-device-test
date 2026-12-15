#!/usr/bin/env bash
# Cut a release: ./release.sh patch|minor|major|X.Y.Z
# Turns CHANGELOG.md's "## Unreleased" into "## X.Y.Z — <date>", sets the version in package.json
# and every provider manifest, runs the tests, commits, tags vX.Y.Z and pushes. The tag starts
# .github/workflows/publish.yml, which publishes to npm and creates the GitHub release with the zip.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

bump="${1:-}"
[[ -n "$bump" ]] || { echo "usage: ./release.sh patch|minor|major|X.Y.Z"; exit 2; }
[[ "$(git branch --show-current)" == "main" ]] || { echo "error: release from main"; exit 1; }
[[ -z "$(git status --porcelain)" ]] || { echo "error: commit or stash your changes first"; exit 1; }
git fetch -q origin main
[[ "$(git rev-parse HEAD)" == "$(git rev-parse origin/main)" ]] || { echo "error: main differs from origin/main; pull or push first"; exit 1; }

current="$(sed -n 's/^  "version": "\([^"]*\)",*$/\1/p' package.json | head -1)"
IFS=. read -r major minor patch <<< "$current"
case "$bump" in
    major) version="$((major + 1)).0.0" ;;
    minor) version="$major.$((minor + 1)).0" ;;
    patch) version="$major.$minor.$((patch + 1))" ;;
    *) [[ "$bump" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] && version="$bump" || { echo "error: give patch, minor, major or X.Y.Z"; exit 2; } ;;
esac
git rev-parse -q --verify "refs/tags/v$version" >/dev/null && { echo "error: v$version already exists"; exit 1; }
grep -q '^## Unreleased' CHANGELOG.md || {
    echo "error: CHANGELOG.md has no '## Unreleased' section; write what changed under it first"; exit 1; }

MANIFESTS=(package.json plugin.json .claude-plugin/plugin.json .antigravity-plugin/plugin.json gemini-extension.json)
# Each manifest has one top-level "version" line; Cargo.toml's [package] version is the first one.
for name in "${MANIFESTS[@]}"; do
    sed -i '' -E "s/^(  ( )?( )?\"version\": )\"[^\"]*\"/\1\"$version\"/" "$name"
    grep -q "\"version\": \"$version\"" "$name" || { echo "error: could not set the version in $name"; exit 1; }
done
sed -i '' -E "1,/^version = /s/^version = \"[^\"]*\"/version = \"$version\"/" native/Cargo.toml
sed -i '' "1,/^## Unreleased/s/^## Unreleased.*/## $version — $(date +%Y-%m-%d)/" CHANGELOG.md

# cargo test also refreshes Cargo.lock's own version line.
if test_output="$(cargo test --manifest-path native/Cargo.toml 2>&1)"; then
    tests_run="$(printf '%s\n' "$test_output" | sed -n 's/^test result: ok\. \([0-9][0-9]*\) passed.*/\1/p' | paste -sd+ - | bc)"
    echo "tests: ${tests_run:-unknown} passed"
else
    git checkout -- "${MANIFESTS[@]}" native/Cargo.toml native/Cargo.lock CHANGELOG.md
    printf '%s\n' "$test_output"
    echo "error: tests fail (cargo test --manifest-path native/Cargo.toml); nothing released"
    exit 1
fi

git commit -qam "release $version"
git tag "v$version"
git push -q origin main "v$version"
echo "released v$version: GitHub Actions publishes it to npm and creates the release"
echo "watch: gh run watch -R $(git remote get-url origin | sed -E 's#.*github.com[:/]##; s#\.git$##') \$(gh run list -w publish.yml -L 1 --json databaseId -q '.[0].databaseId')"
