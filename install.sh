#!/usr/bin/env bash
# One-shot setup. Default: copy this folder to ~/.local/share and wire the skill,
# the slash commands and the launchers into Claude Code + PATH.
# `install.sh --link`  links this folder in place instead of copying (for editing).
# Every launcher is a link to one program, bin/fast-ios-device-test. The public repository
# (github.com/DungVC-Dev/fast-ios-device-test) and its release zip ship it prebuilt; a source clone
# builds it with cargo (native/) when it is missing or older than native/'s sources. A copy leaves
# .git behind, so the copy updates from release zips (fast-ios-device-test update, auto-update).
# `--install-tools` installs the pinned AXe + baguette; per-tool install/update flags are also
# available. A plain install enables the daily launchd updater unless FAST_IOS_NO_AUTO_UPDATE=1;
# `--link` leaves it off. `--uninstall` removes what install.sh put in place.
# Codex and Antigravity skill links (README, "Development install") are never created here.
# Dangling links and links into another copy of this tool are re-pointed; working foreign links
# are preserved because another checkout or company skill repository owns them.
# `install.sh --check` prints versions and what is missing or broken, and changes nothing;
# `install.sh --check --device <name|udid>` also checks that iPhone (fastDeviceTest check).
# Safe to re-run; re-running from a newer shared folder upgrades in place.
set -euo pipefail

SOURCE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROGRAM="fast-ios-device-test"
BINARY="$SOURCE/bin/$PROGRAM"
LAUNCHERS=(fastSimulatorTest fastUITest fastDeviceTest fastCarPlayTest fastUIReport fastUIReview fastEvidenceSheet fastUIMap fastUIClean)
INSTALL_DIR="${FAST_IOS_INSTALL_DIR:-$HOME/.local/share/fast-ios-device-test}"
SKILLS_DIR="${CLAUDE_SKILLS_DIR:-$HOME/.claude/skills}"
COMMANDS_DIR="${CLAUDE_COMMANDS_DIR:-$HOME/.claude/commands}"
BIN_DIR="${FAST_IOS_BIN_DIR:-$HOME/.local/bin}"
AGENTS_DIR="${CLAUDE_AGENTS_DIR:-$HOME/.claude/agents}"
AXE_HOME="${FAST_IOS_AXE_DIR:-$HOME/.local/share/axe}"
BAGUETTE_HOME="${FAST_IOS_BAGUETTE_DIR:-$HOME/.local/share/baguette}"
CODEX_HOME_DIR="${CODEX_HOME:-$HOME/.codex}"
CODEX_SKILLS_DIR="${CODEX_SKILLS_DIR:-$CODEX_HOME_DIR/skills}"
CODEX_PLUGIN_CACHE="${CODEX_PLUGIN_CACHE:-$CODEX_HOME_DIR/plugins/cache/fast-ios-device-test}"
ANTIGRAVITY_SKILLS_DIR="${ANTIGRAVITY_SKILLS_DIR:-$HOME/.gemini/config/skills}"
ANTIGRAVITY_PLUGIN_DIR="${ANTIGRAVITY_PLUGIN_DIR:-$HOME/.gemini/config/plugins/fast-ios-device-test}"
MODE="copy"
CHECK_DEVICE=""
XCODE_SKILL_ARGS=()
XCODE_SKILL_ARG_COUNT=0
case "${1:-}" in
    --link) MODE="link" ;;
    --check) MODE="check"; [[ "${2:-}" == "--device" ]] && CHECK_DEVICE="${3:-}" ;;
    --install-axe) MODE="install-axe" ;;
    --update-axe) MODE="update-axe" ;;
    --install-baguette) MODE="install-baguette" ;;
    --update-baguette) MODE="update-baguette" ;;
    --install-tools) MODE="install-tools" ;;
    --update-tools) MODE="update-tools" ;;
    --xcode-skills) MODE="xcode-skills"; shift; [[ "${1:-}" == "export" ]] && shift; XCODE_SKILL_ARGS=("$@"); XCODE_SKILL_ARG_COUNT=$# ;;
    --uninstall) MODE="uninstall" ;;
esac

LINKS=(
    "$SKILLS_DIR/fast-ios-device-test"
    "$SKILLS_DIR/iphone-duo-swiftui"
    "$SKILLS_DIR/amplitude-tracking-test"
    "$COMMANDS_DIR/testAmplitude.md"
    "$COMMANDS_DIR/fastSimulatorTest.md" "$COMMANDS_DIR/fastDeviceTest.md" "$COMMANDS_DIR/fastCarPlayTest.md" "$COMMANDS_DIR/fastUIReview.md"
    "$AGENTS_DIR/ui-explorer.md"
    "$BIN_DIR/$PROGRAM"
)
for name in "${LAUNCHERS[@]}"; do LINKS+=("$BIN_DIR/$name"); done

# Other agents' links to this skill: the user makes them, install.sh only keeps them working.
OTHER_SKILL_LINKS=(
    "codex:fast-ios-device-test:$CODEX_SKILLS_DIR/fast-ios-device-test"
    "codex:iphone-duo-swiftui:$CODEX_SKILLS_DIR/iphone-duo-swiftui"
    "antigravity:fast-ios-device-test:$ANTIGRAVITY_SKILLS_DIR/fast-ios-device-test"
    "antigravity:iphone-duo-swiftui:$ANTIGRAVITY_SKILLS_DIR/iphone-duo-swiftui"
)

# A link's target as an absolute path (`readlink` returns a relative target as written).
link_target() {
    local target
    target="$(readlink "$1")"
    [[ "$target" == /* ]] || target="$(dirname "$1")/$target"
    printf '%s\n' "$target"
}

# Print the root of the fast-ios-device-test copy containing a link target. A checkout, linked
# development tree and installed copy all have install.sh and vendor/tools.json at their root, and
# the program (bin/), its sources (native/) or, before 3.0, scripts/fast_ui.py.
tool_root_for_target() {
    local target="$1" cursor
    if [[ -d "$target" ]]; then
        cursor="$(cd "$target" 2>/dev/null && pwd -P)" || return 1
    elif [[ -e "$target" ]]; then
        cursor="$(cd "$(dirname "$target")" 2>/dev/null && echo "$(pwd -P)/$(basename "$target")")" \
            || return 1
        cursor="$(dirname "$cursor")"
    else
        return 1
    fi
    while [[ "$cursor" != "/" && -n "$cursor" ]]; do
        if [[ -f "$cursor/install.sh" && -f "$cursor/vendor/tools.json" ]] \
            && [[ -f "$cursor/bin/$PROGRAM" || -f "$cursor/native/Cargo.toml" || -f "$cursor/scripts/fast_ui.py" ]]; then
            printf '%s\n' "$cursor"
            return 0
        fi
        cursor="$(dirname "$cursor")"
    done
    return 1
}

link_points_to_tool() {
    local target
    [[ -L "$1" ]] || return 1
    target="$(link_target "$1")"
    tool_root_for_target "$target" >/dev/null
}

# True when a plugin folder holds the main skill (not only the setup skill).
plugin_has_skill() {
    [[ -n "$(find "$1" -path "*/skills/$2/SKILL.md" 2>/dev/null | head -1)" ]]
}

# Builds bin/fast-ios-device-test from native/ when it is missing or older than its sources (a git
# source clone); a package without native/ (the public repository, the release zip) ships it prebuilt.
ensure_binary() {
    local root="$1" binary="$1/bin/$PROGRAM" stale="" target
    if [[ -f "$root/native/Cargo.toml" ]]; then
        if [[ ! -x "$binary" ]]; then
            stale="missing"
        elif [[ -n "$(find "$root/native/src" "$root/native/helpers" "$root/native/Cargo.toml" "$root/native/Cargo.lock" \
                -newer "$binary" -print 2>/dev/null | head -1)" ]]; then
            stale="older than native/"
        fi
        if [[ -n "$stale" ]]; then
            if ! command -v cargo >/dev/null 2>&1; then
                echo "error: $binary is $stale and cargo is not installed."
                echo "  Install Rust (https://rustup.rs) and rerun, or install the prebuilt release: git clone https://github.com/DungVC-Dev/fast-ios-device-test && fast-ios-device-test/install.sh"
                exit 1
            fi
            echo "build: $binary ($stale): cargo build --release"
            cargo build --release --quiet --manifest-path "$root/native/Cargo.toml"
            target="${CARGO_TARGET_DIR:-$root/native/target}"
            mkdir -p "$root/bin"
            cp "$target/release/$PROGRAM" "$binary.tmp" && mv -f "$binary.tmp" "$binary"
        fi
    fi
    if [[ ! -x "$binary" ]]; then
        echo "error: $binary is missing; reinstall: git clone https://github.com/DungVC-Dev/fast-ios-device-test && fast-ios-device-test/install.sh"
        exit 1
    fi
}

if [[ "$MODE" == install-* || "$MODE" == update-* ]]; then
    action="${MODE%%-*}"
    tool="${MODE#*-}"
    [[ "$tool" == "tools" ]] && tool="all"
    ensure_binary "$SOURCE"
    exec "$BINARY" tools "$action" "$tool" --root "$SOURCE"
fi

if [[ "$MODE" == "xcode-skills" ]]; then
    destinations=(--destination "$SKILLS_DIR")
    # Codex and Antigravity receive the export when install.sh manages their direct skill links
    # or when their plugin cache/directory has the skill installed.
    if [[ -e "$CODEX_SKILLS_DIR/fast-ios-device-test" || -L "$CODEX_SKILLS_DIR/fast-ios-device-test" ]] \
        || plugin_has_skill "$CODEX_PLUGIN_CACHE" "fast-ios-device-test"; then
        destinations+=(--destination "$CODEX_SKILLS_DIR")
    fi
    if [[ -e "$ANTIGRAVITY_SKILLS_DIR/fast-ios-device-test" || -L "$ANTIGRAVITY_SKILLS_DIR/fast-ios-device-test" ]] \
        || plugin_has_skill "$ANTIGRAVITY_PLUGIN_DIR" "fast-ios-device-test"; then
        destinations+=(--destination "$ANTIGRAVITY_SKILLS_DIR")
    fi
    ensure_binary "$SOURCE"
    if [[ "$XCODE_SKILL_ARG_COUNT" -gt 0 ]]; then
        exec "$BINARY" xcode-skills "${destinations[@]}" "${XCODE_SKILL_ARGS[@]}"
    else
        exec "$BINARY" xcode-skills "${destinations[@]}"
    fi
fi

if [[ "$MODE" == "uninstall" ]]; then
    if [[ -x "$BINARY" ]]; then
        "$BINARY" auto-update off || true
    else
        agent="${FAST_IOS_LAUNCH_AGENT:-$HOME/Library/LaunchAgents/com.dungvc.fast-ios-device-test.update.plist}"
        launchctl bootout "gui/$(id -u)" "$agent" >/dev/null 2>&1 || true
        rm -f "$agent"; echo "auto-update: off"
    fi
    # Only links whose target lives in a verified copy of this tool are ours to remove.
    for path in "${LINKS[@]}"; do
        [[ -L "$path" ]] || continue
        if link_points_to_tool "$path"; then
            rm "$path"; echo "removed: $path"
        else
            echo "kept: $path (points at $(readlink "$path"); managed elsewhere)"
        fi
    done
    # Codex/Antigravity links follow the same ownership rule as Claude links.
    for entry in "${OTHER_SKILL_LINKS[@]}"; do
        path="${entry##*:}"
        [[ -L "$path" ]] || continue
        if link_points_to_tool "$path"; then
            rm "$path"; echo "removed: $path"
        else
            echo "kept: $path (points at $(readlink "$path"); managed elsewhere)"
        fi
    done
    # Project-managed tools only when their wrappers are the ones install.sh wrote.
    for entry in "axe:$AXE_HOME/axe:$AXE_HOME" "baguette:$BAGUETTE_HOME/baguette:$BAGUETTE_HOME"; do
        name="${entry%%:*}"; rest="${entry#*:}"; binary="${rest%%:*}"; home="${rest#*:}"
        if [[ -f "$BIN_DIR/$name" ]] && grep -Fq "exec \"$binary\"" "$BIN_DIR/$name" 2>/dev/null; then
            rm -f "$BIN_DIR/$name"; rm -rf "$home"; echo "removed: local $name ($home)"
        fi
    done
    echo "uninstalled. Caches, screen maps and build output under each project's build/ were kept;"
    echo "delete them first with: fastUIClean [--project <root>] --maps --yes"
    echo "A clone used with --link stays where it is."
    # Last: this script may itself live in the copied tool.
    if [[ -d "$INSTALL_DIR" && -f "$INSTALL_DIR/install.sh" ]]; then
        echo "removed: $INSTALL_DIR"; rm -rf "$INSTALL_DIR"
    fi
    exit 0
fi

# `|| true`: with no Xcode selected `xcodebuild` is a failing shim, and under `set -eo pipefail`
# that would end the script before it could say so.
xcode_major="$(xcodebuild -version 2>/dev/null | sed -n 's/^Xcode \([0-9]*\).*/\1/p' || true)"

tool_version() { "$1" --version 2>/dev/null | grep -Eo '[0-9]+(\.[0-9]+)+' | head -1; }

profile_count() {
    ls "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"/*.mobileprovision \
       "$HOME/Library/MobileDevice/Provisioning Profiles"/*.mobileprovision 2>/dev/null | wc -l | tr -d ' '
}

if [[ "$MODE" == "check" ]]; then
    missing=()
    [[ -n "$xcode_major" ]] && echo "xcode=$(xcodebuild -version | head -1 | sed 's/Xcode //')" || { echo "xcode=missing"; missing+=(xcode); }
    if [[ -x "$BINARY" ]]; then
        echo "program=$BINARY"
    else
        echo "program=missing ($BINARY; ./install.sh builds it with cargo in a source clone; the public repository and its release zip ship it)"
        missing+=("$PROGRAM program")
    fi
    for entry in "axe:$AXE_HOME/axe" "baguette:$BAGUETTE_HOME/baguette"; do
        name="${entry%%:*}"; binary="${entry#*:}"
        pinned="$(plutil -extract "$name.version" raw -o - "$SOURCE/vendor/tools.json" 2>/dev/null || true)"
        installed="$(tool_version "$binary" || true)"
        [[ -x "$BINARY" ]] && "$BINARY" update-check --tool-status "$name" "$SOURCE/vendor/tools.json" "$binary"
        if [[ "$name" == "baguette" && ( -z "$pinned" || "$installed" != "$pinned" || ! -x "$BIN_DIR/baguette" ) ]]; then
            echo "baguette=missing (optional, only fastCarPlayTest; ./install.sh --install-baguette)"
        elif [[ "$name" == "baguette" ]] && ! grep -Fq "exec \"$binary\"" "$BIN_DIR/baguette" 2>/dev/null; then
            echo "baguette=missing (optional, only fastCarPlayTest; ./install.sh --install-baguette)"
        elif [[ -z "$pinned" ]]; then
            missing+=("$name pin")
        elif [[ "$installed" != "$pinned" ]]; then
            missing+=("$name-$pinned")
        elif [[ ! -x "$BIN_DIR/$name" ]] || ! grep -Fq "exec \"$binary\"" "$BIN_DIR/$name" 2>/dev/null; then
            missing+=("$name wrapper")
        else
            echo "$name=local $installed ($binary)"
        fi
    done
    # The version the launchers run (a --link clone or the copy), and the latest GitHub release.
    installed_root=""
    [[ -e "$BIN_DIR/fastSimulatorTest" ]] && installed_root="$(cd "$(dirname "$(link_target "$BIN_DIR/fastSimulatorTest")")/.." 2>/dev/null && pwd -P || true)"
    if [[ -x "$BINARY" ]]; then
        "$BINARY" update-check --status "${installed_root:-$SOURCE}" || true
        "$BINARY" auto-update status || true
    fi
    command -v xcodegen >/dev/null && echo "xcodegen=yes (optional)" || echo "xcodegen=no (optional: device-runner ships its xcodeproj; /testAmplitude iPhone runs need it)"
    echo "profiles=$(profile_count) development profiles (fastDeviceTest needs one that lists the iPhone)"
    # `-L` alone is true for a link whose target was deleted (a moved or removed clone).
    need_link() {
        if [[ ! -L "$1" ]]; then missing+=("$2")
        elif [[ ! -e "$1" ]]; then echo "  broken link: $1 -> $(readlink "$1")"; missing+=("$2 (broken link)")
        elif [[ "${3:-}" == "show" ]]; then echo "$2=$1 -> $(readlink "$1")"
        fi
    }
    for name in fastSimulatorTest fastDeviceTest fastCarPlayTest fastUIReview fastUIReport fastEvidenceSheet fastUIMap fastUIClean "$PROGRAM"; do
        need_link "$BIN_DIR/$name" "$name launcher"
    done
    need_link "$SKILLS_DIR/fast-ios-device-test" skill show
    need_link "$SKILLS_DIR/iphone-duo-swiftui" "iphone-duo-swiftui skill" show
    need_link "$SKILLS_DIR/amplitude-tracking-test" "amplitude-tracking-test skill" show
    need_link "$AGENTS_DIR/ui-explorer.md" "ui-explorer agent"
    # Codex and Antigravity are optional; a broken install of either is not.
    for entry in "${OTHER_SKILL_LINKS[@]}"; do
        agent="${entry%%:*}"; path="${entry#*:}"
        skill="${path%%:*}"; path="${path#*:}"
        if [[ -L "$path" && ! -e "$path" ]]; then
            echo "$agent=broken $skill link: $path -> $(readlink "$path") (rerun install.sh, or relink it: README \"Development install\")"
            missing+=("$agent $skill (broken link)")
        elif [[ -e "$path/SKILL.md" ]]; then
            echo "$agent=$skill link ($(readlink "$path" 2>/dev/null || echo "$path"))"
        else
            if [[ "$agent" == codex ]]; then
                plugin="$CODEX_PLUGIN_CACHE"; home="$CODEX_HOME_DIR"
                fix="codex plugin add fast-ios-device-test@fast-ios-device-test, then restart Codex"
            else
                plugin="$ANTIGRAVITY_PLUGIN_DIR"; home="$(dirname "$ANTIGRAVITY_SKILLS_DIR")"
                fix="agy plugin install https://github.com/DungVC-Dev/fast-ios-device-test, then restart Antigravity"
            fi
            if plugin_has_skill "$plugin" "$skill"; then
                echo "$agent=$skill plugin ($plugin)"
            elif [[ -d "$plugin" ]]; then
                echo "$agent=plugin folder without the $skill skill: $plugin ($fix)"
                missing+=("$agent $skill (empty plugin)")
            elif [[ -d "$home" ]]; then
                echo "$agent=no $skill skill (optional: $fix)"
            fi
        fi
    done
    for root in "$SKILLS_DIR" "$CODEX_SKILLS_DIR" "$ANTIGRAVITY_SKILLS_DIR"; do
        for marker in "$root"/apple-*/.xcode-skill-export.json; do
            [[ -f "$marker" ]] || continue
            echo "xcode-skill=$(basename "$(dirname "$marker")") ($(dirname "$marker"))"
        done
    done
    if [[ -n "$CHECK_DEVICE" ]]; then
        "$BINARY" fastDeviceTest check --device "$CHECK_DEVICE" | sed 's/^/  /' || missing+=("iPhone $CHECK_DEVICE")
    fi
    if [[ ${#missing[@]} -eq 0 ]]; then echo "CHECK OK"; else echo "CHECK missing: ${missing[*]} (run install.sh; iPhone fixes are listed above)"; exit 1; fi
    exit 0
fi

if [[ "$MODE" == "copy" ]]; then
    # Default: copy the shared folder to a stable local path, so the original
    # (Downloads, AirDrop, a synced drive) can be deleted or moved afterwards.
    if [[ "$SOURCE" != "$INSTALL_DIR" ]]; then
        if [[ -e "$INSTALL_DIR/.git" ]]; then
            echo "error: $INSTALL_DIR is a git clone; a plain install would delete it."
            echo "  Update it with: git -C \"$INSTALL_DIR\" pull && \"$INSTALL_DIR/install.sh\" --link"
            exit 1
        fi
        ensure_binary "$SOURCE"
        rm -rf "$INSTALL_DIR"
        mkdir -p "$(dirname "$INSTALL_DIR")"
        # Cargo's build folder is large and only the clone needs it; without .git the copy updates
        # from release zips, never by git.
        rsync -a --exclude '/native/target/' --exclude '/.git/' "$SOURCE/" "$INSTALL_DIR/"
        echo "copy: $SOURCE -> $INSTALL_DIR"
    fi
    HERE="$INSTALL_DIR"
else
    HERE="$SOURCE"
fi

link() {
    local target="$1" path="$2"
    if [[ -e "$path" && ! -L "$path" ]]; then
        echo "skip: $path exists and is not a symlink (remove it to let install.sh manage it)"
        return
    fi
    if [[ -L "$path" && -e "$path" ]] && ! link_points_to_tool "$path"; then
        echo "keep: $path -> $(readlink "$path") (managed elsewhere)"
        return
    fi
    ln -sfn "$target" "$path"
    echo "link: $path -> $target"
}

[[ -n "$xcode_major" ]] || { echo "error: Xcode command line tools not found"; exit 1; }
ensure_binary "$HERE"
PROGRAM_PATH="$HERE/bin/$PROGRAM"
mkdir -p "$SKILLS_DIR" "$COMMANDS_DIR" "$BIN_DIR" "$AGENTS_DIR"
"$PROGRAM_PATH" tools install all --root "$SOURCE"

link "$HERE/skills/fast-ios-device-test" "$SKILLS_DIR/fast-ios-device-test"
link "$HERE/skills/iphone-duo-swiftui" "$SKILLS_DIR/iphone-duo-swiftui"
link "$HERE/skills/amplitude-tracking-test" "$SKILLS_DIR/amplitude-tracking-test"
link "$HERE/commands/testAmplitude.md" "$COMMANDS_DIR/testAmplitude.md"
link "$HERE/commands/fastSimulatorTest.md" "$COMMANDS_DIR/fastSimulatorTest.md"
link "$HERE/commands/fastDeviceTest.md" "$COMMANDS_DIR/fastDeviceTest.md"
link "$HERE/commands/fastCarPlayTest.md" "$COMMANDS_DIR/fastCarPlayTest.md"
link "$HERE/commands/fastUIReview.md" "$COMMANDS_DIR/fastUIReview.md"
link "$HERE/agents/ui-explorer.md" "$AGENTS_DIR/ui-explorer.md"
# The program picks its engine from the name it is called by.
link "$HERE/bin/fast-ios-device-test" "$BIN_DIR/fastSimulatorTest"
link "$HERE/bin/fast-ios-device-test" "$BIN_DIR/fastUITest"
link "$HERE/bin/fast-ios-device-test" "$BIN_DIR/fastDeviceTest"
link "$HERE/bin/fast-ios-device-test" "$BIN_DIR/fastCarPlayTest"
link "$HERE/bin/fast-ios-device-test" "$BIN_DIR/fastUIReport"
link "$HERE/bin/fast-ios-device-test" "$BIN_DIR/fastUIReview"
link "$HERE/bin/fast-ios-device-test" "$BIN_DIR/fastEvidenceSheet"
link "$HERE/bin/fast-ios-device-test" "$BIN_DIR/fastUIMap"
link "$HERE/bin/fast-ios-device-test" "$BIN_DIR/fastUIClean"
link "$HERE/bin/fast-ios-device-test" "$BIN_DIR/fast-ios-device-test"
for entry in "${OTHER_SKILL_LINKS[@]}"; do
    rest="${entry#*:}"; skill="${rest%%:*}"; path="${rest#*:}"
    # Do not create optional links, but repair dangling/owned ones and preserve foreign ones.
    [[ -L "$path" ]] || continue
    link "$HERE/skills/$skill" "$path"
done
chmod +x "$PROGRAM_PATH" "$HERE/scripts/fast_device_test.sh"

case ":$PATH:" in
*":$BIN_DIR:"*) ;;
*) echo "note: add '$BIN_DIR' to PATH, e.g. echo 'export PATH=\"$BIN_DIR:\$PATH\"' >> ~/.zshrc" ;;
esac

FAST_IOS_NO_UPDATE_CHECK=1 "$PROGRAM_PATH" fastSimulatorTest --help >/dev/null 2>&1 && echo "program self-test: OK" \
    || echo "program self-test: FAILED ($PROGRAM_PATH fastSimulatorTest --help)"
if [[ "$MODE" == "copy" ]]; then
    if [[ -n "${FAST_IOS_NO_AUTO_UPDATE:-}" ]]; then
        echo "auto-update: off (FAST_IOS_NO_AUTO_UPDATE=1)"
    else
        "$PROGRAM_PATH" auto-update on "$HERE"
    fi
else
    echo "auto-update: unchanged (--link clone updates with git)"
fi
echo "done. In Claude Code: /fastSimulatorTest <flow>, /fastDeviceTest <flow>, /fastCarPlayTest <flow>, /fastUIReview <session>"
