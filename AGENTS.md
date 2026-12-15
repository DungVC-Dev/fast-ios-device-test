# AGENTS.md

Guidance for Codex (and any agent that reads AGENTS.md) working in this repository.
`AGENTS.md` (Codex) and `CLAUDE.md` (Claude Code) carry the same
project facts below their intro; when you change a fact, change it in both. `GEMINI.md`
(Antigravity CLI) holds only Antigravity notes, because Antigravity also loads `AGENTS.md`.

The slash commands in `commands/` and the `ui-explorer` subagent in `agents/` are written for
Claude Code; Codex does not load them. Run the engines directly instead through the launchers in
`~/.local/bin` (`fastSimulatorTest`, `fastDeviceTest`, …: links to the program `fast-ios-device-test`).
`skills/fast-ios-device-test/SKILL.md`, `skills/fast-ios-device-test-setup/SKILL.md`, and
`skills/iphone-duo-swiftui/SKILL.md` are standard Agent Skills: Codex picks them up when they are
linked into `~/.codex/skills/` (see README, "Connect your agent"); otherwise read them directly.
Where a skill mentions a subagent, do the steps yourself. Apple skill text is never committed:
`fast-ios-device-test xcode-skills` exports it from a local Xcode on explicit request.

## Project overview

`fast-ios-device-test` — fast iOS UI-flow verification for AI agents. It ships as the npm package
`fast-ios-device-test` (`npx fast-ios-device-test` installs it), plugins for Claude Code, Codex and
Antigravity, a Gemini CLI extension, and a release zip. macOS only; needs Xcode 26 or 27.
Everything is one Rust program, `fast-ios-device-test` (`native/`): the name it is called by picks
the engine (every launcher is a link to it), and subcommands cover the rest. There is no Python.
npm and the zip ship it prebuilt (universal arm64 + x86_64); a git clone builds it with `cargo`.

- `/fastSimulatorTest` drives an app on Simulator through a JSON flow (project-managed AXe is
  pinned in `vendor/tools.json` and installed under `~/.local/share/axe`),
  including iPhone Duo outer/inner displays, orientations and Device Hub poses on Xcode 27.1.
  Agents use the `duo` action for in-flow display/orientation changes and `--duo-pose` rows for
  one-framebuffer-per-pose recordings; they never drive Device Hub directly.
  App builds default to one DerivedData cache per git common dir under
  `~/Library/Caches/fast-ios-device-test/dd`, shared across worktrees; `fastUIClean` reports stale
  caches and can dry-run an LRU size cap.
- `/fastDeviceTest` runs the same flows on a physical iPhone through a cached, auto-signed
  XCUITest runner (`device-runner/`), including Settings, Shortcuts and SpringBoard.
- `fastCarPlayTest` runs mixed phone + CarPlay flows on Simulator.app through `baguette`, or on
  Apple's standalone CarPlay Simulator with a USB iPhone.
- `/fastUIReview` builds contact sheets from recorded runs. Other launchers: `fastUIMap`,
  `fastEvidenceSheet`, `fastUIClean`, `fastUIReport`, and `fastUITest` (legacy alias of
  `fastSimulatorTest`).
- `/testAmplitude` (Claude Code only) checks Amplitude events against a tracking-plan xlsx. It is
  `fast-ios-device-test amplitude plan|static|key|run|device|match` (`native/src/amplitude/`) with
  its own Simulator and iPhone runners (iPhone runner project in `amplitude-tracking-test/`), which
  keep their own cache, port, process name and bundle id apart from `fastDeviceTest`'s. It needs
  nothing extra. The package ships no app's flows and no company or app names (a test in
  `native/src/amplitude/` checks that).

User-facing docs: `README.md` (English), `GUIDE.md` (Vietnamese, for testers), `SETUP.md`
(step-by-step setup an agent can follow), `CHANGELOG.md`.

## Repository structure

| Path | What |
|---|---|
| `native/` | The Rust crate (`Cargo.toml`, `Cargo.lock` committed). `src/main.rs` picks the engine from argv[0] or the first argument |
| `native/src/simulator/` | Simulator flow engine (`fastSimulatorTest`, `--record`, `--session`) |
| `native/src/runner.rs`, `native/src/runner/` | Physical-iPhone engine (`fastDeviceTest`) |
| `native/src/carplay.rs` | Mixed phone + CarPlay engine (`doctor`, display presets, sim/hardware) |
| `native/src/guard.rs` | Checks `do` requests (destructive steps, shapes) for both engines |
| `native/src/media.rs` | Video re-encode, one-final-clip rule; `native/helpers/*.swift` are its Swift helpers |
| `native/src/evidence.rs` | PR evidence folder on the Desktop, captioned sheet (`fastEvidenceSheet`) |
| `native/src/uimap.rs`, `clean.rs`, `report.rs`, `review.rs` | `fastUIMap`, `fastUIClean`, `fastUIReport`, `fastUIReview` |
| `native/src/tools.rs` | `tools install|update [axe|baguette|all]`: required AXe and optional baguette; skips healthy pins |
| `native/src/update.rs`, `native/src/auto_update.rs` | `update-check` (daily notices, clone checks, tool status) and `auto-update on|off|status|--run` (patch/minor-only launchd updater); all fast* engines share its exclusion lock |
| `native/src/xcode_skills.rs` | `xcode-skills`: exports Apple agent skills from a local Xcode; Apple text never enters the repo/package |
| `native/src/package.rs` | `package-marketplaces`: clean Codex, Antigravity and Gemini CLI marketplace ZIPs under `build/plugin-packages/` |
| `native/src/amplitude/` | `/testAmplitude`'s `amplitude` subcommands |
| `native/src/unit_test.rs`, `scripts/fast_device_test.sh`, `scripts/fastUnitTest.command.md.disabled` | Experimental on-device XCTest runner (`fast-ios-device-test fastUnitTest`); not installed as a command |
| Unit tests | `#[cfg(test)]` modules beside the code; `native/tests/` runs install.sh, npm/install.js, the workflows' contracts and the Swift runner logic |
| `scripts/runner_logic_checks.swift` | Pure-logic checks for the runner, compiled by `native/tests/repo.rs` (skipped without `swiftc`) |
| `device-runner/` | XCUITest runner app. The `.xcodeproj` is committed; after editing `project.yml` run `cd device-runner && xcodegen generate` |
| `amplitude-tracking-test/` | `/testAmplitude`'s iPhone runner project (generated with xcodegen at run time) and `GUIDE.md`; skill in `skills/amplitude-tracking-test/`, command in `commands/testAmplitude.md`. Not in the Codex/Antigravity/Gemini packages |
| `bin/` | `bin/fast-ios-device-test` (built by `install.sh`, git-ignored; shipped prebuilt by npm and the zip) and repo-local launcher links to it for the plugin install. `install.sh` links `~/.local/bin/<launcher>` to the program itself |
| `skills/fast-ios-device-test/` | The skill (`SKILL.md` + `references/device.md`, `review.md`, `usage.md`): how an agent *uses* the tool |
| `skills/fast-ios-device-test-setup/` | Setup and environment verification skill (`SKILL.md`) |
| `skills/iphone-duo-swiftui/` | Bundled company skill and reusable SwiftUI components for iPhone Duo |
| `scripts/setup_repo_rules.sh` | Dry-run/apply GitHub rebase-only rules, required CI checks and npm environment |
| `commands/` | Slash commands `fastSimulatorTest`, `fastDeviceTest`, `fastCarPlayTest`, `fastUIReview`, `testAmplitude` |
| `agents/ui-explorer.md` | Haiku subagent for long step-by-step searches (experimental) |
| `install.sh` | Installer: builds the program in a clone, copy/link/check/uninstall, pinned-tool flags and `--xcode-skills`; normal copies enable daily auto-update, `--link` does not |
| `npm/install.js` | `npx` entry: install, clean, updates, `auto-update on|off|status` and `xcode-skills`; refuses `--link` |
| `.claude-plugin/` | Plugin + marketplace manifests |
| `plugin.json`, `.agents/plugins/` | Portable Codex plugin manifest + repo marketplace catalog |
| `.antigravity-plugin/`, `gemini-extension.json` | Antigravity plugin manifest + Gemini CLI extension manifest |
| `assets/fast-ios-device-test.png` | Shared Codex/Antigravity marketplace icon |
| `vendor/` | `tools.json` pins AXe + baguette; only AXe's smaller archive is vendored; licences included |
| `release.sh`, `make-zip.sh`, `.github/workflows/` | Release, zip, npm publish (builds the universal program), upstream sync, managed-tool update PR |

## Commands

Run each in a subshell so the working directory does not change between commands.

```bash
# All tests — must pass before any commit (same as release.sh and CI). Swift checks skip without
# swiftc, the npm tests without node.
cargo test --manifest-path native/Cargo.toml

# Build the program into bin/ (what install.sh does in a clone when it is missing or stale)
cargo build --release --manifest-path native/Cargo.toml && cp native/target/release/fast-ios-device-test bin/

# Build clean provider ZIPs; validate the Antigravity staging folder with agy
bin/fast-ios-device-test package-marketplaces
agy plugin validate --strict build/plugin-packages/stage/antigravity

# Install from this clone for local testing, then verify (last line must be CHECK OK)
./install.sh --link && ./install.sh --check

# Build the release zip next to the repo folder (needs bin/fast-ios-device-test)
./make-zip.sh
```

`install.sh` treats any unknown argument as a plain install: `./install.sh clean` or
`./install.sh --help` **copies** the clone over `~/.local/share/fast-ios-device-test` and re-points
only links already owned by this tool; foreign `~/.claude` and `~/.local/bin` links stay. Read its source
instead of probing it. Only run it with a documented flag (`--link`, `--check`, `--install-tools`,
per-tool install/update flags, `--xcode-skills`, `--uninstall`) or no flag. To test the installer without
touching the user's setup, point it elsewhere with `FAST_IOS_INSTALL_DIR`, `FAST_IOS_BIN_DIR`,
`FAST_IOS_AXE_DIR`, `FAST_IOS_BAGUETTE_DIR`, `CLAUDE_SKILLS_DIR`, `CLAUDE_COMMANDS_DIR`, `CLAUDE_AGENTS_DIR`, `CODEX_HOME`,
`CODEX_SKILLS_DIR`, `CODEX_PLUGIN_CACHE` and `ANTIGRAVITY_SKILLS_DIR` (`native/tests/install.rs`
does this). The installer never creates a Codex or Antigravity skill link. It repairs a dangling
link or re-points one into another verified copy of this tool, preserves links managed elsewhere,
removes only verified tool links on uninstall, and `--check` fails on a broken one.

After `./install.sh --link`, edits to `skills/`, `commands/` and `agents/` take effect at once; edits
to `native/` after the next `./install.sh --link` (it rebuilds the stale program).

## Conventions

- Rust only (no Python anywhere): errors as `Result<T, String>`, no new crates without need; the
  program must not depend on anything the user has to install besides Xcode.
- Any behaviour change gets a test beside the code (`#[cfg(test)]`) or in `native/tests/`.
- Keep the docs in step with the code: when a command, flag or action changes, update
  `skills/fast-ios-device-test/` (what agents read), `README.md`, and `GUIDE.md`/`SETUP.md` when
  they cover it. When commands change, also update the descriptions in `.claude-plugin/`.
- A new launcher needs an arm in `engine()` in `native/src/main.rs`, a `link` line (to
  `$HERE/bin/fast-ios-device-test`) in `install.sh` and its `LAUNCHERS` list, and a `bin/` symlink to
  `fast-ios-device-test`. New non-program files must be covered by `package.json` `files` (the npm
  package ships only what is listed there).
- Write every user-visible change under `## Unreleased` at the top of `CHANGELOG.md` (add that
  heading under `# Changelog` if it is missing; `release.sh` refuses to run without it).
- Do not edit `.github/upstream-sha` by hand. When `UPSTREAM_REPO` is set, the sync-upstream
  workflow runs every 6 hours, fast-forwards only and opens a PR when protected `main` rejects it.

## Git workflow and CI

- History is linear: branch from current `origin/main`, make focused commits, then run
  `git fetch && git rebase origin/main` before opening or updating one PR for the complete batch.
- CI must be green for `history`, `test` and `consistency`. Finish with GitHub's rebase merge;
  merge commits and squash merges are not part of this repository's workflow.
- Agents never push, merge, tag, release or publish without an explicit maintainer command.
- Tag publishing reuses CI and requires the GitHub Environment `npm`. The maintainer must create
  that environment with a required reviewer; `scripts/setup_repo_rules.sh` previews or applies it.

## Git and releases

- Work on a branch and open one PR per batch. Never push to `main`, merge, tag, release or publish
  unless the maintainer explicitly asks.
- Releases: `./release.sh patch|minor|major|X.Y.Z` from a clean, up-to-date `main`. It turns
  `## Unreleased` into the version heading, bumps `package.json` and every provider plugin manifest,
  runs the tests, commits, tags `vX.Y.Z` and pushes. The tag triggers
  `.github/workflows/publish.yml` (npm Trusted Publisher + GitHub release with the zip).
  Do not bump versions by hand.
