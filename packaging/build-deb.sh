#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
OUTPUT_DIR="$ROOT_DIR/dist"
VERSION="${VERSION:-}"
ARCH="${DEB_HOST_ARCH:-}"
RELEASE_TARGET="local"
MAINTAINER="TimLai666 <tim930102@icloud.com>"

# Records the package's Installed-Size (KiB, as Debian policy 5.6.20 has it)
# in its control file. dpkg-deb does not compute it; without it dpkg's status
# file has no size for the package, and Better Files' Applications view can
# only say that the package records none (ticket 128).
add_installed_size() {
    local staging_dir="$1"
    local kib
    kib="$(du -sk --apparent-size --exclude=DEBIAN "$staging_dir" | cut -f1)"
    sed -i "/^Maintainer: /a Installed-Size: $kib" "$staging_dir/DEBIAN/control"
}

usage() {
    printf 'Usage: %s [--output-dir DIR] [--target TARGET]\n' "$0"
}

while (($# > 0)); do
    case "$1" in
        --output-dir)
            if (($# < 2)); then
                usage >&2
                exit 2
            fi
            OUTPUT_DIR="$2"
            shift 2
            ;;
        --target)
            if (($# < 2)); then
                usage >&2
                exit 2
            fi
            RELEASE_TARGET="$2"
            shift 2
            ;;
        --help)
            usage
            exit 0
            ;;
        *)
            usage >&2
            exit 2
            ;;
    esac
done

for command_name in cargo dpkg dpkg-deb dpkg-shlibdeps install sha256sum jq; do
    if ! command -v "$command_name" >/dev/null 2>&1; then
        printf 'Missing required command: %s\n' "$command_name" >&2
        exit 1
    fi
done

if [[ -z "$VERSION" ]]; then
    VERSION="$(awk '
        $0 == "[workspace.package]" { in_section = 1; next }
        /^\[/ { in_section = 0 }
        in_section && $1 == "version" {
            gsub(/"/, "", $3)
            print $3
            exit
        }
    ' "$ROOT_DIR/Cargo.toml")"
fi

if [[ -z "$VERSION" || ! "$VERSION" =~ ^[0-9][0-9A-Za-z.+:~-]*$ ]]; then
    printf 'Invalid package version: %s\n' "$VERSION" >&2
    exit 1
fi

HOST_ARCH="$(dpkg --print-architecture)"
if [[ -z "$ARCH" ]]; then
    ARCH="$HOST_ARCH"
fi

if [[ "$ARCH" != "$HOST_ARCH" ]]; then
    printf 'Cross-architecture packaging is not supported by this step: host=%s requested=%s\n' \
        "$HOST_ARCH" "$ARCH" >&2
    exit 1
fi

if [[ -n "${CARGO_BUILD_TARGET:-}" ]]; then
    printf 'CARGO_BUILD_TARGET is not supported by this host-only packaging step: %s\n' \
        "$CARGO_BUILD_TARGET" >&2
    exit 1
fi

case "$ARCH" in
    amd64|arm64)
        ;;
    *)
        printf 'Unsupported Debian architecture for this packaging step: %s\n' "$ARCH" >&2
        exit 1
        ;;
esac

if [[ ! "$RELEASE_TARGET" =~ ^[a-z0-9][a-z0-9.-]*$ ]]; then
    printf 'Invalid release target: %s\n' "$RELEASE_TARGET" >&2
    exit 1
fi

cd "$ROOT_DIR"
export RUST_FONTCONFIG_DLOPEN="${RUST_FONTCONFIG_DLOPEN:-1}"
"$ROOT_DIR/packaging/generate-third-party-notices.sh" --check
cargo build --release \
    -p manager-gui \
    -p patch-platform \
    -p manager-cli \
    -p manager-daemon \
    -p monitor-gui \
    -p monitor-service \
    -p monitor-tray \
    -p monitor-cli \
    -p launcher-gui \
    -p files-gui \
    -p defaults-core \
    -p git-gui \
    -p touchpad-gui \
    -p touchpad-gesture-service \
    -p touchpad-platform \
    -p touchpad-scroll \
    -p awake-service \
    -p awake-tray \
    -p awake-gui \
    -p storage-service \
    -p storage-platform \
    -p window-attention-service \
    -p session-launcher \
    -p screenshot-gui

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
BUILD_DIR="$TARGET_DIR/release"
# The sandbox launcher alone, statically linked (ticket 331, ADR 0049): it is
# the one program the better-files-sandbox AppArmor profile lets make a user
# namespace, so no LD_PRELOAD or library of its caller's may load into it.
# Built for the host target with crt-static, in a target folder of its own so
# the flag reaches nothing else, and put beside the other release binaries.
RUST_HOST="$(rustc -vV | sed -n 's/^host: //p')"
RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+crt-static" cargo build --release \
    -p files-sandbox --bin better-files-sandbox \
    --target "$RUST_HOST" --target-dir "$TARGET_DIR/static"
install -m 0755 "$TARGET_DIR/static/$RUST_HOST/release/better-files-sandbox" \
    "$BUILD_DIR/better-files-sandbox"
mkdir -p "$OUTPUT_DIR"
# Clear the packages a previous build left here. `verify-deb.sh` selects each
# package by a version-agnostic glob and fails when that glob matches more than
# one file, so a `dist/` still holding the previous version's `.deb` breaks the
# verifier rather than the build — a failure whose message names the package and
# not the stale file. Only the top-level package files and their sidecars go:
# the scratch subdirectories under `dist/` belong to other tools.
rm -f "$OUTPUT_DIR"/*.deb "$OUTPUT_DIR"/*.deb.sha256
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

# Every desktop package is the same shape — binaries, payload data, license
# notices, derived dependencies, checksum sidecar — and differs only in what
# goes into it. The caller fills these four arrays and calls make_package; each
# call resets them, so nothing leaks from one package into the next.
#
#   PACKAGE_BINARIES  built binary name -> installed path under the package root
#   PACKAGE_DATA      repository-relative source file -> installed path
#   PACKAGE_DEPENDS   extra runtime dependencies, added to the derived ones
#   PACKAGE_RECOMMENDS  a single Recommends field value, or empty
PACKAGE_BINARIES=()
PACKAGE_DATA=()
PACKAGE_DEPENDS=()
PACKAGE_RECOMMENDS=""
#   PACKAGE_DATA_ONLY  1 for a package that ships no binary at all
PACKAGE_DATA_ONLY=0
#   PACKAGE_ALWAYS_ON_UNITS  user units that run for every user, with no off
#                      switch: enabled globally and started at install, and
#                      stopped and disabled by a prerm on removal
PACKAGE_ALWAYS_ON_UNITS=""
#   PACKAGE_AUTOSTART_OVERRIDES  autostart file names whose Better OS override
#                      (a marked Hidden=true copy in a person's autostart
#                      directory) a postrm deletes on removal (ticket 88)
PACKAGE_AUTOSTART_OVERRIDES=""

# The marker line competitors.rs writes into an override; the postrm deletes
# only files carrying it.
AUTOSTART_OVERRIDE_MARK='X-BetterOS-HiddenBy=better-touchpad'

# The block a maintainer script uses to act for each person (see the top of
# packaging/maintainer/accounts.sh). The library (its header, accounts.sh,
# account-step.sh, and one fragment) is kept in a shell variable, never in a
# file: nothing in /tmp or $TMPDIR can be swapped for root to run, and a
# missing or full temporary directory cannot fail the script. It is built
# only for the actions in $4, and neither building it nor the call can fail
# the script. $1 the fragment's name under packaging/maintainer, $2 its
# header lines, $3 the call, $4 the case pattern of the actions that need it.
account_block() {
    local fragment="$1"
    local header="$2"
    local call="$3"
    local actions="$4"
    printf '\n# Acting for each person (packaging/maintainer/accounts.sh).\n'
    # shellcheck disable=SC2016 # expanded by the maintainer script
    printf 'case "${1:-}" in\n'
    printf '    %s)\n' "$actions"
    printf "        better_os_account_library=\"\$(cat <<'BETTER_OS_ACCOUNT_LIB'\n"
    printf "better_os_login_defs='/etc/login.defs'\n"
    printf "better_os_getent='getent'\n"
    printf "better_os_setpriv='setpriv'\n"
    printf "better_os_mounts='/proc/self/mounts'\n"
    printf "better_os_session_root='/run/user'\n"
    printf "better_os_step_seconds='30'\n"
    printf "better_os_total_seconds='120'\n"
    printf '%s\n' "$header"
    cat "$ROOT_DIR/packaging/maintainer/accounts.sh"
    cat "$ROOT_DIR/packaging/maintainer/account-step.sh"
    cat "$ROOT_DIR/packaging/maintainer/$fragment.sh"
    printf 'BETTER_OS_ACCOUNT_LIB\n'
    printf ')" || better_os_account_library=""\n'
    # shellcheck disable=SC2016 # expanded by the maintainer script
    printf '        if [ -n "$better_os_account_library" ]; then\n'
    # shellcheck disable=SC2016 # expanded by the maintainer script
    printf '            { eval "$better_os_account_library" && %s; } || true\n' "$call"
    printf '        fi\n'
    printf '        ;;\n'
    printf 'esac\n'
}

# A package whose window can hide another program's autostart entry gets a
# postrm built from packaging/maintainer/autostart-overrides.sh, which removes
# those overrides when the package is removed: nothing a component added
# outlives it.
write_autostart_override_postrm() {
    local staging_dir="$1"
    local header
    header="$(
        printf "better_os_override_mark='%s'\n" "$AUTOSTART_OVERRIDE_MARK"
        printf "better_os_override_files='%s'" "$PACKAGE_AUTOSTART_OVERRIDES"
    )"
    {
        printf '#!/bin/sh\nset -e\n'
        # shellcheck disable=SC2016 # expanded by the maintainer script
        account_block autostart-overrides "$header" 'better_os_forget_autostart_overrides "$1"' 'remove | purge'
    } > "$staging_dir/DEBIAN/postrm"
    chmod 0755 "$staging_dir/DEBIAN/postrm"
}
PACKAGE_SYSTEM_FRAGMENT=""
#   PACKAGE_APPARMOR_PROFILE  the name of an AppArmor profile the package ships
#                      under usr/lib/better-os/apparmor; its postinst installs
#                      and loads it where AppArmor reads it, its prerm and
#                      postrm unload and remove it (packaging/maintainer/
#                      apparmor-sandbox.sh, ticket 331, ADR 0049)
PACKAGE_APPARMOR_PROFILE=""
#   PACKAGE_ACTIVATION_NAME  a session bus name Better Defaults can make this
#                      package what the bus starts for (ADR 0041), with
#   PACKAGE_ACTIVATION_EXEC  the exact Exec= line it writes; the postrm built
#                      from packaging/maintainer/files-activation.sh removes
#                      that user-level file from every account on removal
PACKAGE_ACTIVATION_NAME=""
PACKAGE_ACTIVATION_EXEC=""

# A package Better Defaults can register for a bus name gets a postrm that
# removes the activation file it wrote, from every account, however the
# package is removed: nothing a component added outlives it (ADR 0041).
write_activation_postrm() {
    local staging_dir="$1"
    local header
    header="$(
        printf "better_os_activation_name='%s'\n" "$PACKAGE_ACTIVATION_NAME"
        printf "better_os_activation_exec='%s'" "$PACKAGE_ACTIVATION_EXEC"
    )"
    {
        printf '#!/bin/sh\nset -e\n'
        # shellcheck disable=SC2016 # expanded by the maintainer script
        account_block files-activation "$header" 'better_os_forget_activation_files "$1"' 'remove | purge'
    } > "$staging_dir/DEBIAN/postrm"
    chmod 0755 "$staging_dir/DEBIAN/postrm"
}
#   PACKAGE_DAEMON_HANDOFF  1 for better-manager: ships the privileged service
#                      handoff (ADR 0028) and the checksums of the service and
#                      adapter packages built beside it, and its postinst
#                      starts the handoff
PACKAGE_DAEMON_HANDOFF=0
#   PACKAGE_RELEASES_KEYBOARD  1 for better-manager: its prerm on removal
#                      gives a keyboard whose colour the System page set back
#                      to its firmware, gives the battery back the charge
#                      limit it had before Better OS, and forgets both choices
#                      (ADR 0034), so none outlives the page; the daemon
#                      package, which Better Manager only recommends, may stay
PACKAGE_RELEASES_KEYBOARD=0
#   PACKAGE_HANDOFF_RETRY  1 for better-shell-adapter: its postinst starts the
#                      handoff Better Manager installed, which is how a failed
#                      handoff is retried once Better Manager is current
PACKAGE_HANDOFF_RETRY=0
#   PACKAGE_BEFORE_REMOVAL_ACCOUNTS  1 for better-manager: Better Manager cannot
#                      remove itself, so its before-removal program is run by
#                      the maintainer scripts, as each person, when apt removes
#                      the package: prerm runs it, postinst abort-remove runs
#                      it with --undo, postrm deletes what it set aside
#                      (ticket 90, packaging/maintainer/before-removal-accounts.sh)
PACKAGE_BEFORE_REMOVAL_ACCOUNTS=0

reset_package_inputs() {
    PACKAGE_BINARIES=()
    PACKAGE_DATA=()
    PACKAGE_DEPENDS=()
    PACKAGE_RECOMMENDS=""
    PACKAGE_DATA_ONLY=0
    PACKAGE_ALWAYS_ON_UNITS=""
    PACKAGE_AUTOSTART_OVERRIDES=""
    PACKAGE_SYSTEM_FRAGMENT=""
    PACKAGE_APPARMOR_PROFILE=""
    PACKAGE_ACTIVATION_NAME=""
    PACKAGE_ACTIVATION_EXEC=""
    PACKAGE_DAEMON_HANDOFF=0
    PACKAGE_RELEASES_KEYBOARD=0
    PACKAGE_HANDOFF_RETRY=0
    PACKAGE_BEFORE_REMOVAL_ACCOUNTS=0
}

# Appends the before-removal fragment to the package's prerm, postinst, and
# postrm, creating each that does not exist yet.
add_before_removal_accounts() {
    local staging_dir="$1"
    local package_name="$2"
    local run_file="/run/better-os/$package_name-removal-run"
    local script header actions
    header="$(
        printf "better_os_before_removal_program='/usr/lib/better-os/before-removal/%s'\n" "$package_name"
        printf "better_os_before_removal_leftovers='%s'\n" \
            ".local/state/better-os/fixes-removal-undo.json .local/state/better-os/fixes-removal-undo.json.tmp .local/state/better-os/.fixes.json.tmp .local/state/better-os/fixes-location.json .local/state/better-os/fixes-location.json.tmp"
        printf "better_os_run_file='%s'" "$run_file"
    )"
    for script in prerm postinst postrm; do
        if [[ ! -f "$staging_dir/DEBIAN/$script" ]]; then
            printf '#!/bin/sh\nset -e\n' > "$staging_dir/DEBIAN/$script"
            chmod 0755 "$staging_dir/DEBIAN/$script"
        fi
        case "$script" in
            prerm) actions='remove' ;;
            postinst) actions='abort-remove' ;;
            postrm) actions='remove | purge' ;;
        esac
        {
            printf "\n# Ticket 90: what %s changed in the people's files goes back on removal.\n" "$package_name"
            account_block before-removal-accounts "$header" "better_os_before_removal_$script \"\$1\"" "$actions"
        } >> "$staging_dir/DEBIAN/$script"
    done
    # The prerm's first action, before any other fragment can fail: an older
    # removal's stamp goes, so an abort-remove can only ever read this run's.
    if [[ "$(sed -n 2p "$staging_dir/DEBIAN/prerm")" != "set -e" ]]; then
        printf 'The %s prerm does not start with set -e\n' "$package_name" >&2
        exit 1
    fi
    {
        sed -n 1,2p "$staging_dir/DEBIAN/prerm"
        printf '# Ticket 90: no stamp of an older removal outlives this one.\n'
        printf 'if [ "${1:-}" = remove ]; then rm -f %s 2>/dev/null || true; fi\n' "$run_file"
        sed -n '3,$p' "$staging_dir/DEBIAN/prerm"
    } > "$staging_dir/DEBIAN/prerm.new"
    mv "$staging_dir/DEBIAN/prerm.new" "$staging_dir/DEBIAN/prerm"
    chmod 0755 "$staging_dir/DEBIAN/prerm"
    # /run/better-os exists from boot, so a running Better Manager can watch
    # it for a removal's stamp (ticket 90).
    printf 'if [ "${1:-}" = configure ]; then systemd-tmpfiles --create %s >/dev/null 2>&1 || true; fi\n' \
        "/usr/lib/tmpfiles.d/$package_name.conf" >> "$staging_dir/DEBIAN/postinst"
}

# The prerm lines that give the keyboard back when the page that set its
# colour is removed (ADR 0034). The privileged service does the work: it is
# root under dpkg, and the same code runs at its own removal.
add_keyboard_release() {
    local staging_dir="$1"
    if [[ ! -f "$staging_dir/DEBIAN/prerm" ]]; then
        printf '#!/bin/sh\nset -e\n' > "$staging_dir/DEBIAN/prerm"
        chmod 0755 "$staging_dir/DEBIAN/prerm"
    fi
    {
        printf '\n# ADR 0034: the keyboard and the charge limit go back with the page that set them.\n'
        # shellcheck disable=SC2016 # expanded by the maintainer script
        printf 'if [ "$1" = remove ] && [ -x /usr/libexec/better-manager-daemon ]; then\n    /usr/libexec/better-manager-daemon --release-hardware || true\nfi\n'
    } >> "$staging_dir/DEBIAN/prerm"
}

# The GPUI toolkit dlopens fontconfig and the Wayland client libraries, so they
# are not in the derived shared-library list and have to be named. A package
# with no window ships none of them; see make_daemon_package and better-storage.
GRAPHICS_DEPENDS='libfontconfig1, libwayland-client0, libwayland-egl1, libwayland-cursor0'

# Every window asks GTK 4 (and libadwaita, which GNOME's own applications use)
# to draw its frame, shadow, and window buttons, loading them at run time
# (ticket 108). Recommended rather than required: without them the window draws
# Adwaita's frame itself.
FRAME_RECOMMENDS='libgtk-4-1, libadwaita-1-0'

# A package that ships systemd user units gets a preinst and a postinst built
# from packaging/maintainer/user-units.sh (ticket 105). After an upgrade, by
# Better Manager or by apt, the postinst restarts each logged-in person's
# running units so none of them keeps running the old program, and enables a
# unit that is new in this version for a person who had the component on.
# A package with an always-on unit (ADR 0018) also gets a prerm, which stops
# and disables its units for everyone on removal.
write_user_unit_scripts() {
    local staging_dir="$1"
    local package_name="$2"
    local units="$3"
    local always_on="${4:-}"
    local script
    local scripts=(preinst postinst)
    if [[ -n "$always_on" ]]; then
        scripts+=(prerm)
    fi
    for script in "${scripts[@]}"; do
        {
            printf '#!/bin/sh\nset -e\n\n'
            printf "better_os_package='%s'\n" "$package_name"
            printf "better_os_user_units='%s'\n" "$units"
            printf "better_os_always_on_units='%s'\n" "$always_on"
            printf "better_os_unit_dir='/usr/lib/systemd/user'\n"
            printf "better_os_run_user_root='/run/user'\n"
            printf "better_os_state_dir='/run/better-os/upgrade'\n"
            printf "better_os_path='/usr/sbin:/usr/bin:/sbin:/bin'\n"
            printf "better_os_cgroup_file='/proc/self/cgroup'\n\n"
            cat "$ROOT_DIR/packaging/maintainer/user-units.sh"
            printf '\n'
            case "$script" in
                preinst)
                    # shellcheck disable=SC2016 # expanded by the maintainer script
                    printf 'better_os_user_units_before_upgrade "$1" || true\n'
                    ;;
                postinst)
                    # shellcheck disable=SC2016 # expanded by the maintainer script
                    printf 'better_os_user_units_postinst "$@" || true\n'
                    ;;
                prerm)
                    # shellcheck disable=SC2016 # expanded by the maintainer script
                    printf 'better_os_user_units_prerm "$@" || true\n'
                    ;;
            esac
        } > "$staging_dir/DEBIAN/$script"
        chmod 0755 "$staging_dir/DEBIAN/$script"
    done
}

# Appends the AppArmor fragment to the package's postinst, prerm and postrm.
write_apparmor_fragment() {
    local staging_dir="$1"
    local profile="$2"
    local script path
    for script in postinst prerm postrm; do
        path="$staging_dir/DEBIAN/$script"
        if [[ ! -f "$path" ]]; then
            printf '#!/bin/sh\nset -e\n' > "$path"
            chmod 0755 "$path"
        fi
        {
            printf '\n# Ticket 331, ADR 0049: the sandbox launcher'"'"'s AppArmor profile.\n'
            printf "better_os_apparmor_source='/usr/lib/better-os/apparmor/%s'\n" "$profile"
            printf "better_os_apparmor_profile='/etc/apparmor.d/%s'\n" "$profile"
            printf "better_os_apparmor_cache='/var/cache/apparmor'\n"
            printf "better_os_apparmor_name='%s'\n" "$profile"
            printf "better_os_apparmor_disabled='/etc/apparmor.d/disable/%s'\n" "$profile"
            printf "better_os_apparmor_parser='apparmor_parser'\n"
            printf "better_os_aa_enabled='aa-enabled'\n\n"
            cat "$ROOT_DIR/packaging/maintainer/apparmor-sandbox.sh"
            printf '\n'
            # shellcheck disable=SC2016 # expanded by the maintainer script
            printf 'better_os_apparmor_%s "$@" || true\n' "$script"
        } >> "$path"
    done
}

# Append a package's system-service half to its maintainer scripts. Only
# better-touchpad has one today, the scroll pass-through: the fragment
# (packaging/maintainer/touchpad-scroll.sh) defines better_os_scroll_postinst,
# _prerm, and _postrm, and the header below is its. A script the user-unit half
# already wrote keeps what it has, and the fragment runs after it.
write_system_fragment() {
    local staging_dir="$1"
    local fragment="$2"
    local function_name="better_os_scroll"
    local script path
    for script in postinst prerm postrm; do
        path="$staging_dir/DEBIAN/$script"
        if [[ ! -f "$path" ]]; then
            printf '#!/bin/sh\nset -e\n' > "$path"
            chmod 0755 "$path"
        fi
        {
            printf '\n'
            printf "better_os_scroll_libexec='/usr/libexec/better-touchpad-scrolld'\n"
            printf "better_os_scroll_state='/var/lib/better-touchpad-scroll'\n"
            printf "better_os_scroll_user='_better-touchpad-scroll'\n"
            printf "better_os_scroll_reconnect='/run/better-os/touchpad-scroll-reconnect'\n\n"
            cat "$ROOT_DIR/packaging/maintainer/$fragment.sh"
            printf '\n'
            # shellcheck disable=SC2016 # expanded by the maintainer script
            printf '%s_%s "$@" || true\n' "$function_name" "$script"
        } >> "$path"
    done
}

# ADR 0028: a privileged service of 0.2.12 or older cannot install its own
# successor, so the Better Manager it installs does. The checksums are those of
# the packages this run built for the same release and architecture, so only
# those exact files are ever handed over.
add_daemon_handoff() {
    local staging_dir="$1"
    local name sidecar
    mkdir -p "$staging_dir/usr/libexec/better-os" "$staging_dir/usr/lib/better-os/daemon-handoff"
    install -m 0755 "$ROOT_DIR/packaging/maintainer/daemon-handoff.sh" \
        "$staging_dir/usr/libexec/better-os/daemon-handoff"
    : > "$staging_dir/usr/lib/better-os/daemon-handoff/packages"
    for name in better-manager-daemon better-shell-adapter; do
        sidecar="$OUTPUT_DIR/${name}_${VERSION}_${RELEASE_TARGET}_${ARCH}.deb.sha256"
        if [[ ! -f "$sidecar" ]]; then
            printf 'The handoff needs %s built first\n' "$name" >&2
            exit 1
        fi
        cat "$sidecar" >> "$staging_dir/usr/lib/better-os/daemon-handoff/packages"
    done
    chmod 0644 "$staging_dir/usr/lib/better-os/daemon-handoff/packages"
    add_handoff_hook "$staging_dir"
}

# The postinst line that starts the handoff, if Better Manager installed it.
add_handoff_hook() {
    local staging_dir="$1"
    if [[ ! -f "$staging_dir/DEBIAN/postinst" ]]; then
        printf '#!/bin/sh\nset -e\n\n' > "$staging_dir/DEBIAN/postinst"
        chmod 0755 "$staging_dir/DEBIAN/postinst"
    fi
    {
        printf '\n# ADR 0028: hand a staged privileged service to a unit of its own.\n'
        # shellcheck disable=SC2016 # expanded by the maintainer script
        printf 'if [ "$1" = configure ] && [ -x /usr/libexec/better-os/daemon-handoff ]; then\n    /usr/libexec/better-os/daemon-handoff start || true\nfi\n'
    } >> "$staging_dir/DEBIAN/postinst"
}

make_package() {
    local package_name="$1"
    local description="$2"
    local description_body="$3"
    local staging_dir="$WORK_DIR/$package_name"
    local dependency_control_dir="$WORK_DIR/$package_name-deps"
    local deb_filename="${package_name}_${VERSION}_${RELEASE_TARGET}_${ARCH}.deb"
    local deb_path="$OUTPUT_DIR/$deb_filename"
    local shlib_dependencies
    local runtime_dependencies
    local entry binary_name installed_path source_path
    local scanned_binaries=()

    if ((${#PACKAGE_BINARIES[@]} == 0)) && ((PACKAGE_DATA_ONLY == 0)); then
        printf 'No binaries declared for %s\n' "$package_name" >&2
        exit 1
    fi

    mkdir -p "$staging_dir/DEBIAN" "$staging_dir/usr/share/doc/$package_name"

    for entry in ${PACKAGE_BINARIES[@]+"${PACKAGE_BINARIES[@]}"}; do
        binary_name="${entry%%:*}"
        installed_path="${entry#*:}"
        if [[ ! -x "$BUILD_DIR/$binary_name" ]]; then
            printf 'Missing release binary: %s\n' "$BUILD_DIR/$binary_name" >&2
            exit 1
        fi
        mkdir -p "$staging_dir/$(dirname "$installed_path")"
        install -m 0755 "$BUILD_DIR/$binary_name" "$staging_dir/$installed_path"
        scanned_binaries+=("$staging_dir/$installed_path")
    done

    for entry in ${PACKAGE_DATA[@]+"${PACKAGE_DATA[@]}"}; do
        source_path="${entry%%:*}"
        installed_path="${entry#*:}"
        if [[ ! -f "$ROOT_DIR/$source_path" ]]; then
            printf 'Missing packaging data file: %s\n' "$ROOT_DIR/$source_path" >&2
            exit 1
        fi
        mkdir -p "$staging_dir/$(dirname "$installed_path")"
        install -m 0644 "$ROOT_DIR/$source_path" "$staging_dir/$installed_path"
    done

    install -m 0644 "$ROOT_DIR/LICENSE" "$staging_dir/usr/share/doc/$package_name/copyright"
    install -m 0644 "$ROOT_DIR/docs/third-party-licenses.md" \
        "$staging_dir/usr/share/doc/$package_name/THIRD-PARTY-LICENSES.md"

    # A package with no binary links nothing, so there is nothing for
    # dpkg-shlibdeps to scan and its dependencies are only the declared ones.
    if ((${#scanned_binaries[@]} == 0)); then
        shlib_dependencies=""
    else
        mkdir -p "$dependency_control_dir/debian"
        printf '%s\n' \
            'Source: better-os-packaging' \
            'Section: utils' \
            'Priority: optional' \
            "Maintainer: $MAINTAINER" \
            'Package: '"$package_name" \
            'Architecture: any' \
            'Depends: ${shlibs:Depends}' \
            'Description: Better OS packaging dependency scan' \
            ' Internal control file used to derive shared-library dependencies.' \
            > "$dependency_control_dir/debian/control"

        # Every binary in the package is scanned, not just the first one: a package
        # whose service links something its window does not would otherwise ship a
        # dependency nobody declared.
        shlib_dependencies="$(
            cd "$dependency_control_dir"
            dpkg-shlibdeps -O "${scanned_binaries[@]}" |
                sed -n 's/^shlibs:Depends=//p'
        )"
        if [[ -z "$shlib_dependencies" ]]; then
            printf 'Could not derive shared-library dependencies for %s\n' "$package_name" >&2
            exit 1
        fi
    fi

    local declared_dependencies="$shlib_dependencies"
    for entry in ${PACKAGE_DEPENDS[@]+"${PACKAGE_DEPENDS[@]}"}; do
        declared_dependencies="$declared_dependencies, $entry"
    done

    runtime_dependencies="$(
        printf '%s\n' "$declared_dependencies" |
            tr ',' '\n' |
            sed 's/^[[:space:]]*//; s/[[:space:]]*$//' |
            awk 'NF && !seen[$0]++ { if (out) out = out ", "; out = out $0 } END { print out }'
    )"

    printf '%s\n' \
        "Package: $package_name" \
        "Version: $VERSION" \
        'Section: utils' \
        'Priority: optional' \
        'Architecture: '"$ARCH" \
        "Maintainer: $MAINTAINER" \
        > "$staging_dir/DEBIAN/control"
    if [[ -n "$runtime_dependencies" ]]; then
        printf 'Depends: %s\n' "$runtime_dependencies" >> "$staging_dir/DEBIAN/control"
    fi
    # Recommends, not Depends: the manager still runs without the privileged
    # service, it just reports that it cannot apply changes instead of
    # pretending to.
    local recommends="$PACKAGE_RECOMMENDS"
    if [[ " ${PACKAGE_DEPENDS[*]+"${PACKAGE_DEPENDS[*]}"} " == *"$GRAPHICS_DEPENDS"* ]]; then
        recommends="${recommends:+$recommends, }$FRAME_RECOMMENDS"
    fi
    if [[ -n "$recommends" ]]; then
        printf 'Recommends: %s\n' "$recommends" >> "$staging_dir/DEBIAN/control"
    fi
    printf '%s\n' \
        "Description: $description" \
        " $description_body" \
        >> "$staging_dir/DEBIAN/control"

    local user_units=()
    for entry in ${PACKAGE_DATA[@]+"${PACKAGE_DATA[@]}"}; do
        installed_path="${entry#*:}"
        case "$installed_path" in
            # Services only: a target is started by whoever needs it, and a
            # drop-in (a .service.d/ file) belongs to another package's unit.
            usr/lib/systemd/user/*.service) user_units+=("${installed_path##*/}") ;;
        esac
    done
    if ((${#user_units[@]} > 0)); then
        # Sorted bytewise so the list does not depend on the build machine's
        # locale; verify-deb.sh compares against the same order.
        local sorted_units
        sorted_units="$(printf '%s
' "${user_units[@]}" | LC_ALL=C sort | paste -sd' ' -)"
        write_user_unit_scripts "$staging_dir" "$package_name" "$sorted_units" \
            "$PACKAGE_ALWAYS_ON_UNITS"
    fi
    if [[ -n "$PACKAGE_AUTOSTART_OVERRIDES" ]]; then
        write_autostart_override_postrm "$staging_dir"
    fi
    if [[ -n "$PACKAGE_ACTIVATION_NAME" ]]; then
        write_activation_postrm "$staging_dir"
    fi
    if [[ -n "$PACKAGE_SYSTEM_FRAGMENT" ]]; then
        write_system_fragment "$staging_dir" "$PACKAGE_SYSTEM_FRAGMENT"
    fi
    if [[ -n "$PACKAGE_APPARMOR_PROFILE" ]]; then
        write_apparmor_fragment "$staging_dir" "$PACKAGE_APPARMOR_PROFILE"
    fi

    if ((PACKAGE_DAEMON_HANDOFF == 1)); then
        add_daemon_handoff "$staging_dir"
    fi
    if ((PACKAGE_RELEASES_KEYBOARD == 1)); then
        add_keyboard_release "$staging_dir"
    fi
    if ((PACKAGE_HANDOFF_RETRY == 1)); then
        add_handoff_hook "$staging_dir"
    fi
    if ((PACKAGE_BEFORE_REMOVAL_ACCOUNTS == 1)); then
        add_before_removal_accounts "$staging_dir" "$package_name"
    fi

    add_installed_size "$staging_dir"
    dpkg-deb --build --root-owner-group "$staging_dir" "$deb_path" >/dev/null
    (
        cd "$OUTPUT_DIR"
        sha256sum "$deb_filename"
    ) > "$deb_path.sha256"
    printf 'Built %s (%s, %s)\n' "$deb_path" "$VERSION" "$ARCH"
    printf 'Depends: %s\n' "$runtime_dependencies"
    reset_package_inputs
}

# The privileged service ships separately from the desktop applications. It is
# the only component that changes the system, so it gets its own package to
# review, version, and roll back on its own terms.
make_daemon_package() {
    local package_name="better-manager-daemon"
    local binary_name="better-manager-daemon"
    local staging_dir="$WORK_DIR/$package_name"
    local dependency_control_dir="$WORK_DIR/$package_name-deps"
    local binary_path="$BUILD_DIR/$binary_name"
    local deb_filename="${package_name}_${VERSION}_${RELEASE_TARGET}_${ARCH}.deb"
    local deb_path="$OUTPUT_DIR/$deb_filename"
    local shlib_dependencies
    local runtime_dependencies

    if [[ ! -x "$binary_path" ]]; then
        printf 'Missing release binary: %s\n' "$binary_path" >&2
        exit 1
    fi

    mkdir -p \
        "$staging_dir/DEBIAN" \
        "$staging_dir/usr/libexec" \
        "$staging_dir/usr/lib/systemd/system" \
        "$staging_dir/usr/lib/systemd/system-sleep" \
        "$staging_dir/usr/share/dbus-1/system-services" \
        "$staging_dir/usr/share/dbus-1/system.d" \
        "$staging_dir/usr/share/polkit-1/actions" \
        "$staging_dir/usr/share/doc/$package_name"

    # /usr/libexec, not /usr/bin: this is started by D-Bus, not by a person.
    install -m 0755 "$binary_path" "$staging_dir/usr/libexec/$binary_name"
    install -m 0644 "$ROOT_DIR/packaging/daemon/better-manager-daemon.service" \
        "$staging_dir/usr/lib/systemd/system/better-manager-daemon.service"
    # Ticket 86: writes the charge limit the person chose back at boot.
    install -m 0644 "$ROOT_DIR/packaging/daemon/better-hardware-restore.service" \
        "$staging_dir/usr/lib/systemd/system/better-hardware-restore.service"
    # Ticket 140 (ADR 0033): watches for the login screen once per boot.
    install -m 0644 "$ROOT_DIR/packaging/daemon/better-greeter-watch.service" \
        "$staging_dir/usr/lib/systemd/system/better-greeter-watch.service"
    # Ticket 101 (ADR 0046): the USB-C recovery after sleep. systemd 255 runs
    # hooks only from /usr/lib/systemd/system-sleep, so the package ships it
    # and it does nothing until the person turns the fix on in Fixes.
    install -m 0755 "$ROOT_DIR/packaging/daemon/better-os-usb-recovery" \
        "$staging_dir/usr/lib/systemd/system-sleep/better-os-usb-recovery"
    install -m 0644 "$ROOT_DIR/packaging/daemon/org.betteros.Manager1.service" \
        "$staging_dir/usr/share/dbus-1/system-services/org.betteros.Manager1.service"
    install -m 0644 "$ROOT_DIR/packaging/daemon/org.betteros.Manager1.conf" \
        "$staging_dir/usr/share/dbus-1/system.d/org.betteros.Manager1.conf"
    install -m 0644 "$ROOT_DIR/packaging/daemon/org.betteros.manager.policy" \
        "$staging_dir/usr/share/polkit-1/actions/org.betteros.manager.policy"
    install -m 0644 "$ROOT_DIR/LICENSE" "$staging_dir/usr/share/doc/$package_name/copyright"
    install -m 0644 "$ROOT_DIR/docs/third-party-licenses.md" \
        "$staging_dir/usr/share/doc/$package_name/THIRD-PARTY-LICENSES.md"

    mkdir -p "$dependency_control_dir/debian"
    printf '%s\n' \
        'Source: better-os-packaging' \
        'Section: admin' \
        'Priority: optional' \
        "Maintainer: $MAINTAINER" \
        'Package: '"$package_name" \
        'Architecture: any' \
        'Depends: ${shlibs:Depends}' \
        'Description: Better OS packaging dependency scan' \
        ' Internal control file used to derive shared-library dependencies.' \
        > "$dependency_control_dir/debian/control"

    shlib_dependencies="$(
        cd "$dependency_control_dir"
        dpkg-shlibdeps -O "$staging_dir/usr/libexec/$binary_name" |
            sed -n 's/^shlibs:Depends=//p'
    )"
    if [[ -z "$shlib_dependencies" ]]; then
        printf 'Could not derive shared-library dependencies for %s\n' "$package_name" >&2
        exit 1
    fi

    # The daemon needs no graphics libraries. What it does need is the policy
    # and transport it is authorized through, and the package manager it drives.
    runtime_dependencies="$(
        printf '%s\n' "$shlib_dependencies, dbus, policykit-1 | polkitd, apt, dpkg" |
            tr ',' '\n' |
            sed 's/^[[:space:]]*//; s/[[:space:]]*$//' |
            awk 'NF && !seen[$0]++ { if (out) out = out ", "; out = out $0 } END { print out }'
    )"

    printf '%s\n' \
        "Package: $package_name" \
        "Version: $VERSION" \
        'Section: admin' \
        'Priority: optional' \
        'Architecture: '"$ARCH" \
        "Maintainer: $MAINTAINER" \
        "Depends: $runtime_dependencies" \
        'Description: Better OS privileged component transaction service' \
        ' D-Bus system service that applies Better OS component transactions' \
        ' through local APT, authorized by polkit. It revalidates every plan' \
        ' against this host before acting on it.' \
        > "$staging_dir/DEBIAN/control"

    {
        printf '#!/bin/sh\nset -e\n\n'
        printf "better_os_daemon_busy='/run/better-os/daemon-busy'\n\n"
        cat "$ROOT_DIR/packaging/maintainer/daemon.sh"
        cat "$ROOT_DIR/packaging/maintainer/greeter-watch.sh"
        cat <<'POSTINST'

# True when this script runs inside the daemon's own unit: Better Manager is
# updating or removing the daemon itself, through the daemon. Stopping or
# restarting the unit from here would kill the dpkg run that is executing this
# script, half way through the transaction (ticket 105). The daemon instead
# finishes the transaction, records it, and exits a few seconds later because
# its program was replaced; D-Bus starts the new one on the next request.
inside_daemon_unit() {
    grep -q '/better-manager-daemon\.service$' /proc/self/cgroup 2>/dev/null
}

if [ "$1" = "configure" ]; then
    install -d -m 0755 -o root -g root /var/lib/better-os
    install -d -m 0755 -o root -g root /var/lib/better-os/transactions
    install -d -m 0755 -o root -g root /var/lib/better-os/rollback
    install -d -m 0755 -o root -g root /var/lib/better-os/installed
    install -d -m 0755 -o root -g root /var/cache/better-os
    install -d -m 0755 -o root -g root /var/cache/better-os/archives

    # Pick up the new unit and bus policy. Failure here is not fatal: the
    # daemon is D-Bus activated and will be started correctly after the next
    # reload or reboot.
    if [ -d /run/systemd/system ]; then
        systemctl daemon-reload >/dev/null 2>&1 || true
    fi
    # The boot-time charge limit (ticket 86) is enabled, never started here:
    # it writes only a limit the person chose, and it has nothing to write
    # until they do (its unit has ConditionPathExists on the stored choice).
    if command -v deb-systemd-helper >/dev/null 2>&1; then
        deb-systemd-helper enable better-hardware-restore.service >/dev/null 2>&1 || true
    elif [ -d /run/systemd/system ]; then
        systemctl enable better-hardware-restore.service >/dev/null 2>&1 || true
    fi
    # The login screen watch (ADR 0033) is enabled, never started here: it
    # watches a boot from its start, and this boot has a desktop already. An
    # upgrade keeps an administrator's disable.
    better_os_greeter_watch_configure "${2:-}"
    if command -v dbus-send >/dev/null 2>&1; then
        dbus-send --system --type=method_call --dest=org.freedesktop.DBus \
            /org/freedesktop/DBus org.freedesktop.DBus.ReloadConfig \
            >/dev/null 2>&1 || true
    fi

    # An upgrade from outside Better Manager (apt, Software Updater,
    # unattended upgrades) restarts a daemon that is running, so the old
    # program does not linger next to the new files. A daemon that is not
    # running stays stopped; D-Bus starts it when it is needed. A daemon in
    # the middle of a transaction is not restarted: apt can get in between two
    # steps of a plan, and restarting would cut the plan in half. That daemon
    # finishes and leaves on its own within seconds, because its program was
    # replaced.
    if [ -n "${2:-}" ] && [ -d /run/systemd/system ] && ! inside_daemon_unit \
        && ! better_os_daemon_transaction_in_progress; then
        if command -v deb-systemd-invoke >/dev/null 2>&1; then
            deb-systemd-invoke try-restart better-manager-daemon.service >/dev/null 2>&1 || true
        else
            systemctl try-restart better-manager-daemon.service >/dev/null 2>&1 || true
        fi
    fi
fi
POSTINST
    } > "$staging_dir/DEBIAN/postinst"

    cat > "$staging_dir/DEBIAN/prerm" <<'PRERM'
#!/bin/sh
set -e

# See the postinst: never stop the unit this script is running inside.
inside_daemon_unit() {
    grep -q '/better-manager-daemon\.service$' /proc/self/cgroup 2>/dev/null
}

# On an upgrade the running daemon is left alone: the postinst restarts it
# once the new program is in place. Removal stops it.
case "$1" in
    remove | deconfigure)
        if [ -d /run/systemd/system ] && ! inside_daemon_unit; then
            systemctl stop better-manager-daemon.service >/dev/null 2>&1 || true
        fi
        ;;
esac
PRERM
    cat "$ROOT_DIR/packaging/maintainer/greeter-watch.sh" >> "$staging_dir/DEBIAN/prerm"
    cat >> "$staging_dir/DEBIAN/prerm" <<'PRERM'

# Removal takes the boot-time charge limit's enablement with it (AGENTS.md:
# nothing a component installed outlives it). It also takes every
# /etc/fstab line and udev rule the drive choices wrote (ADR 0032, ticket
# 127): the program stops their mounts and removes only its own block and
# its own rules file, and never fails the removal.
if [ "$1" = "remove" ]; then
    if [ -x /usr/libexec/better-manager-daemon ]; then
        /usr/libexec/better-manager-daemon --remove-drive-entries || true
        # ADR 0034: a keyboard whose colour Better OS set goes back to its
        # firmware's own lighting, and the battery to the charge limit it had
        # before Better OS. Nothing is touched when nothing was set.
        /usr/libexec/better-manager-daemon --release-hardware || true
    fi
    if command -v deb-systemd-helper >/dev/null 2>&1; then
        deb-systemd-helper disable better-hardware-restore.service >/dev/null 2>&1 || true
    elif [ -d /run/systemd/system ]; then
        systemctl disable better-hardware-restore.service >/dev/null 2>&1 || true
    fi
    # The login screen watch's enablement goes too (ADR 0033).
    better_os_greeter_watch_disable
fi
PRERM

    cat > "$staging_dir/DEBIAN/postrm" <<'POSTRM'
#!/bin/sh
set -e

# Removing the package takes the login screen watch's records and its
# setting with it (ADR 0033, ticket 140): they describe a watch that is gone,
# and the person ticked nothing to keep them.
if [ "$1" = "remove" ] || [ "$1" = "purge" ]; then
    rm -rf /var/lib/better-os/boot-watch
    # The keyboard colour and the charge limit (ADR 0034): the prerm gave
    # both back, so the choices and the limit recorded before Better OS go
    # too, and the boot-time restore finds nothing to write.
    rm -f /var/lib/better-os/keyboard-lighting.json \
        /var/lib/better-os/hardware.json /var/lib/better-os/hardware-before.json
    # The USB-C recovery's choices (ADR 0046): the sleep hook went with the
    # package, and what it was told to do goes too.
    rm -f /var/lib/better-os/usb-recovery.json /run/better-os/usb-recovery.json
fi

if [ "$1" = "purge" ]; then
    # Transaction history, cached packages, and the stored charge limit
    # (/var/lib/better-os/hardware.json) are only meaningful to this service,
    # so a purge takes them with it.
    rm -rf /var/lib/better-os /var/cache/better-os
    if command -v deb-systemd-helper >/dev/null 2>&1; then
        deb-systemd-helper purge better-hardware-restore.service >/dev/null 2>&1 || true
        deb-systemd-helper purge better-greeter-watch.service >/dev/null 2>&1 || true
    fi
fi

if [ -d /run/systemd/system ]; then
    systemctl daemon-reload >/dev/null 2>&1 || true
fi
POSTRM

    chmod 0755 \
        "$staging_dir/DEBIAN/postinst" \
        "$staging_dir/DEBIAN/prerm" \
        "$staging_dir/DEBIAN/postrm"

    add_installed_size "$staging_dir"
    dpkg-deb --build --root-owner-group "$staging_dir" "$deb_path" >/dev/null
    (
        cd "$OUTPUT_DIR"
        sha256sum "$deb_filename"
    ) > "$deb_path.sha256"
    printf 'Built %s (%s, %s)\n' "$deb_path" "$VERSION" "$ARCH"
    printf 'Depends: %s\n' "$runtime_dependencies"
}

SHELL_ADAPTER_UUID="shell-adapter@betteros.org"

# The privileged service and the shell adapter are built before Better
# Manager, whose handoff (ADR 0028) carries their checksums.
make_daemon_package

# The shared Better OS GNOME Shell extension (ADR 0018): three files and no
# binary. It relays only while the service that decides owns its bus name, so
# installing it alone changes nothing about the desktop. Every component that
# needs a relay recommends it; Better Manager does now. It is not a catalog
# component, so it has no manifest, no record, and no user unit.
PACKAGE_DATA_ONLY=1
PACKAGE_DATA=(
    "adapters/gnome-shell-adapter/metadata.json:usr/share/gnome-shell/extensions/$SHELL_ADAPTER_UUID/metadata.json"
    "adapters/gnome-shell-adapter/extension.js:usr/share/gnome-shell/extensions/$SHELL_ADAPTER_UUID/extension.js"
    "adapters/gnome-shell-adapter/org.betteros.ShellAdapter1.WindowAttention.xml:usr/share/gnome-shell/extensions/$SHELL_ADAPTER_UUID/org.betteros.ShellAdapter1.WindowAttention.xml"
)
PACKAGE_RECOMMENDS="gnome-shell"
PACKAGE_HANDOFF_RETRY=1
make_package better-shell-adapter \
    'Better OS GNOME Shell adapter extension' \
    'Relays a few GNOME Shell events and shell actions to Better OS services, only while they run.'

# Every package with a window ships its own scalable icon into the hicolor
# theme under the name its desktop entry asks for. A theme name with no file
# behind it draws a blank tile in the applications grid, which is what every
# entry did before these icons existed. They are installed per package rather
# than from one shared icon package so that removing a component takes its icon
# with it and no package depends on another to draw itself.
# /usr/bin/better-manager stays the window, because that is the name the
# desktop entry, the component manifest, and every published package already
# use. The command line ships beside it as better-manager-cli, following
# better-monitor. Before ticket 49 it shipped nowhere at all, and the window
# answered `better-manager catalog status` by opening a window and never
# exiting, which is what the field report described as a hang.
#
# The window attention service ships here, not in better-shell-adapter, because
# Better Manager enables and starts a component's user units from its own
# record (manager-core's user unit pass), and better-shell-adapter is a
# dependency package with no record of its own: a unit there would never be
# enabled by anything. Its page is Better Manager's, so the service lives with
# the window that sets it (ADR 0018).
PACKAGE_BINARIES=(
    "manager-gui:usr/bin/better-manager"
    "manager-cli:usr/bin/better-manager-cli"
    "better-window-attention:usr/libexec/better-window-attention"
    "better-manager-before-removal:usr/lib/better-os/before-removal/better-manager"
)
PACKAGE_DATA=(
    "packaging/manager/io.betteros.Manager.desktop:usr/share/applications/io.betteros.Manager.desktop"
    "packaging/icons/better-manager.svg:usr/share/icons/hicolor/scalable/apps/better-manager.svg"
    "packaging/manager/better-window-attention.service:usr/lib/systemd/user/better-window-attention.service"
    "packaging/manager/org.betteros.WindowAttention1.service:usr/share/dbus-1/services/org.betteros.WindowAttention1.service"
    "packaging/manager/better-manager.tmpfiles:usr/lib/tmpfiles.d/better-manager.conf"
    # dconf's default profile (user-db:user), which D-Bus activation names
    # after a Better OS session for as long as the session bus lives; here
    # and not in better-os-session, so it never leaves before the session
    # does (ticket 203).
    "packaging/manager/betteros-default.dconf-profile:usr/share/dconf/profile/betteros-default"
)
# libsecret-tools is a desktop helper Better OS installs with the manager so
# that everyday tools work without the person hunting for a package: its
# `secret-tool` is how other programs read a key from the GNOME keyring (for
# example Claude Desktop importing Chrome's cookies, which asks the person to
# install it otherwise). A Depends, not a Recommends, because Better Manager
# installs with --no-install-recommends.
#
# better-shell-adapter is a Recommends and not a Depends. Better Manager
# updates itself through the privileged service; from ADR 0018 on, the
# manifest names the adapter as a companion of the manager's artifact and the
# service installs both in one APT transaction. A privileged service or a
# manager from before that installs the manager's .deb alone, and the adapter
# is in no APT source, so a Depends would make that update fail. install.sh
# installs it beside the manager too.
PACKAGE_DEPENDS=("$GRAPHICS_DEPENDS" "libsecret-tools")
PACKAGE_RECOMMENDS="better-manager-daemon (= $VERSION), better-shell-adapter (= $VERSION)"
# The window attention service runs for everyone: installing the package
# enables it for every user and starts it for everyone logged in, and removing
# it stops and disables it, so nothing it started outlives it.
PACKAGE_ALWAYS_ON_UNITS="better-window-attention.service"
PACKAGE_DAEMON_HANDOFF=1
PACKAGE_RELEASES_KEYBOARD=1
# Removing Better Manager undoes every fix it applied that has an undo
# (ticket 90); apt is the only way it is removed.
PACKAGE_BEFORE_REMOVAL_ACCOUNTS=1
make_package better-manager \
    'Better OS manager desktop application' \
    'Better OS desktop application built with the shared manager and monitor contracts.'


# The window, the session service, and the command line are one component and
# one version: the CLI speaks the service's own IPC contract, so shipping them
# apart would let a user hold two halves that disagree.
#
# /usr/bin/better-monitor stays the window, because that is what the published
# v0.1.0 package installed and what the manifest declares. The command line's
# cargo binary is also called better-monitor, so it is installed as
# better-monitor-cli, which is the name its --help and its errors print. The
# window refuses the command line's arguments and names better-monitor-cli.
#
# The taskbar item (ticket 97) is in the same package for the same reason: it
# is a client of the same service. It is a user unit of its own, enabled and
# disabled with the component by Better Manager, so an update restarts it and
# disabling Better Monitor stops it; the window asks for its bus name and the
# activation file starts it through that unit. Asking for org.betteros.Monitor1
# starts the service the same way when its unit is not running yet.
PACKAGE_BINARIES=(
    "monitor-gui:usr/bin/better-monitor"
    "better-monitor-service:usr/bin/better-monitor-service"
    "better-monitor:usr/bin/better-monitor-cli"
    "better-monitor-tray:usr/bin/better-monitor-tray"
)
PACKAGE_DATA=(
    "packaging/monitor/better-monitor.service:usr/lib/systemd/user/better-monitor.service"
    "packaging/monitor/org.betteros.Monitor1.service:usr/share/dbus-1/services/org.betteros.Monitor1.service"
    "packaging/monitor/better-monitor-tray.service:usr/lib/systemd/user/better-monitor-tray.service"
    "packaging/monitor/org.betteros.MonitorTray1.service:usr/share/dbus-1/services/org.betteros.MonitorTray1.service"
    "packaging/monitor/io.betteros.Monitor.desktop:usr/share/applications/io.betteros.Monitor.desktop"
    "packaging/icons/better-monitor.svg:usr/share/icons/hicolor/scalable/apps/better-monitor.svg"
)
PACKAGE_DEPENDS=("$GRAPHICS_DEPENDS")
make_package better-monitor \
    'Better OS monitor desktop application' \
    'Better OS desktop application built with the shared manager and monitor contracts.'

PACKAGE_BINARIES=("better-launcher:usr/bin/better-launcher")
PACKAGE_DATA=(
    "packaging/launcher/better-launcher.desktop:usr/share/applications/better-launcher.desktop"
    "packaging/icons/better-launcher.svg:usr/share/icons/hicolor/scalable/apps/better-launcher.svg"
)
PACKAGE_DEPENDS=("$GRAPHICS_DEPENDS")
make_package better-launcher \
    'Better OS application launcher overlay' \
    'One overlay with the search row on top and the whole application library below it.'

# The large preview (Space) is a program of its own, which Better Files
# looks for beside itself. Removal runs the before-removal program (as the
# person, before dpkg is asked) to put back the file manager the session bus
# starts and the folder handler, and turning Better Files off runs the same
# program from on-disable (with --undo when it is turned on again) (ADR 0041).
PACKAGE_BINARIES=(
    "better-files:usr/bin/better-files"
    "better-files-preview:usr/bin/better-files-preview"
    "better-files-sandbox:usr/libexec/better-files/sandbox"
    "better-files-before-removal:usr/lib/better-os/before-removal/better-files"
    "better-files-before-removal:usr/lib/better-os/on-disable/better-files"
)
PACKAGE_DATA=(
    "packaging/files/io.betteros.Files.desktop:usr/share/applications/io.betteros.Files.desktop"
    "packaging/icons/better-files.svg:usr/share/icons/hicolor/scalable/apps/better-files.svg"
    "packaging/apparmor/better-files-sandbox:usr/lib/better-os/apparmor/better-files-sandbox"
)
# udisks2 is a Recommends rather than a Depends: without it Better Files still
# browses files, it just cannot mount or eject a device, and it says so instead
# of hiding the devices.
#
# The preview plays audio and video through GStreamer. dpkg-shlibdeps finds
# the libraries it links (libgstreamer1.0-0, libgstreamer-plugins-base1.0-0);
# the base plugins are named here because nothing links them: playbin, the
# format converters and the common demuxers are plugins, loaded at run time.
#
# bubblewrap is a Depends (ticket 331): every installed thumbnailer (HEIF,
# AVIF and RAW pictures in the preview, videos and PDFs in the grid) runs
# only inside it, and without it none runs at all. It is small, in Ubuntu
# main on 22.04 and 24.04, and already on every GNOME desktop, whose own
# thumbnailing depends on it.
PACKAGE_DEPENDS=("$GRAPHICS_DEPENDS" "gstreamer1.0-plugins-base" "bubblewrap")
PACKAGE_RECOMMENDS="udisks2"
# The launcher's AppArmor profile (ticket 331, ADR 0049): installed and
# loaded only where AppArmor reads it, removed and unloaded with the package.
PACKAGE_APPARMOR_PROFILE="better-files-sandbox"
# `defaults_platform::bus_activation::exec_for`'s line; verify-deb.sh and
# `crates/defaults-platform` hold the two together.
PACKAGE_ACTIVATION_NAME="org.freedesktop.FileManager1"
PACKAGE_ACTIVATION_EXEC="/usr/bin/better-files --service"
make_package better-files \
    'Better OS file manager' \
    'A file manager whose operations are durable jobs and whose devices say when they are safe to unplug.'

PACKAGE_BINARIES=("better-git:usr/bin/better-git")
PACKAGE_DATA=(
    "packaging/git/io.betteros.Git.desktop:usr/share/applications/io.betteros.Git.desktop"
    "packaging/icons/better-git.svg:usr/share/icons/hicolor/scalable/apps/better-git.svg"
)
# git is a Depends and not a Recommends: every operation the window offers is
# the system git run with an argument vector, so without it the window can
# open a path and do nothing else.
PACKAGE_DEPENDS=("$GRAPHICS_DEPENDS" "git")
make_package better-git \
    'Better OS Git client' \
    'Review what changed in a Git repository and commit it, through the system git.'

# The safe-mode entry point ships in the same package as the window it recovers
# from. A recovery path in a package a user has to install separately, after
# the desktop has already become hard to use, would not be a recovery path.
#
# The gesture half ships in the same package as the window that configures it:
# the resident pipeline, and the GNOME Shell adapter extension it reads gestures
# from. Better Manager turns both on when it installs the component, and on
# removal runs the before-removal program (as the person, before dpkg is asked)
# to put back the touchpad settings Better Touchpad changed. The extension is
# the one piece of
# Better OS that is not Rust, under the bounded exception ADR 0012 records; it
# is three files under the uuid GNOME looks for it by.
EXTENSION_UUID="touchpad-adapter@betteros.org"
# Ubuntu 22.04's dbus-daemon 1.12 cannot read send_destination_prefix.
if [[ "$RELEASE_TARGET" == ubuntu-22.04 ]]; then
    SCROLL_BUS_POLICY="org.betteros.TouchpadScroll1.dbus-1.12.conf"
else
    SCROLL_BUS_POLICY="org.betteros.TouchpadScroll1.conf"
fi
#
# The scroll pass-through (ADR 0030) is the package's system half: one system
# service per touchpad, started by udev, so installing the package is what
# turns it on and removing it stops every instance. It ships under
# /usr/libexec because udev starts it, not a person.
PACKAGE_BINARIES=(
    "better-touchpad:usr/bin/better-touchpad"
    "better-touchpad-gestured:usr/bin/better-touchpad-gestured"
    "better-touchpad-before-removal:usr/lib/better-os/before-removal/better-touchpad"
    "better-touchpad-scrolld:usr/libexec/better-touchpad-scrolld"
)
PACKAGE_DATA=(
    "packaging/touchpad/better-touchpad.desktop:usr/share/applications/better-touchpad.desktop"
    "packaging/touchpad/better-touchpad-safe-mode.desktop:usr/share/applications/better-touchpad-safe-mode.desktop"
    "packaging/touchpad/better-touchpad-gestures.service:usr/lib/systemd/user/better-touchpad-gestures.service"
    "adapters/gnome-shell-touchpad/metadata.json:usr/share/gnome-shell/extensions/$EXTENSION_UUID/metadata.json"
    "adapters/gnome-shell-touchpad/extension.js:usr/share/gnome-shell/extensions/$EXTENSION_UUID/extension.js"
    "adapters/gnome-shell-touchpad/org.betteros.TouchpadAdapter1.xml:usr/share/gnome-shell/extensions/$EXTENSION_UUID/org.betteros.TouchpadAdapter1.xml"
    "packaging/icons/better-touchpad.svg:usr/share/icons/hicolor/scalable/apps/better-touchpad.svg"
    "packaging/touchpad/better-touchpad-scroll@.service:usr/lib/systemd/system/better-touchpad-scroll@.service"
    "packaging/touchpad/better-touchpad-scroll-coldplug.service:usr/lib/systemd/system/better-touchpad-scroll-coldplug.service"
    "packaging/touchpad/90-better-touchpad-scroll.rules:usr/lib/udev/rules.d/90-better-touchpad-scroll.rules"
    "packaging/touchpad/$SCROLL_BUS_POLICY:usr/share/dbus-1/system.d/org.betteros.TouchpadScroll1.conf"
    "packaging/touchpad/better-touchpad-scroll.sysusers:usr/lib/sysusers.d/better-touchpad-scroll.conf"
    "packaging/touchpad/better-touchpad-scroll.tmpfiles:usr/lib/tmpfiles.d/better-touchpad-scroll.conf"
)
# Turning off Touchégg or fusuma on the Touchpad page hides their autostart
# entries for that person; removal takes the overrides away again.
PACKAGE_AUTOSTART_OVERRIDES='touchegg.desktop fusuma.desktop'
# systemd for sysusers, tmpfiles, and the unit; udev for the rule that starts
# an instance per touchpad.
PACKAGE_DEPENDS=("$GRAPHICS_DEPENDS" "systemd" "udev")
PACKAGE_SYSTEM_FRAGMENT="touchpad-scroll"
make_package better-touchpad \
    'Better OS touchpad settings and gestures' \
    'Scrolling, tapping, pointer speed, and gestures in one window, with every unavailable setting saying why.'

# The tray and the settings window are installed under the names the desktop
# entries and the component manifest already name, which are not the Cargo
# binary names. The units are installed, not enabled: enabling is Better
# Manager's enable step, the same split better-manager-daemon uses. The tray
# is a user unit, not an XDG autostart entry, so an update restarts it with the
# service (ticket 102); the old /etc/xdg/autostart entry was never a conffile,
# so dpkg removes it on upgrade.
PACKAGE_BINARIES=(
    "better-awake-service:usr/bin/better-awake-service"
    "better-awake-tray:usr/bin/awake-tray"
    "awake-gui:usr/bin/awake-gui"
)
PACKAGE_DATA=(
    "packaging/awake/better-awake.desktop:usr/share/applications/better-awake.desktop"
    "packaging/awake/better-awake.service:usr/lib/systemd/user/better-awake.service"
    "packaging/awake/better-awake-tray.service:usr/lib/systemd/user/better-awake-tray.service"
    "packaging/icons/better-awake.svg:usr/share/icons/hicolor/scalable/apps/better-awake.svg"
    "packaging/awake/org.betteros.Awake1.service:usr/share/dbus-1/services/org.betteros.Awake1.service"
    "packaging/awake/org.betteros.AwakeTray1.service:usr/share/dbus-1/services/org.betteros.AwakeTray1.service"
    "packaging/icons/awake-status/better-awake-inactive-symbolic.svg:usr/share/icons/hicolor/scalable/status/better-awake-inactive-symbolic.svg"
    "packaging/icons/awake-status/better-awake-active-symbolic.svg:usr/share/icons/hicolor/scalable/status/better-awake-active-symbolic.svg"
    "packaging/icons/awake-status/better-awake-active-trigger-symbolic.svg:usr/share/icons/hicolor/scalable/status/better-awake-active-trigger-symbolic.svg"
    "packaging/icons/awake-status/better-awake-paused-symbolic.svg:usr/share/icons/hicolor/scalable/status/better-awake-paused-symbolic.svg"
    "packaging/icons/awake-status/better-awake-attention-symbolic.svg:usr/share/icons/hicolor/scalable/status/better-awake-attention-symbolic.svg"
    "packaging/icons/awake-status/better-awake-unavailable-symbolic.svg:usr/share/icons/hicolor/scalable/status/better-awake-unavailable-symbolic.svg"
)
PACKAGE_DEPENDS=("$GRAPHICS_DEPENDS")
make_package better-awake \
    'Better OS keep-awake sessions and rules' \
    'Keep-awake sessions and automatic rules, with every reason the machine is awake shown.'

# No window, so no graphics libraries — the same reasoning the privileged
# service is packaged with. udisks2 is a Depends and not a Recommends here:
# the service connects to UDisks2 before it owns its bus name, so without it
# there is no service at all.
PACKAGE_BINARIES=(
    "better-storage-service:usr/bin/better-storage-service"
    "better-storage-doctor:usr/bin/better-storage-doctor"
)
PACKAGE_DATA=(
    "packaging/storage/better-storage.service:usr/lib/systemd/user/better-storage.service"
    "packaging/storage/org.betteros.Storage1.service:usr/share/dbus-1/services/org.betteros.Storage1.service"
)
PACKAGE_DEPENDS=("dbus" "udisks2")
make_package better-storage \
    'Better OS external device removal service' \
    'Direct removal for external drives, with an honest ready-to-unplug state.'

# The Better OS session (ticket 203, engineering/specs/better-os-session.md):
# the launcher GDM starts, the session file, the systemd user target and the
# units of COSMIC's daemons and Fcitx 5, the session's dconf profile and
# portal order, and its defaults for COSMIC's configuration. Ubuntu 24.04
# bases only: System76's compositor for 22.04 is the January 2025 alpha and
# its noble builds need libc6 (>= 2.39) (ADR 0038).
#
# The 14 COSMIC packages come from System76's source, which manager-daemon
# adds with its key and a pin limited to them (ADR 0038 C2, ticket 204); the
# rest is Ubuntu's archive. Each Ubuntu package below is something the
# session's own files name: Fcitx 5 with Chewing (C4), the GTK portal and the
# keyring betteros-portals.conf names, and the programs the session's
# system_actions run (playerctl, wpctl, xdg-open, busctl, loginctl, the
# machine's terminal). They are Depends and not Recommends because Better
# Manager installs with --no-install-recommends. The Better OS programs the
# session's keys run are Depends too (crates/session-launcher/tests/shortcuts.rs).
if [[ "$RELEASE_TARGET" != ubuntu-22.04 ]]; then
    SESSION_SHORTCUTS="cosmic/com.system76.CosmicSettings.Shortcuts/v1"
    PACKAGE_BINARIES=(
        "better-os-session:usr/libexec/better-os/session/start"
        # Better Screenshot (ticket 253): Print Screen and the Screenshot
        # portal in the session.
        "better-screenshot:usr/bin/better-screenshot"
    )
    PACKAGE_DATA=(
        "packaging/session/better-os.desktop:usr/share/wayland-sessions/better-os.desktop"
        "packaging/session/better-os-session.target:usr/lib/systemd/user/better-os-session.target"
        "packaging/session/better-os-session-autostart.target:usr/lib/systemd/user/better-os-session-autostart.target"
        "packaging/session/better-os-session-settings-daemon.service:usr/lib/systemd/user/better-os-session-settings-daemon.service"
        "packaging/session/better-os-session-osd.service:usr/lib/systemd/user/better-os-session-osd.service"
        "packaging/session/better-os-session-idle.service:usr/lib/systemd/user/better-os-session-idle.service"
        "packaging/session/better-os-session-background.service:usr/lib/systemd/user/better-os-session-background.service"
        "packaging/session/better-os-session-input-method.service:usr/lib/systemd/user/better-os-session-input-method.service"
        "packaging/session/better-os-session-guard.service:usr/lib/systemd/user/better-os-session-guard.service"
        "packaging/session/better-os-session-leftovers.service:usr/lib/systemd/user/better-os-session-leftovers.service"
        "packaging/session/tracker-miner-fs-3-better-os-session.conf:usr/lib/systemd/user/tracker-miner-fs-3.service.d/better-os-session.conf"
        "packaging/session/betteros.dconf-profile:usr/share/dconf/profile/betteros"
        "packaging/session/betteros-portals.conf:usr/share/xdg-desktop-portal/betteros-portals.conf"
        "packaging/session/$SESSION_SHORTCUTS/defaults:usr/share/better-os/session/$SESSION_SHORTCUTS/defaults"
        "packaging/session/$SESSION_SHORTCUTS/system_actions:usr/share/better-os/session/$SESSION_SHORTCUTS/system_actions"
        "packaging/screenshot/betteros-screenshot.portal:usr/share/xdg-desktop-portal/portals/betteros-screenshot.portal"
        "packaging/screenshot/org.freedesktop.impl.portal.desktop.betteros.Screenshot.service:usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.betteros.Screenshot.service"
        "packaging/screenshot/io.betteros.Screenshot.desktop:usr/share/applications/io.betteros.Screenshot.desktop"
    )
    PACKAGE_DEPENDS=(
        # Better Screenshot is a window, and records through GStreamer:
        # appsrc, videoconvert, playbin (base); vp8enc, webmmux (good).
        "$GRAPHICS_DEPENDS" "gstreamer1.0-plugins-base" "gstreamer1.0-plugins-good"
        "adw-gtk3" "cosmic-bg" "cosmic-comp" "cosmic-greeter" "cosmic-greeter-daemon"
        "cosmic-icons" "cosmic-idle" "cosmic-osd" "cosmic-randr" "cosmic-settings"
        "cosmic-settings-daemon" "cosmic-theme-bundles" "pop-sound-theme"
        "xdg-desktop-portal-cosmic"
        "fcitx5" "fcitx5-chewing" "fcitx5-frontend-gtk3" "fcitx5-frontend-gtk4"
        "fcitx5-frontend-qt5" "fcitx5-config-qt"
        "systemd" "dbus" "dconf-gsettings-backend" "xdg-desktop-portal-gtk" "gnome-keyring"
        "playerctl" "wireplumber" "xdg-utils" "gnome-terminal | x-terminal-emulator"
        # Super, Super+Space and Super+/ run it (system_actions' Launcher).
        # It is in no APT source, so whatever installs the session installs
        # it in the same transaction (ticket 205).
        "better-launcher"
        # D-Bus activation's DCONF_PROFILE after the session names
        # better-manager's betteros-default, so it must stay while the
        # session package is installed (and leave no earlier).
        "better-manager"
    )
    # The leftovers unit runs in every session of every person, enabled at
    # install and disabled at removal; it acts only on an orphaned record.
    PACKAGE_ALWAYS_ON_UNITS="better-os-session-leftovers.service"
    make_package better-os-session \
        'Better OS desktop session on the COSMIC compositor' \
        'The Better OS session GDM lists beside GNOME: cosmic-comp, the COSMIC daemons Better OS keeps, Fcitx 5, and the session rules of Better OS.'
fi
