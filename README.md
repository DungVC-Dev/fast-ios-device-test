<div align="center">
  <img src="https://raw.githubusercontent.com/DungVC-Dev/fast-ios-device-test/main/assets/fast-ios-device-test.png" width="176" alt="fast-ios-device-test logo">
  <h1>fast-ios-device-test</h1>
  <p><strong>Tell your coding agent what to verify. Get a PASS/FAIL and evidence you can review.</strong></p>

  <p>
    <a href="https://github.com/DungVC-Dev/fast-ios-device-test/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/DungVC-Dev/fast-ios-device-test?style=flat-square&logo=github&color=CB3837"></a>
    <img alt="macOS" src="https://img.shields.io/badge/macOS-only-111111?style=flat-square&logo=apple">
    <img alt="Xcode 26 or 27" src="https://img.shields.io/badge/Xcode-26%20%7C%2027-147EFB?style=flat-square&logo=xcode&logoColor=white">
    <a href="#license-and-credits"><img alt="License and credits" src="https://img.shields.io/badge/license-see%20credits-6E7781?style=flat-square"></a>
  </p>

  <p>
    <a href=".claude-plugin/plugin.json"><img alt="Claude Code plugin" src="https://img.shields.io/badge/Claude_Code-plugin-D97757?style=flat-square&logo=anthropic&logoColor=white"></a>
    <a href="plugin.json"><img alt="Codex plugin" src="https://img.shields.io/badge/Codex-plugin-111111?style=flat-square&logo=openai&logoColor=white"></a>
    <a href="gemini-extension.json"><img alt="Gemini CLI extension" src="https://img.shields.io/badge/Gemini_CLI-extension-8E75B2?style=flat-square&logo=googlegemini&logoColor=white"></a>
    <a href=".antigravity-plugin/plugin.json"><img alt="Antigravity plugin" src="https://img.shields.io/badge/Antigravity-plugin-4285F4?style=flat-square&logo=google&logoColor=white"></a>
  </p>
</div>

## Why fast-ios-device-test?

- **Fast feedback.** Cached builds and local drivers keep repeat runs short.
- **No XCUITest target to write.** The agent writes the flow; AXe and the bundled runner drive it.
- **Evidence you can review.** Every case keeps metrics; ask for screenshots, video, or a report.

<table>
  <tr>
    <td align="center" width="34%"><img src="https://raw.githubusercontent.com/DungVC-Dev/fast-ios-device-test/672db5ba22f38faf7152bc1742fd43952cb1ef6f/assets/readme/settings-simulator.png" width="220" alt="Settings on an iPhone Simulator after a passing fastSimulatorTest run"></td>
    <td align="center" width="66%"><img src="https://raw.githubusercontent.com/DungVC-Dev/fast-ios-device-test/672db5ba22f38faf7152bc1742fd43952cb1ef6f/assets/readme/carplay-simulator.jpg" width="520" alt="CarPlay home screen in a real Simulator run"></td>
  </tr>
  <tr>
    <td align="center"><strong>Simulator</strong><br><code>PASS</code> Settings in 9.5s</td>
    <td align="center"><strong>CarPlay Simulator</strong><br>Real display capture</td>
  </tr>
</table>

## Quick start

### 1. Install the runtime

```bash
git clone https://github.com/DungVC-Dev/fast-ios-device-test
fast-ios-device-test/install.sh
fast-ios-device-test check
```

`install.sh` copies the tool to `~/.local/share/fast-ios-device-test` (the clone can be deleted
afterwards) and links the launchers and `fast-ios-device-test` into `~/.local/bin`. Without git,
download `fast-ios-device-test-X.Y.Z.zip` from the
[latest release](https://github.com/DungVC-Dev/fast-ios-device-test/releases/latest), unzip it and run
its `install.sh`. npm is no longer used: the npm package was removed, and installs and updates come
from this GitHub repository.

This installs the launchers, required AXe, and optional CarPlay tool `baguette`. Every launcher is
a link to one prebuilt program, `fast-ios-device-test` (Rust, universal arm64 + x86_64); no Python,
Node.js, Pillow or other runtime is needed. Tool versions and
SHA-256 checksums are pinned in [`vendor/tools.json`](vendor/tools.json). Homebrew is not required.
It also installs the bundled `fast-ios-device-test` and `iphone-duo-swiftui` skills for Claude Code,
and enables a daily per-user updater. Disable it with
`fast-ios-device-test auto-update off` or skip it at install time with
`FAST_IOS_NO_AUTO_UPDATE=1`.

### 2. Connect your agent

The runtime gives you the engines. The plugin or extension teaches your agent how to use them.

| Agent | Install | Then |
|---|---|---|
| **Codex** | `codex plugin marketplace add DungVC-Dev/fast-ios-device-test`<br>`codex plugin add fast-ios-device-test@fast-ios-device-test` | Restart Codex |
| **Antigravity** | `agy plugin install https://github.com/DungVC-Dev/fast-ios-device-test` | `agy plugin list`, restart Antigravity |
| **Gemini CLI** | `gemini extensions install https://github.com/DungVC-Dev/fast-ios-device-test --auto-update` | Restart Gemini CLI |
| **Claude Code** | `claude plugin marketplace add DungVC-Dev/fast-ios-device-test`<br>`claude plugin install fast-ios-device-test@fast-ios-device-test`<br>(or `/plugin marketplace add …` and `/plugin install …` inside Claude Code) | Optional, see below |

> [!NOTE]
> **Claude Code needs no plugin.** `install.sh` already links both bundled skills, the slash
> commands and the subagent into `~/.claude`. Add the plugin only if you want to manage it with
> `/plugin`; with both, Claude Code lists the skill and the commands twice.

Claude Code auto-updates installed plugins only when their marketplace has auto-update enabled.
Third-party marketplaces default to off and cannot opt in from `marketplace.json`: open `/plugin`,
select **Marketplaces** → `fast-ios-device-test` → **Enable auto-update**. Codex has no native
auto-update switch; the tool's daily updater runs its verified marketplace refresh/install pair.

### 3. Ask for a check

Claude Code has slash commands:

```text
/fastSimulatorTest Settings opens and shows General, take a screenshot
```

With Codex, Gemini CLI, or Antigravity, ask in plain words:

> Test the paywall on Simulator in dark mode and record it.

The agent writes the flow, runs it, and returns one result line per case. You do not write
`flow.json` by hand.

<details>
<summary>Store status</summary>

Codex repository-marketplace, Antigravity GitHub-plugin and Gemini CLI direct installs work now.
The public Codex directory listing and the curated Antigravity listing
(`agy plugin install fast-ios-device-test@antigravity-plugins-official`) are submission-ready but
not live yet. When they are, install from Codex `/plugins` (search **Fast iOS Device Test**) or
Antigravity **Customizations → Marketplace**.

</details>

<details>
<summary>Update, check or remove</summary>

```bash
fast-ios-device-test update                      # latest GitHub release, then each agent's plugin
fast-ios-device-test auto-update status
fast-ios-device-test auto-update on|off
fast-ios-device-test tools update all            # or: tools update axe | tools update baguette
fast-ios-device-test xcode-skills
fast-ios-device-test check                       # the installed copy's install.sh --check
fast-ios-device-test clean [--project <root>] [--maps] --yes
fast-ios-device-test uninstall
```

`update` downloads the release zip
(`…/releases/download/vX.Y.Z/fast-ios-device-test-X.Y.Z.zip`), checks it and runs its `install.sh`;
a clone of this repository instead fast-forwards to the release tag when it has no local changes.
The latest version is the one `https://github.com/DungVC-Dev/fast-ios-device-test/releases/latest`
redirects to (GitHub takes about a minute after a release to update it).
A normal install enables the launchd job by default and prints
`auto-update: on (daily; turn off: fast-ios-device-test auto-update off)`. It updates the
runtime plus installed Codex, Claude Code, Antigravity and Gemini plugins once a day. Patch and
minor releases apply automatically; major releases only produce a notice for manual review. A
running `fastSimulatorTest`, `fastDeviceTest`, or `fastCarPlayTest` makes that day's job skip, and
the log is kept at `~/Library/Logs/fast-ios-device-test-update.log` (rotated near 1 MB).
Development `--link` installs stay on git and do not enable the job automatically.
A source clone's `install.sh` builds the program `bin/fast-ios-device-test` from `native/` with `cargo`
when it is missing or older than `native/` (install Rust from https://rustup.rs first); run
`cargo test --manifest-path native/Cargo.toml` for the tests.

A missing `baguette` does not fail the check. Install its verified pin only when needed with
`fast-ios-device-test tools install baguette`.
The `xcode-skills` command exports Apple's `app-resizability` skill from your own Xcode into the
agent skill directories already managed by the installer. Apple content is never included in this
repository or its releases. Use `xcode-skills --list`, `--skill <name>`, or `--remove` for other
local Xcode skills and cleanup.

</details>

## Supported targets

| Target | Driver | UI flow | Screenshots | Recording | Notes |
|---|---|---:|---:|---:|---|
| iPhone Simulator | AXe | Yes | Yes | Yes | Xcode 26 or 27 |
| Physical iPhone | Bundled XCUITest runner | Yes | Yes | Yes | Recording uses a one-shot run |
| iPhone Duo | AXe + Device Hub | Yes | Outer + inner | One display | Xcode 27.1; bundled `iphone-duo-swiftui` skill; four poses; portrait/landscape where physically valid |
| CarPlay Simulator | AXe + `baguette` | Phone + car | Yes | No | Disposable `agent-tmp-*` simulator only |
| CarPlay hardware | XCUITest + CarPlay Simulator | Phone + car | Yes | Yes | USB iPhone; Automaker UI reports `VOID` |

## How a run works

```mermaid
flowchart LR
    A[AI agent] --> C{Slash command or launcher}
    C --> S[fastSimulatorTest]
    C --> D[fastDeviceTest]
    C --> P[fastCarPlayTest]
    S --> SE[Simulator engine + AXe]
    D --> DE[iPhone engine + XCUITest runner]
    P --> PE[CarPlay engine + baguette]
    SE --> SIM[Simulator or iPhone Duo]
    DE --> IP[Physical iPhone]
    PE --> CP[CarPlay display]
```

Flows are versioned JSON. Each engine prints one result line and stores screenshots, metrics, and
failure evidence under the flow's artifact root.

## What each command does

Each command works the same way: you describe the behavior, the agent writes a JSON flow, runs it,
and answers with one result line per case plus the evidence.

### `/fastSimulatorTest`: Simulator

```text
/fastSimulatorTest Settings opens and shows General, take a screenshot
```

The agent builds the app once, drives the Simulator through AXe and replies:

```text
PASS task=settings-general-smoke total=9.5s build=skip artifacts=file:///…/settings-general-smoke/
```

A failure names the step and the cause (`FAIL … step=03_wait error=…`) next to a screenshot and the
screen labels it saw. Ask for *dark mode*, *larger text* or *record it* in plain words; the agent
maps them to `--appearance`, `--content-size` and `--record`.

<details>
<summary>Flow the agent writes</summary>

```json
{
  "version": 1,
  "name": "settings-general-smoke",
  "app": {
    "project_root": "/absolute/path/to/project",
    "bundle_id": "com.apple.Preferences",
    "simulator": "iPhone 17 Pro",
    "prebuilt": true
  },
  "actions": [
    {"type": "launch"},
    {"type": "wait", "label": "General"},
    {"type": "screenshot", "name": "general.png"}
  ]
}
```

Run by hand: `fastSimulatorTest flow.json --record --session <name>`. Step by step:
`fastSimulatorTest start <draft.json>`, `fastSimulatorTest do '<action-json>'`,
`fastSimulatorTest labels`, then `fastSimulatorTest save <flow.json>`.
</details>

Flows also change the Simulator itself, and the run puts it back afterwards: GPS (a point, a route
the location keeps moving along, `{"type": "set_location", "route": [[37.33, -122.01], [37.32, -122.03]], "speed_kmh": 40}`,
or Apple's `City Run` / `Freeway Drive` scenarios), a push notification (`{"type": "push",
"payload": {…}}`), a clean 9:41 status bar for screenshots (`{"type": "status_bar", "preset":
"clean"}`), text size, Increase Contrast, appearance, permissions, and photos added to the
library (`add_media`, which stays). `examples/flows/` has sample flows on Apple's own apps and the
one-liner that runs them all on a fresh Simulator as a smoke test.

### `/fastDeviceTest`: physical iPhone

```text
/fastDeviceTest login works on my iPhone, record a video
```

Same flows, run on the cabled iPhone by a cached, auto-signed XCUITest runner. A USB-connected
iPhone is picked first; one reached only over Wi-Fi still works, slower, with a warning. Settings, Shortcuts
and SpringBoard work too.

```text
PASS task=login device=My iPhone mode=server total=<seconds>s artifacts=<file-url>
```

<details>
<summary>Flow the agent writes</summary>

```json
{
  "version": 1,
  "name": "device-home",
  "app": {
    "project_root": "/absolute/path/to/project",
    "bundle_id": "com.example.app",
    "device": "My iPhone"
  },
  "actions": [
    {"type": "launch"},
    {"type": "wait", "label": "Home"},
    {"type": "screenshot", "name": "home.png"}
  ]
}
```

Run by hand: `fastDeviceTest flow.json --device <name-or-udid> [--install <app>] [--record] [--session <name>]`.
</details>

The runner stops after 5 idle minutes. `fastDeviceTest serve --never-stop` (or
`FAST_DEVICE_NEVER_STOP=1`) keeps it serving and the iPhone's screen on until `fastDeviceTest stop`,
without touching the screen or changing a setting.

### iPhone Duo

```text
/fastSimulatorTest the Home screen on iPhone Duo, closed and open
```

The agent drives Device Hub (Xcode 27.1): `closed` shows the outer display, `open`, `book` and
`tabletop` the inner one, and each screenshot comes from the display in use. `closed` and `open`
support portrait or landscape; `book` is the vertical-fold landscape pose and `tabletop` the
horizontal-fold portrait pose. One result row per pose (`@duo-closed`, `@duo-open`).

<details>
<summary>Flow the agent writes</summary>

```json
{
  "version": 1,
  "name": "duo-displays",
  "app": {
    "project_root": "/absolute/path/to/project",
    "bundle_id": "com.apple.Preferences",
    "simulator": "iPhone Duo",
    "prebuilt": true
  },
  "actions": [
    {"type": "launch"},
    {"type": "duo", "pose": "closed", "orientation": "landscape"},
    {"type": "screenshot", "name": "outer.png"},
    {"type": "duo", "pose": "open"},
    {"type": "screenshot", "name": "inner.png"}
  ]
}
```

Run by hand: `fastSimulatorTest flow.json --duo-pose <pose> [--duo-orientation portrait|landscape]`.
The orientation defaults to each pose's existing behavior;
a non-default row is named, for example, `@duo-closed-landscape`.
</details>

### `/fastCarPlayTest`: CarPlay

```text
/fastCarPlayTest the lyrics widget shows on the CarPlay screen
/fastCarPlayTest same check on the small 800×480 display
/fastCarPlayTest CPR-01 on the CarPlay Simulator
```

- **Simulator**: Xcode's CarPlay window on a throwaway `agent-tmp-*` simulator, driven by baguette.
  Widescreen 1920×720 by default; ask for the *small* (800×480) or *HD* display when you need it.
  One size per run.
- **Hardware**: Apple's CarPlay Simulator with your iPhone on USB, including connect/disconnect
  cases. An "Automaker UI" screen means CarPlay was not connected: the case is `VOID`, not `FAIL`.

```text
PASS task=lyrics-widget target=sim total=17.5s artifacts=file:///…/lyrics-widget/
```

<details>
<summary>Flow the agent writes</summary>

```json
{
  "version": 1,
  "name": "carplay-home",
  "app": {
    "project_root": "/absolute/path/to/project",
    "bundle_id": "com.example.app",
    "simulator": "agent-tmp-carplay",
    "prebuilt": true
  },
  "setup": {
    "carplay_display": "widescreen",
    "carplay_arm_script": "/absolute/path/to/project/tools/carplay_sim_display.sh"
  },
  "actions": [
    {"type": "launch"},
    {"surface": "car", "type": "car_wait_stable", "name": "CarPlay ready"},
    {"surface": "car", "type": "car_screenshot", "name": "car-home.png"}
  ]
}
```

Run by hand: `fastCarPlayTest doctor --target sim --display widescreen`, then
`fastCarPlayTest run flow.json --target sim --display widescreen --udid <udid>`. For hardware,
use `fastCarPlayTest run flow.json --target hardware --device <name> --record`.
</details>

### `/fastUIReview`: review and report

```text
/fastUIReview last session
```

Contact sheets of every recorded case, and a PASS/FAIL table across flows, variants
and devices from `fastUIReport`.

### `/testAmplitude`: Amplitude tracking against a tracking plan (Claude Code)

```text
/testAmplitude ~/Downloads/<App> - Amplitude Events and Properties.xlsx onboarding only
```

Diffs the plan with the code in seconds, refuses a build that sends to a production key, drives
the journeys on Simulator or a cabled iPhone, and reports each event as PASS, FAIL, MISSING,
DUPLICATE or UNPLANNED with its payload (`fast-ios-device-test amplitude …`; nothing extra to install).
It uses its own runners (`amplitude-tracking-test/`), separate from `fastDeviceTest`'s, and ships
no app's flows.

The same check fits into an ordinary UI test. With that skill installed, `/fastSimulatorTest` and
`/fastDeviceTest` ask once before the first run whether the task also checks Amplitude. On a yes
the run gets `--app-log`, which keeps the app's console as `app.log` (on Simulator, every launch of
the app in the run), and the report adds an `Event | Status | Detail` table under the UI result:
against the plan, or just the events that fired.

### Several cases at once

Ask for them in one message: *"check this screen in light and dark, normal and largest text"*.
The agent runs one variant per run in a shared session and answers with one table. It adds only the
variants you ask for.

## FAQ

<details>
<summary><strong>Where does Simulator DerivedData go?</strong></summary>

`fastSimulatorTest` shares one cache across all worktrees of a repository under
`~/Library/Caches/fast-ios-device-test/dd/<repo-key>/`, outside the checkout and Spotlight's normal
indexing. Flows normally omit `derived_data` and `app_path`; set `app.derived_data` only when an
explicit location is required, or `FAST_IOS_DERIVED_DATA_ROOT` to move the shared root. A legacy
`build/fast-ui-dd` flow is redirected when safe and its existing data is never deleted automatically.

`fastUIClean` lists stale shared caches whose repository is gone. Add `--max-dd-gb N` to select
least-recently-used repo caches above a cap, inspect the reported sizes, then add `--yes` to delete.
When a test task is done, the agent asks once whether to clear the cache, quoting the size, and
runs `fastUIClean --yes` only on a yes.

</details>

<details>
<summary><strong>Do I have to write the JSON flow?</strong></summary>

No. Describe the check to your agent. The JSON shown below each command is the repeatable artifact
the agent writes and runs for you.

</details>

<details>
<summary><strong>Does this require Homebrew or Python?</strong></summary>

No. The tool is one Rust program; the public repository and its release zip ship it prebuilt, and a source clone builds
it with `cargo` (install Rust from https://rustup.rs) when `install.sh` runs. The installer manages a checksum-verified AXe pin under `~/.local/share/axe`. It installs
optional `baguette` under `~/.local/share/baguette` for CarPlay Simulator runs.

</details>

<details>
<summary><strong>Why can CarPlay Simulator take screenshots but not record video?</strong></summary>

The Simulator target supports `car_screenshot` steps. `--record` is supported only by the hardware
target's standalone CarPlay Simulator window.

</details>

<details>
<summary><strong>Why will a CarPlay run not use my normal simulator?</strong></summary>

Changing a CarPlay display can reboot and re-arm the simulator. For safety, the engine accepts only
a disposable simulator named `agent-tmp-*`.

</details>

<details>
<summary><strong>What does iPhone Duo need?</strong></summary>

Install Xcode 27.1's additional components and iOS runtime. Allow the terminal or agent under
**System Settings → Privacy & Security → Accessibility** so Device Hub can change pose.
For code changes, use the bundled `iphone-duo-swiftui` skill. Optionally run
`fast-ios-device-test xcode-skills` to add Apple's `apple-app-resizability` guidance from your
local Xcode without redistributing it.

</details>

## Reference

<details>
<summary><strong>Repository layout</strong></summary>

| Path | Purpose |
|---|---|
| `native/` | The Rust program `fast-ios-device-test`: every engine, report, installer helper and `/testAmplitude` |
| `bin/` | The built program (`install.sh` builds it in a source clone; the public repository and the zip ship it) and launcher links to it |
| `device-runner/` | Cached XCUITest runner project |
| `skills/fast-ios-device-test/` | Agent skill, examples, and detailed action reference |
| `skills/iphone-duo-swiftui/` | Fold-aware SwiftUI skill, components, references, and Device Hub fallback |
| `amplitude-tracking-test/` | `/testAmplitude`'s own iPhone runner project and guide |
| `commands/` | Claude Code slash commands |
| `vendor/tools.json` | Pinned versions, URLs, checksums, and licenses |
| `build/fast-ui/` | Default Simulator artifacts |
| `build/fast-device/` | Default physical-device artifacts |
| `build/fast-carplay/` | Default CarPlay artifacts |

</details>

<details>
<summary><strong>Environment variables</strong></summary>

| Variable | Purpose |
|---|---|
| `FAST_SIMULATOR` | Default Simulator UDID for step-by-step commands |
| `FAST_UI_APP` | Default bundle identifier for Simulator step-by-step commands |
| `FAST_DEVICE` | Default physical iPhone name or UDID |
| `FAST_UI_ROOT` | Simulator artifact root |
| `FAST_DEVICE_ROOT` | Physical-device artifact root |
| `FAST_UI_SESSION` | Shared report and review session name |
| `FAST_IOS_AXE_DIR` | Managed AXe installation directory |
| `FAST_IOS_BAGUETTE_DIR` | Managed `baguette` installation directory |
| `FAST_IOS_BIN_DIR` | Launcher and managed-tool wrapper directory |
| `FAST_IOS_INSTALL_DIR` | Runtime installation directory |
| `FAST_IOS_DERIVED_DATA_ROOT` | Shared per-repository Simulator DerivedData root |
| `FAST_IOS_NO_UPDATE_CHECK=1` | Disable background package and tool update checks |
| `FAST_IOS_NO_AUTO_UPDATE=1` | Do not enable the daily launchd updater during a normal install |
| `DUO_XCODE` | Override the Xcode 27.1 application used for iPhone Duo |

</details>

For guided setup and troubleshooting, see [SETUP.md](SETUP.md). Testers can use the Vietnamese
[GUIDE.md](GUIDE.md). Release history is in [CHANGELOG.md](CHANGELOG.md).

## License and credits

This repository does not currently declare a project-wide license. Managed third-party tools keep
their upstream licenses:

- [AXe](https://github.com/cameroncooke/AXe) by Cameron Cooke — MIT; see
  [`vendor/AXe-LICENSE`](vendor/AXe-LICENSE).
- [baguette](https://github.com/tddworks/baguette) by TDDWorks — Apache-2.0; see
  [`vendor/baguette-LICENSE`](vendor/baguette-LICENSE).
