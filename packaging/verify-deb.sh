#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
DIST_DIR="${1:-$ROOT_DIR/dist}"
RELEASE_TARGET="${2:-}"
EXPECTED_ARCH="$(dpkg --print-architecture)"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

if [[ -n "$RELEASE_TARGET" && ! "$RELEASE_TARGET" =~ ^[a-z0-9][a-z0-9.-]*$ ]]; then
    printf 'Invalid release target: %s\n' "$RELEASE_TARGET" >&2
    exit 1
fi

shopt -s nullglob

# The uuid GNOME finds the adapter extension by. It has to match the directory
# the package installs it into and the uuid inside its own metadata; both are
# checked below, because a mismatch produces an extension the shell never sees
# rather than an error anybody would notice.
EXTENSION_UUID="touchpad-adapter@betteros.org"

# What each desktop package must actually contain. The list is here rather than
# inferred from the package name because most of these packages install more
# than one binary, and a package that quietly stopped shipping its service or
# its recovery entry point would otherwise still pass.
# A maintainer script that acts for each person (packaging/maintainer/
# accounts.sh) lists them through getent and gives each person's step its own
# time limit, so one hung home cannot hold dpkg's lock.
verify_account_block() {
    local what="$1"
    local script="$2"
    grep -qF 'eval "$better_os_account_library"' "$script" &&
        grep -qF 'timeout -s KILL "$seconds" sh -c "$better_os_account_library"' "$script" &&
        ! grep -qF 'mktemp' "$script" &&
        grep -qxF "better_os_getent='getent'" "$script" || {
        printf '%s does not act for each person through the timed account library\n' "$what" >&2
        exit 1
    }
}

required_executables() {
    case "$1" in
        better-manager)
            printf '%s\n' \
                usr/bin/better-manager \
                usr/libexec/better-window-attention \
                usr/libexec/better-os/daemon-handoff \
                usr/lib/better-os/before-removal/better-manager
            ;;
        better-monitor)
            printf '%s\n' \
                usr/bin/better-monitor \
                usr/bin/better-monitor-service \
                usr/bin/better-monitor-cli \
                usr/bin/better-monitor-tray
            ;;
        better-launcher)
            printf '%s\n' usr/bin/better-launcher
            ;;
        better-files)
            printf '%s\n' \
                usr/bin/better-files \
                usr/bin/better-files-preview \
                usr/lib/better-os/before-removal/better-files \
                usr/lib/better-os/on-disable/better-files
            ;;
        better-git)
            printf '%s\n' usr/bin/better-git
            ;;
        better-touchpad)
            printf '%s\n' \
                usr/bin/better-touchpad \
                usr/bin/better-touchpad-gestured \
                usr/lib/better-os/before-removal/better-touchpad \
                usr/libexec/better-touchpad-scrolld
            ;;
        better-awake)
            printf '%s\n' \
                usr/bin/better-awake-service \
                usr/bin/awake-tray \
                usr/bin/awake-gui
            ;;
        *)
            printf 'No executable list for %s\n' "$1" >&2
            exit 1
            ;;
    esac
}

required_data_files() {
    case "$1" in
        better-manager)
            printf '%s\n' \
                usr/share/applications/io.betteros.Manager.desktop \
                usr/share/icons/hicolor/scalable/apps/better-manager.svg \
                usr/lib/systemd/user/better-window-attention.service \
                usr/share/dbus-1/services/org.betteros.WindowAttention1.service \
                usr/lib/tmpfiles.d/better-manager.conf \
                usr/share/dconf/profile/betteros-default
            ;;
        better-monitor)
            printf '%s\n' \
                usr/lib/systemd/user/better-monitor.service \
                usr/share/dbus-1/services/org.betteros.Monitor1.service \
                usr/lib/systemd/user/better-monitor-tray.service \
                usr/share/dbus-1/services/org.betteros.MonitorTray1.service \
                usr/share/applications/io.betteros.Monitor.desktop \
                usr/share/icons/hicolor/scalable/apps/better-monitor.svg
            ;;
        better-launcher)
            printf '%s\n' \
                usr/share/applications/better-launcher.desktop \
                usr/share/icons/hicolor/scalable/apps/better-launcher.svg
            ;;
        better-files)
            printf '%s\n' \
                usr/share/applications/io.betteros.Files.desktop \
                usr/share/icons/hicolor/scalable/apps/better-files.svg
            ;;
        better-git)
            printf '%s\n' \
                usr/share/applications/io.betteros.Git.desktop \
                usr/share/icons/hicolor/scalable/apps/better-git.svg
            ;;
        better-touchpad)
            printf '%s\n' \
                usr/share/applications/better-touchpad.desktop \
                usr/share/applications/better-touchpad-safe-mode.desktop \
                usr/lib/systemd/user/better-touchpad-gestures.service \
                "usr/share/gnome-shell/extensions/$EXTENSION_UUID/metadata.json" \
                "usr/share/gnome-shell/extensions/$EXTENSION_UUID/extension.js" \
                "usr/share/gnome-shell/extensions/$EXTENSION_UUID/org.betteros.TouchpadAdapter1.xml" \
                usr/share/icons/hicolor/scalable/apps/better-touchpad.svg \
                usr/lib/systemd/system/better-touchpad-scroll@.service \
                usr/lib/systemd/system/better-touchpad-scroll-coldplug.service \
                usr/lib/udev/rules.d/90-better-touchpad-scroll.rules \
                usr/share/dbus-1/system.d/org.betteros.TouchpadScroll1.conf \
                usr/lib/sysusers.d/better-touchpad-scroll.conf \
                usr/lib/tmpfiles.d/better-touchpad-scroll.conf
            ;;
        better-awake)
            printf '%s\n' \
                usr/share/applications/better-awake.desktop \
                usr/lib/systemd/user/better-awake.service \
                usr/lib/systemd/user/better-awake-tray.service \
                usr/share/dbus-1/services/org.betteros.Awake1.service \
                usr/share/dbus-1/services/org.betteros.AwakeTray1.service \
                usr/share/icons/hicolor/scalable/apps/better-awake.svg \
                usr/share/icons/hicolor/scalable/status/better-awake-inactive-symbolic.svg \
                usr/share/icons/hicolor/scalable/status/better-awake-active-symbolic.svg \
                usr/share/icons/hicolor/scalable/status/better-awake-active-trigger-symbolic.svg \
                usr/share/icons/hicolor/scalable/status/better-awake-paused-symbolic.svg \
                usr/share/icons/hicolor/scalable/status/better-awake-attention-symbolic.svg \
                usr/share/icons/hicolor/scalable/status/better-awake-unavailable-symbolic.svg
            ;;
        *)
            printf 'No data file list for %s\n' "$1" >&2
            exit 1
            ;;
    esac
}

# A package may ship a systemd user unit. It may not ship the symlink that
# enables one. Installing a component and turning it on are separate steps in
# every lifecycle this project has, and a .wants symlink in the payload would
# quietly collapse them into one.
assert_nothing_is_enabled_at_install() {
    local package_name="$1"
    local extract_dir="$2"
    local enablement_links=("$extract_dir"/usr/lib/systemd/user/*.wants/* "$extract_dir"/etc/systemd/user/*.wants/*)
    if ((${#enablement_links[@]} > 0)); then
        printf '%s enables a systemd user unit at install time: %s\n' \
            "$package_name" "${enablement_links[0]}" >&2
        exit 1
    fi
}

# Ticket 105: after an upgrade, by Better Manager or by apt, every logged-in
# person's running user units are restarted so none keeps running the old
# program. A package that ships a user unit therefore carries the preinst and
# postinst build-deb.sh makes from packaging/maintainer/user-units.sh, naming
# exactly the units it ships, and both parse as the /bin/sh dpkg runs them with.
assert_user_units_restart_on_upgrade() {
    local package_name="$1"
    local deb_path="$2"
    local extract_dir="$3"
    local control_dir="$WORK_DIR/$package_name-control"
    local units=("$extract_dir"/usr/lib/systemd/user/*.service)
    local shipped="" unit script
    for unit in ${units[@]+"${units[@]}"}; do
        shipped="${shipped:+$shipped$'\n'}${unit##*/}"
    done
    # Bytewise order, as build-deb.sh writes it: a glob sorts by the locale, so
    # "a-tray.service" and "a.service" swap places between machines.
    if [[ -n "$shipped" ]]; then
        shipped="$(printf '%s\n' "$shipped" | LC_ALL=C sort | paste -sd' ' -)"
    fi
    dpkg-deb --control "$deb_path" "$control_dir"
    if [[ -z "$shipped" ]]; then
        for script in preinst postinst; do
            if [[ -e "$control_dir/$script" ]] && grep -q better_os_user_units "$control_dir/$script"; then
                printf '%s ships no user unit but its %s restarts some\n' "$package_name" "$script" >&2
                exit 1
            fi
        done
        return 0
    fi
    for script in preinst postinst; do
        [[ -x "$control_dir/$script" ]] || {
            printf '%s ships user units and has no executable %s\n' "$package_name" "$script" >&2
            exit 1
        }
        sh -n "$control_dir/$script" || {
            printf 'The %s of %s does not parse as sh\n' "$script" "$package_name" >&2
            exit 1
        }
        grep -qxF "better_os_user_units='$shipped'" "$control_dir/$script" || {
            printf 'The %s of %s does not name the units it ships (%s)\n' \
                "$script" "$package_name" "$shipped" >&2
            exit 1
        }
    done
    grep -q '^better_os_user_units_before_upgrade "\$1"' "$control_dir/preinst" || {
        printf 'The preinst of %s does not record the units before an upgrade\n' "$package_name" >&2
        exit 1
    }
    grep -q '^better_os_user_units_postinst "\$@"' "$control_dir/postinst" || {
        printf 'The postinst of %s does not restart the units after an upgrade\n' "$package_name" >&2
        exit 1
    }
}

# desktop-file-validate is what says a shipped entry actually parses. It is not
# a build dependency of this project, so a host without it prints a note and the
# check is skipped rather than failing the whole verification — the same shape
# the e2e harness uses for polkitd, which it starts when it is there and does
# without when it is not.
DESKTOP_VALIDATE=1
if ! command -v desktop-file-validate >/dev/null 2>&1; then
    DESKTOP_VALIDATE=0
    printf 'desktop-file-validate is not installed: desktop entry validation skipped\n'
fi

assert_desktop_entries_are_valid() {
    local package_name="$1"
    local extract_dir="$2"
    local entry icon_name
    local entries=(
        "$extract_dir"/usr/share/applications/*.desktop
        "$extract_dir"/etc/xdg/autostart/*.desktop
    )

    for entry in ${entries[@]+"${entries[@]}"}; do
        if ((DESKTOP_VALIDATE)); then
            desktop-file-validate "$entry" || {
                printf 'Invalid desktop entry in %s: %s\n' "$package_name" "$entry" >&2
                exit 1
            }
        fi
        # Icon= is a theme name, not a path, so an entry that names an icon
        # nobody ships is still a valid entry — it just draws a blank tile in
        # the applications grid, which is what every Better OS entry did until
        # the icons were packaged. Every name a shipped entry uses has to have
        # a file behind it in the same package.
        icon_name="$(sed -n 's/^Icon=//p' "$entry")"
        if [[ -n "$icon_name" ]]; then
            local icon_file="$extract_dir/usr/share/icons/hicolor/scalable/apps/$icon_name.svg"
            [[ -s "$icon_file" ]] || {
                printf 'Desktop entry %s in %s names an icon the package does not ship: %s\n' \
                    "$(basename "$entry")" "$package_name" "$icon_name" >&2
                exit 1
            }
            # gdk-pixbuf decides a file is an SVG by sniffing its first bytes,
            # so `<svg` has to appear near the start. A long comment between
            # the XML declaration and the root pushed it out of the sniff
            # window once, and every icon rendered as "unrecognized image" on
            # a real desktop while remaining a perfectly valid SVG document.
            if ! head -c 100 "$icon_file" | grep -q '<svg'; then
                printf 'Icon %s in %s hides <svg> past the loader sniff window\n' \
                    "$icon_name" "$package_name" >&2
                exit 1
            fi
        fi
    done
}

for package_name in \
    better-manager \
    better-monitor \
    better-launcher \
    better-files \
    better-git \
    better-touchpad \
    better-awake; do
    if [[ -n "$RELEASE_TARGET" ]]; then
        package_paths=("$DIST_DIR/${package_name}_"*"_${RELEASE_TARGET}_${EXPECTED_ARCH}.deb")
    else
        package_paths=("$DIST_DIR/${package_name}_"*.deb)
    fi
    if [[ ${#package_paths[@]} -ne 1 ]]; then
        printf 'Expected exactly one target-specific package for %s\n' "$package_name" >&2
        exit 1
    fi
    deb_path="${package_paths[0]}"
    checksum_path="$deb_path.sha256"
    extract_dir="$WORK_DIR/$package_name"

    if [[ ! -f "$deb_path" || ! -f "$checksum_path" ]]; then
        printf 'Missing package or checksum: %s\n' "$package_name" >&2
        exit 1
    fi

    (
        cd "$DIST_DIR"
        sha256sum --check "$(basename "$checksum_path")"
    )

    actual_name="$(dpkg-deb -f "$deb_path" Package)"
    actual_arch="$(dpkg-deb -f "$deb_path" Architecture)"
    depends="$(dpkg-deb -f "$deb_path" Depends)"

    [[ "$actual_name" == "$package_name" ]] || {
        printf 'Unexpected package name: %s\n' "$actual_name" >&2
        exit 1
    }
    [[ "$actual_arch" == "$EXPECTED_ARCH" ]] || {
        printf 'Unexpected architecture for %s: %s\n' "$package_name" "$actual_arch" >&2
        exit 1
    }
    # dpkg records the size only from the control file; Better Files shows it
    # for the package's application (ticket 128).
    [[ "$(dpkg-deb -f "$deb_path" Installed-Size)" =~ ^[1-9][0-9]*$ ]] || {
        printf 'Missing Installed-Size for %s\n' "$package_name" >&2
        exit 1
    }

    if [[ "$depends" =~ (^|,)[[:space:]]*[^,]*-dev([[:space:]]|,|$) ]]; then
        printf 'Build-time development package leaked into %s: %s\n' "$package_name" "$depends" >&2
        exit 1
    fi

    for required_dependency in \
        libfontconfig1 \
        libxcb1 \
        libxkbcommon0 \
        libxkbcommon-x11-0 \
        libwayland-client0 \
        libwayland-egl1 \
        libwayland-cursor0; do
        if ! printf '%s\n' "$depends" | grep -Eq "(^|,)[[:space:]]*${required_dependency}([[:space:]]|,|$)"; then
            printf 'Missing runtime dependency for %s: %s\n' "$package_name" "$required_dependency" >&2
            exit 1
        fi
    done

    # The window frame is drawn by GTK 4 and libadwaita, loaded at run time
    # (ticket 108), so they are recommended rather than derived.
    recommends="$(dpkg-deb -f "$deb_path" Recommends)"
    for recommended in libgtk-4-1 libadwaita-1-0; do
        if ! printf '%s\n' "$recommends" | grep -Eq "(^|,)[[:space:]]*${recommended}([[:space:]]|,|$)"; then
            printf 'Missing recommended library for %s: %s\n' "$package_name" "$recommended" >&2
            exit 1
        fi
    done

    dpkg-deb --extract "$deb_path" "$extract_dir"

    executables=()
    while IFS= read -r relative_path; do
        executables+=("$relative_path")
    done < <(required_executables "$package_name")

    for relative_path in "${executables[@]}"; do
        [[ -x "$extract_dir/$relative_path" ]] || {
            printf 'Missing executable %s in %s\n' "$relative_path" "$package_name" >&2
            exit 1
        }
    done

    while IFS= read -r relative_path; do
        [[ -s "$extract_dir/$relative_path" ]] || {
            printf 'Missing %s in %s\n' "$relative_path" "$package_name" >&2
            exit 1
        }
    done < <(required_data_files "$package_name")

    assert_nothing_is_enabled_at_install "$package_name" "$extract_dir"
    assert_user_units_restart_on_upgrade "$package_name" "$deb_path" "$extract_dir"
    assert_desktop_entries_are_valid "$package_name" "$extract_dir"

    notice_dir="$extract_dir/usr/share/doc/$package_name"
    [[ -s "$notice_dir/copyright" ]] || {
        printf 'Missing project license notice in %s\n' "$package_name" >&2
        exit 1
    }
    [[ -s "$notice_dir/THIRD-PARTY-LICENSES.md" ]] || {
        printf 'Missing third-party license notice inventory in %s\n' "$package_name" >&2
        exit 1
    }
    cmp "$ROOT_DIR/LICENSE" "$notice_dir/copyright" >/dev/null || {
        printf 'Project license notice does not match repository LICENSE in %s\n' "$package_name" >&2
        exit 1
    }
    grep -q '^# Third-Party License Notices$' "$notice_dir/THIRD-PARTY-LICENSES.md" || {
        printf 'Invalid third-party license notice inventory in %s\n' "$package_name" >&2
        exit 1
    }

    for relative_path in "${executables[@]}"; do
        if ldd "$extract_dir/$relative_path" | grep -q 'not found'; then
            printf 'Unresolved dynamic library in %s: %s\n' "$package_name" "$relative_path" >&2
            exit 1
        fi
    done

    # The claims each package's own payload has to keep. These are the lines a
    # user or another component relies on, not a restatement of the file list.
    case "$package_name" in
        better-manager)
            grep -q '^Exec=better-manager$' \
                "$extract_dir/usr/share/applications/io.betteros.Manager.desktop" || {
                printf 'The Better Manager desktop entry does not run the packaged window\n' >&2
                exit 1
            }
            printf '%s\n' "$depends" | grep -Eq '(^|,)[[:space:]]*libsecret-tools([[:space:]]|,|$)' || {
                printf 'better-manager must depend on libsecret-tools (secret-tool)\n' >&2
                exit 1
            }
            # The window attention service (ADR 0018): its unit starts the
            # packaged binary under the bus name the extension waits for, and
            # its activation file starts that unit.
            grep -q '^ExecStart=/usr/libexec/better-window-attention$' \
                "$extract_dir/usr/lib/systemd/user/better-window-attention.service" || {
                printf 'The window attention user unit does not start the packaged service\n' >&2
                exit 1
            }
            grep -q '^BusName=org.betteros.WindowAttention1$' \
                "$extract_dir/usr/lib/systemd/user/better-window-attention.service" || {
                printf 'The window attention user unit does not claim its bus name\n' >&2
                exit 1
            }
            grep -q '^SystemdService=better-window-attention.service$' \
                "$extract_dir/usr/share/dbus-1/services/org.betteros.WindowAttention1.service" || {
                printf 'The window attention activation file does not start its unit\n' >&2
                exit 1
            }
            # The extension that relays to it ships in its own package, at the
            # same version, as a Recommends: a Depends would make apt refuse
            # Better Manager's own in-app update, which installs one .deb with
            # no source for the adapter.
            recommends="$(dpkg-deb -f "$deb_path" Recommends)"
            if ! printf '%s\n' "$recommends" | grep -Eq '(^|,)[[:space:]]*better-shell-adapter \(= [^)]+\)([[:space:]]|,|$)'; then
                printf 'Better Manager does not recommend better-shell-adapter at its own version: %s\n' "$recommends" >&2
                exit 1
            fi
            if printf '%s\n' "$depends" | grep -q 'better-shell-adapter'; then
                printf 'Better Manager depends on better-shell-adapter, which breaks its in-app update: %s\n' "$depends" >&2
                exit 1
            fi
            # The window attention service is always on: the maintainer
            # scripts enable it for every user and start it at install, and the
            # prerm stops and disables it on removal (ADR 0018).
            control="$WORK_DIR/better-manager.control"
            mkdir -p "$control"
            dpkg-deb --control "$deb_path" "$control"
            for script in postinst prerm; do
                sh -n "$control/$script" || {
                    printf 'The Better Manager %s does not parse as sh\n' "$script" >&2
                    exit 1
                }
                grep -qxF "better_os_always_on_units='better-window-attention.service'" \
                    "$control/$script" 2>/dev/null || {
                    printf 'The Better Manager %s does not name its always-on unit\n' "$script" >&2
                    exit 1
                }
            done
            grep -qxF 'better_os_user_units_prerm "$@" || true' "$control/prerm" || {
                printf 'The Better Manager prerm does not stop and disable the window attention service\n' >&2
                exit 1
            }
            # ADR 0034: removing Better Manager gives the keyboard back to
            # its firmware and forgets the colour, whether or not the
            # privileged service package stays.
            grep -qF '/usr/libexec/better-manager-daemon --release-hardware || true' "$control/prerm" || {
                printf 'The Better Manager prerm does not give the keyboard back to its firmware\n' >&2
                exit 1
            }
            sh -n "$control/prerm" || {
                printf 'The Better Manager prerm does not parse as sh\n' >&2
                exit 1
            }
            # Ticket 90: removing Better Manager undoes the fixes it applied,
            # as each person, through its before-removal program; an
            # abandoned removal puts them back; the postrm deletes what was
            # set aside.
            for script in prerm postinst postrm; do
                grep -qF "&& better_os_before_removal_$script \"\$1\"; } || true" "$control/$script" || {
                    printf 'The Better Manager %s does not run the before-removal step\n' "$script" >&2
                    exit 1
                }
                grep -qxF "better_os_before_removal_program='/usr/lib/better-os/before-removal/better-manager'" "$control/$script" || {
                    printf 'The Better Manager %s names another before-removal program\n' "$script" >&2
                    exit 1
                }
                sh -n "$control/$script" || {
                    printf 'The Better Manager %s does not parse as sh\n' "$script" >&2
                    exit 1
                }
                verify_account_block "Better Manager $script" "$control/$script"
            done
            # ADR 0028: the handoff for a privileged service too old to
            # install its own successor. The postinst starts it, and it hands
            # over only the exact packages this build made beside it.
            grep -qF '/usr/libexec/better-os/daemon-handoff start || true' "$control/postinst" || {
                printf 'The Better Manager postinst does not start the service handoff\n' >&2
                exit 1
            }
            sh -n "$extract_dir/usr/libexec/better-os/daemon-handoff" || {
                printf 'The service handoff does not parse as sh\n' >&2
                exit 1
            }
            # The retry once Better Manager is current: the adapter's own
            # postinst starts the same handoff.
            deb_name="$(basename -- "$deb_path")"
            adapter_control="$WORK_DIR/better-shell-adapter.control"
            mkdir -p "$adapter_control"
            dpkg-deb --control "$(dirname -- "$deb_path")/better-shell-adapter_${deb_name#better-manager_}" "$adapter_control"
            grep -qF '/usr/libexec/better-os/daemon-handoff start || true' "$adapter_control/postinst" 2>/dev/null || {
                printf 'The better-shell-adapter postinst does not start the service handoff\n' >&2
                exit 1
            }
            handoff_list="$extract_dir/usr/lib/better-os/daemon-handoff/packages"
            for companion in better-manager-daemon better-shell-adapter; do
                deb_name="$(basename -- "$deb_path")"
                sidecar="$(dirname -- "$deb_path")/${companion}_${deb_name#better-manager_}.sha256"
                if [[ ! -f "$sidecar" ]] || ! grep -qxF "$(cat "$sidecar")" "$handoff_list"; then
                    printf 'The service handoff does not carry the checksum of the %s built beside it\n' "$companion" >&2
                    exit 1
                fi
            done
            ;;
        better-launcher)
            # Clicking a launcher icon opens the launcher. It must never be the
            # thing that closes it, which is what a bare Exec would do.
            grep -q '^Exec=better-launcher --open$' \
                "$extract_dir/usr/share/applications/better-launcher.desktop" || {
                printf 'The launcher desktop entry does not open the overlay\n' >&2
                exit 1
            }
            ;;
        better-files)
            grep -q '^Exec=better-files' \
                "$extract_dir/usr/share/applications/io.betteros.Files.desktop" || {
                printf 'The Better Files desktop entry does not run the packaged binary\n' >&2
                exit 1
            }
            # The preview plays media through the system's GStreamer.
            for required_dependency in libgstreamer1.0-0 gstreamer1.0-plugins-base; do
                if ! printf '%s\n' "$depends" | grep -Eq "(^|,)[[:space:]]*${required_dependency}([[:space:]]|,|$)"; then
                    printf 'Better Files does not depend on %s\n' "$required_dependency" >&2
                    exit 1
                fi
            done
            # Ticket 129: removal by any means takes the user-level activation
            # file Better Defaults wrote out of every account.
            control="$WORK_DIR/better-files.control"
            mkdir -p "$control"
            dpkg-deb --control "$deb_path" "$control"
            sh -n "$control/postrm" || {
                printf 'The Better Files postrm does not parse as sh\n' >&2
                exit 1
            }
            verify_account_block "Better Files postrm" "$control/postrm"
            grep -qxF "better_os_activation_name='org.freedesktop.FileManager1'" "$control/postrm" &&
                grep -qxF "better_os_activation_exec='/usr/bin/better-files --service'" "$control/postrm" &&
                grep -qF '&& better_os_forget_activation_files "$1"; } || true' "$control/postrm" || {
                printf 'The Better Files postrm does not remove its activation file\n' >&2
                exit 1
            }
            ;;
        better-git)
            grep -q '^Exec=better-git$' \
                "$extract_dir/usr/share/applications/io.betteros.Git.desktop" || {
                printf 'The Better Git desktop entry does not run the packaged window\n' >&2
                exit 1
            }
            # The entry's file name is the window's Wayland app_id; this line
            # says the same for X11.
            grep -q '^StartupWMClass=io.betteros.Git$' \
                "$extract_dir/usr/share/applications/io.betteros.Git.desktop" || {
                printf 'The Better Git desktop entry does not name the window app_id\n' >&2
                exit 1
            }
            # Every operation is the system git; a package that let it be
            # missing would install a window that can do nothing.
            if ! printf '%s\n' "$depends" | grep -Eq '(^|,)[[:space:]]*git([[:space:]]|,|$)'; then
                printf 'Better Git does not depend on git: %s\n' "$depends" >&2
                exit 1
            fi
            ;;
        better-touchpad)
            # Ticket 88: removal deletes the autostart overrides the Touchpad
            # page wrote for Touchégg and fusuma, and nothing else.
            control="$WORK_DIR/better-touchpad.control"
            mkdir -p "$control"
            dpkg-deb --control "$deb_path" "$control"
            sh -n "$control/postrm" || {
                printf 'The Better Touchpad postrm does not parse as sh\n' >&2
                exit 1
            }
            verify_account_block "Better Touchpad postrm" "$control/postrm"
            grep -qxF "better_os_override_files='touchegg.desktop fusuma.desktop'" "$control/postrm" &&
                grep -qF '&& better_os_forget_autostart_overrides "$1"; } || true' "$control/postrm" || {
                printf 'The Better Touchpad postrm does not remove its autostart overrides\n' >&2
                exit 1
            }
            # The recovery entry point has to work when the configuration is
            # what broke the desktop, so it ships beside the window rather than
            # in a package the user would have to install after the fact.
            grep -q '^Exec=better-touchpad --safe-mode$' \
                "$extract_dir/usr/share/applications/better-touchpad-safe-mode.desktop" || {
                printf 'The safe-mode desktop entry does not enter safe mode\n' >&2
                exit 1
            }
            grep -q '^ExecStart=/usr/bin/better-touchpad-gestured$' \
                "$extract_dir/usr/lib/systemd/user/better-touchpad-gestures.service" || {
                printf 'The gesture user unit does not start the packaged service\n' >&2
                exit 1
            }
            # GNOME finds an extension by the uuid in its metadata matching the
            # directory it is installed in. A mismatch installs a directory the
            # shell will never look at, and nothing else would catch it.
            grep -q "\"uuid\": \"$EXTENSION_UUID\"" \
                "$extract_dir/usr/share/gnome-shell/extensions/$EXTENSION_UUID/metadata.json" || {
                printf 'The shell extension uuid does not match its install directory\n' >&2
                exit 1
            }
            # The extension reads its D-Bus contract from the file beside it, so
            # a package that shipped one without the other would export nothing.
            grep -q 'org.betteros.TouchpadAdapter1.xml' \
                "$extract_dir/usr/share/gnome-shell/extensions/$EXTENSION_UUID/extension.js" || {
                printf 'The packaged extension does not load its interface file\n' >&2
                exit 1
            }
            # The scroll pass-through (ADR 0030). Its security review
            # (engineering/specs/touchpad-input-passthrough-security.md) rests
            # on these lines: the unit can open its own touchpad node and
            # /dev/uinput and no other device, starts the packaged binary, and
            # the account it drops to is created by the package.
            scroll_unit="$extract_dir/usr/lib/systemd/system/better-touchpad-scroll@.service"
            for line in \
                '^ExecStart=/usr/libexec/better-touchpad-scrolld %I$' \
                '^DevicePolicy=closed$' \
                '^DeviceAllow=/dev/input/%I r$' \
                '^DeviceAllow=/dev/uinput w$' \
                '^CapabilityBoundingSet=CAP_SETUID CAP_SETGID$' \
                '^WatchdogSec=' \
                '^PrivateNetwork=yes$' \
                '^BindsTo=dev-input-%i.device$' \
                '^RestartPreventExitStatus=69$' \
                '^After=dev-input-%i.device$'; do
                grep -q "$line" "$scroll_unit" || {
                    printf 'The scroll unit is missing %s\n' "$line" >&2
                    exit 1
                }
            done
            if [[ "$(grep -c '^DeviceAllow=' "$scroll_unit")" != 2 ]]; then
                printf 'The scroll unit allows a device beyond its touchpad and uinput\n' >&2
                exit 1
            fi
            grep -q '^ExecStart=/usr/bin/udevadm trigger --action=change --subsystem-match=input --property-match=ID_INPUT_TOUCHPAD=1$' \
                "$extract_dir/usr/lib/systemd/system/better-touchpad-scroll-coldplug.service" || {
                printf 'The coldplug unit does not trigger the touchpads alone\n' >&2
                exit 1
            }
            grep -q 'ENV{SYSTEMD_WANTS}+="better-touchpad-scroll@%k.service"' \
                "$extract_dir/usr/lib/udev/rules.d/90-better-touchpad-scroll.rules" || {
                printf 'The udev rule does not start a pass-through per touchpad\n' >&2
                exit 1
            }
            scroll_policy="$extract_dir/usr/share/dbus-1/system.d/org.betteros.TouchpadScroll1.conf"
            if [[ "$RELEASE_TARGET" == ubuntu-22.04 ]]; then
                if grep -q 'send_destination_prefix=' "$scroll_policy"; then
                    printf 'The 22.04 bus policy uses an attribute its dbus-daemon cannot read\n' >&2
                    exit 1
                fi
                # Every send rule names one instance's own bus name.
                if grep -E '<allow send_' "$scroll_policy" | grep -Evq 'send_destination="org\.betteros\.TouchpadScroll1\.event[0-9]+"'; then
                    printf 'The 22.04 bus policy allows a send without a pass-through destination\n' >&2
                    exit 1
                fi
                if [[ "$(grep -c 'send_destination="org.betteros.TouchpadScroll1.event' "$scroll_policy")" != 512 ]]; then
                    printf 'The 22.04 bus policy does not name event0 to event511\n' >&2
                    exit 1
                fi
            else
                grep -q 'send_destination_prefix="org.betteros.TouchpadScroll1"' "$scroll_policy" || {
                    printf 'The bus policy does not narrow sends to the pass-through names\n' >&2
                    exit 1
                }
            fi
            grep -q 'own_prefix="org.betteros.TouchpadScroll1"' "$scroll_policy" || {
                printf 'The bus policy does not limit who owns a pass-through name\n' >&2
                exit 1
            }
            grep -q '^u _better-touchpad-scroll ' \
                "$extract_dir/usr/lib/sysusers.d/better-touchpad-scroll.conf" || {
                printf 'The package does not create the pass-through account\n' >&2
                exit 1
            }
            # Installing turns it on and removing stops it: all three scripts
            # carry the fragment.
            scroll_control="$WORK_DIR/better-touchpad-scroll-control"
            dpkg-deb --control "$deb_path" "$scroll_control"
            for script in postinst prerm postrm; do
                sh -n "$scroll_control/$script" || {
                    printf 'better-touchpad %s does not parse as sh\n' "$script" >&2
                    exit 1
                }
                grep -q "^better_os_scroll_$script \"\$@\" || true$" \
                    "$scroll_control/$script" || {
                    printf 'better-touchpad %s does not run the scroll pass-through half\n' "$script" >&2
                    exit 1
                }
            done
            grep -q '<interface name="org.betteros.TouchpadAdapter1">' \
                "$extract_dir/usr/share/gnome-shell/extensions/$EXTENSION_UUID/org.betteros.TouchpadAdapter1.xml" || {
                printf 'The packaged interface file does not declare the adapter interface\n' >&2
                exit 1
            }
            ;;
        better-awake)
            # The tray is a user unit bound to the graphical session, so the
            # manager's update restarts it. An autostart entry beside it would
            # start a second tray.
            if [[ -e "$extract_dir/etc/xdg/autostart/better-awake-tray.desktop" ]]; then
                printf 'The Better Awake package still ships the tray autostart entry\n' >&2
                exit 1
            fi
            grep -q '^ExecStart=/usr/bin/awake-tray$' \
                "$extract_dir/usr/lib/systemd/user/better-awake-tray.service" || {
                printf 'The Better Awake tray unit does not start the packaged tray\n' >&2
                exit 1
            }
            grep -q '^WantedBy=graphical-session.target$' \
                "$extract_dir/usr/lib/systemd/user/better-awake-tray.service" || {
                printf 'The Better Awake tray unit is not bound to the graphical session\n' >&2
                exit 1
            }
            # The window brings a missing tray back by asking for its bus name;
            # that must start the unit, not a second copy of the program.
            grep -q '^SystemdService=better-awake-tray.service$' \
                "$extract_dir/usr/share/dbus-1/services/org.betteros.AwakeTray1.service" || {
                printf 'The Better Awake tray is not activated through its unit\n' >&2
                exit 1
            }
            grep -q '^ExecStart=/usr/bin/better-awake-service$' \
                "$extract_dir/usr/lib/systemd/user/better-awake.service" || {
                printf 'The Better Awake user unit does not start the packaged service\n' >&2
                exit 1
            }
            ;;
        better-monitor)
            grep -q '^ExecStart=/usr/bin/better-monitor-service$' \
                "$extract_dir/usr/lib/systemd/user/better-monitor.service" || {
                printf 'The Better Monitor user unit does not start the packaged service\n' >&2
                exit 1
            }
            # The package ships three executables and only one of them has a
            # window. An entry that launched the service or the command line
            # would put a menu item in the grid that opens nothing.
            grep -q '^Exec=better-monitor$' \
                "$extract_dir/usr/share/applications/io.betteros.Monitor.desktop" || {
                printf 'The Better Monitor desktop entry does not run the window binary\n' >&2
                exit 1
            }
            # The taskbar item is a user unit that starts the packaged program,
            # replaces a stray copy first, and is never an autostart entry
            # (which Better Manager could not stop or restart).
            grep -q '^ExecStart=/usr/bin/better-monitor-tray$' \
                "$extract_dir/usr/lib/systemd/user/better-monitor-tray.service" &&
                grep -q '^ExecStartPre=-/usr/bin/pkill --uid %U ' \
                    "$extract_dir/usr/lib/systemd/user/better-monitor-tray.service" &&
                grep -q '^PartOf=graphical-session.target$' \
                    "$extract_dir/usr/lib/systemd/user/better-monitor-tray.service" &&
                grep -q '^WantedBy=graphical-session.target$' \
                    "$extract_dir/usr/lib/systemd/user/better-monitor-tray.service" || {
                printf 'The Better Monitor taskbar user unit is wrong\n' >&2
                exit 1
            }
            if [[ -e "$extract_dir/etc/xdg/autostart/better-monitor-tray.desktop" ]]; then
                printf 'The Better Monitor taskbar item must not also autostart\n' >&2
                exit 1
            fi
            grep -q '^SystemdService=better-monitor-tray.service$' \
                "$extract_dir/usr/share/dbus-1/services/org.betteros.MonitorTray1.service" &&
                grep -q '^Name=org.betteros.MonitorTray1$' \
                    "$extract_dir/usr/share/dbus-1/services/org.betteros.MonitorTray1.service" || {
                printf 'The Better Monitor taskbar activation file is wrong\n' >&2
                exit 1
            }
            # Asking for the service starts it through its user unit.
            grep -q '^SystemdService=better-monitor.service$' \
                "$extract_dir/usr/share/dbus-1/services/org.betteros.Monitor1.service" &&
                grep -q '^Name=org.betteros.Monitor1$' \
                    "$extract_dir/usr/share/dbus-1/services/org.betteros.Monitor1.service" || {
                printf 'The Better Monitor D-Bus activation file is wrong\n' >&2
                exit 1
            }
            ;;
    esac

    printf 'Verified %s (%s)\n' "$deb_path" "$actual_arch"
done

# The shared GNOME Shell extension (ADR 0018) has no binary and no window: three
# files under the uuid GNOME looks for, and no dependency it does not need.
adapter_name="better-shell-adapter"
SHELL_ADAPTER_UUID="shell-adapter@betteros.org"
if [[ -n "$RELEASE_TARGET" ]]; then
    adapter_paths=("$DIST_DIR/${adapter_name}_"*"_${RELEASE_TARGET}_${EXPECTED_ARCH}.deb")
else
    adapter_paths=("$DIST_DIR/${adapter_name}_"*.deb)
fi
if [[ ${#adapter_paths[@]} -ne 1 ]]; then
    printf 'Expected exactly one target-specific package for %s\n' "$adapter_name" >&2
    exit 1
fi
adapter_path="${adapter_paths[0]}"
adapter_extract="$WORK_DIR/$adapter_name"
if [[ ! -f "$adapter_path" || ! -f "$adapter_path.sha256" ]]; then
    printf 'Missing package or checksum: %s\n' "$adapter_name" >&2
    exit 1
fi
(
    cd "$DIST_DIR"
    sha256sum --check "$(basename "$adapter_path.sha256")"
)
[[ "$(dpkg-deb -f "$adapter_path" Package)" == "$adapter_name" ]] || {
    printf 'Unexpected package name in %s\n' "$adapter_path" >&2
    exit 1
}
adapter_depends="$(dpkg-deb -f "$adapter_path" Depends)"
if [[ -n "$adapter_depends" ]]; then
    printf '%s depends on something it does not need: %s\n' "$adapter_name" "$adapter_depends" >&2
    exit 1
fi
dpkg-deb --extract "$adapter_path" "$adapter_extract"
adapter_dir="usr/share/gnome-shell/extensions/$SHELL_ADAPTER_UUID"
for required_file in \
    "$adapter_dir/metadata.json" \
    "$adapter_dir/extension.js" \
    "$adapter_dir/org.betteros.ShellAdapter1.WindowAttention.xml" \
    usr/share/doc/better-shell-adapter/copyright \
    usr/share/doc/better-shell-adapter/THIRD-PARTY-LICENSES.md; do
    if [[ ! -s "$adapter_extract/$required_file" ]]; then
        printf 'Missing %s in %s\n' "$required_file" "$adapter_name" >&2
        exit 1
    fi
done
# Nothing else: no binary, no unit, no autostart entry.
adapter_files="$(cd "$adapter_extract" && find . -type f | sort)"
if [[ "$(printf '%s\n' "$adapter_files" | wc -l)" -ne 5 ]]; then
    printf '%s ships more than its extension and notices:\n%s\n' "$adapter_name" "$adapter_files" >&2
    exit 1
fi
grep -q "\"uuid\": \"$SHELL_ADAPTER_UUID\"" "$adapter_extract/$adapter_dir/metadata.json" || {
    printf 'The shell adapter uuid does not match its install directory\n' >&2
    exit 1
}
grep -q 'org.betteros.ShellAdapter1.WindowAttention.xml' "$adapter_extract/$adapter_dir/extension.js" || {
    printf 'The packaged shell adapter does not load its interface file\n' >&2
    exit 1
}
grep -q '<interface name="org.betteros.ShellAdapter1.WindowAttention">' \
    "$adapter_extract/$adapter_dir/org.betteros.ShellAdapter1.WindowAttention.xml" || {
    printf 'The packaged interface file does not declare the window attention relay\n' >&2
    exit 1
}
cmp "$ROOT_DIR/LICENSE" "$adapter_extract/usr/share/doc/better-shell-adapter/copyright" >/dev/null || {
    printf 'Project license notice does not match repository LICENSE in %s\n' "$adapter_name" >&2
    exit 1
}
printf 'Verified %s (%s)\n' "$adapter_path" "$EXPECTED_ARCH"

# Better Storage has no window, so it is verified the way the privileged
# service is rather than with the desktop packages: no graphics dependencies,
# a session unit, and the D-Bus activation file its clients reach it through.
storage_name="better-storage"
if [[ -n "$RELEASE_TARGET" ]]; then
    storage_paths=("$DIST_DIR/${storage_name}_"*"_${RELEASE_TARGET}_${EXPECTED_ARCH}.deb")
else
    storage_paths=("$DIST_DIR/${storage_name}_"*.deb)
fi
if [[ ${#storage_paths[@]} -ne 1 ]]; then
    printf 'Expected exactly one target-specific package for %s\n' "$storage_name" >&2
    exit 1
fi
storage_path="${storage_paths[0]}"
storage_extract="$WORK_DIR/$storage_name"

if [[ ! -f "$storage_path" || ! -f "$storage_path.sha256" ]]; then
    printf 'Missing package or checksum: %s\n' "$storage_name" >&2
    exit 1
fi
(
    cd "$DIST_DIR"
    sha256sum --check "$(basename "$storage_path.sha256")"
)

storage_depends="$(dpkg-deb -f "$storage_path" Depends)"
if [[ "$storage_depends" =~ (^|,)[[:space:]]*[^,]*-dev([[:space:]]|,|$) ]]; then
    printf 'Build-time development package leaked into %s: %s\n' "$storage_name" "$storage_depends" >&2
    exit 1
fi
# UDisks2 is a hard dependency, not a recommendation: the service connects to
# it before it owns its bus name, so without it there is no service at all.
for required_dependency in dbus udisks2; do
    if ! printf '%s\n' "$storage_depends" | grep -Eq "(^|,)[[:space:]]*${required_dependency}([[:space:]]|,|$)"; then
        printf 'Missing runtime dependency for %s: %s\n' "$storage_name" "$required_dependency" >&2
        exit 1
    fi
done
if printf '%s\n' "$storage_depends" | grep -Eq 'libwayland|libfontconfig|libxkbcommon'; then
    printf 'Graphics dependency leaked into a package with no window: %s\n' "$storage_depends" >&2
    exit 1
fi

dpkg-deb --extract "$storage_path" "$storage_extract"
for required_file in \
    usr/bin/better-storage-service \
    usr/bin/better-storage-doctor \
    usr/lib/systemd/user/better-storage.service \
    usr/share/dbus-1/services/org.betteros.Storage1.service \
    usr/share/doc/better-storage/copyright \
    usr/share/doc/better-storage/THIRD-PARTY-LICENSES.md; do
    if [[ ! -s "$storage_extract/$required_file" ]]; then
        printf 'Missing %s in %s\n' "$required_file" "$storage_name" >&2
        exit 1
    fi
done
cmp "$ROOT_DIR/LICENSE" "$storage_extract/usr/share/doc/better-storage/copyright" >/dev/null || {
    printf 'Project license notice does not match repository LICENSE in %s\n' "$storage_name" >&2
    exit 1
}
grep -q '^# Third-Party License Notices$' \
    "$storage_extract/usr/share/doc/better-storage/THIRD-PARTY-LICENSES.md" || {
    printf 'Invalid third-party license notice inventory in %s\n' "$storage_name" >&2
    exit 1
}
for required_executable in \
    usr/bin/better-storage-service \
    usr/bin/better-storage-doctor; do
    [[ -x "$storage_extract/$required_executable" ]] || {
        printf '%s is not executable in %s\n' "$required_executable" "$storage_name" >&2
        exit 1
    }
    if ldd "$storage_extract/$required_executable" | grep -q 'not found'; then
        printf 'Unresolved dynamic library in %s: %s\n' "$storage_name" "$required_executable" >&2
        exit 1
    fi
done
grep -q '^Name=org.betteros.Storage1$' \
    "$storage_extract/usr/share/dbus-1/services/org.betteros.Storage1.service" || {
    printf 'The storage D-Bus activation file does not claim the expected bus name\n' >&2
    exit 1
}
grep -q '^ExecStart=/usr/bin/better-storage-service$' \
    "$storage_extract/usr/lib/systemd/user/better-storage.service" || {
    printf 'The Better Storage user unit does not start the packaged service\n' >&2
    exit 1
}
assert_nothing_is_enabled_at_install "$storage_name" "$storage_extract"
assert_user_units_restart_on_upgrade "$storage_name" "$storage_path" "$storage_extract"

printf 'Verified %s (%s)\n' "$storage_path" "$EXPECTED_ARCH"

# The Better OS session (ticket 203) ships for Ubuntu 24.04 bases only. It has
# no window: a launcher GDM starts, a target, units, and package data.
if [[ "$RELEASE_TARGET" != ubuntu-22.04 ]]; then
    session_name="better-os-session"
    if [[ -n "$RELEASE_TARGET" ]]; then
        session_paths=("$DIST_DIR/${session_name}_"*"_${RELEASE_TARGET}_${EXPECTED_ARCH}.deb")
    else
        session_paths=("$DIST_DIR/${session_name}_"*.deb)
    fi
    if [[ ${#session_paths[@]} -ne 1 ]]; then
        printf 'Expected exactly one target-specific package for %s\n' "$session_name" >&2
        exit 1
    fi
    session_path="${session_paths[0]}"
    session_extract="$WORK_DIR/$session_name"
    if [[ ! -f "$session_path" || ! -f "$session_path.sha256" ]]; then
        printf 'Missing package or checksum: %s\n' "$session_name" >&2
        exit 1
    fi
    (
        cd "$DIST_DIR"
        sha256sum --check "$(basename "$session_path.sha256")"
    )
    [[ "$(dpkg-deb -f "$session_path" Installed-Size)" =~ ^[1-9][0-9]*$ ]] || {
        printf 'Missing Installed-Size for %s\n' "$session_name" >&2
        exit 1
    }
    session_depends="$(dpkg-deb -f "$session_path" Depends)"
    if [[ "$session_depends" =~ (^|,)[[:space:]]*[^,]*-dev([[:space:]]|,|$) ]]; then
        printf 'Build-time development package leaked into %s: %s\n' "$session_name" "$session_depends" >&2
        exit 1
    fi
    # The pinned closure (ADR 0038 C2) and Fcitx 5 with Chewing (C4), every
    # one of them: the session runs nothing it does not depend on.
    for required_dependency in \
        adw-gtk3 cosmic-bg cosmic-comp cosmic-greeter cosmic-greeter-daemon cosmic-icons \
        cosmic-idle cosmic-osd cosmic-randr cosmic-settings cosmic-settings-daemon \
        cosmic-theme-bundles pop-sound-theme xdg-desktop-portal-cosmic \
        fcitx5 fcitx5-chewing fcitx5-frontend-gtk3 fcitx5-frontend-gtk4 fcitx5-frontend-qt5 \
        fcitx5-config-qt xdg-desktop-portal-gtk gnome-keyring playerctl better-launcher better-manager \
        gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
        libfontconfig1 libwayland-client0 libwayland-egl1 libwayland-cursor0; do
        if ! printf '%s\n' "$session_depends" | grep -Eq "(^|,)[[:space:]]*${required_dependency}([[:space:]]|,|$)"; then
            printf 'Missing runtime dependency for %s: %s\n' "$session_name" "$required_dependency" >&2
            exit 1
        fi
    done
    dpkg-deb --extract "$session_path" "$session_extract"
    session_shortcuts="usr/share/better-os/session/cosmic/com.system76.CosmicSettings.Shortcuts/v1"
    # Better Screenshot (ticket 253): the program, its portal backend, its
    # D-Bus activation file, and its desktop entry.
    [[ -x "$session_extract/usr/bin/better-screenshot" ]] || {
        printf 'better-screenshot is missing or not executable in %s\n' "$session_name" >&2
        exit 1
    }
    if ldd "$session_extract/usr/bin/better-screenshot" | grep -q 'not found'; then
        printf 'Unresolved dynamic library in better-screenshot\n' >&2
        exit 1
    fi
    grep -qxF 'Exec=/usr/bin/better-screenshot --portal' \
        "$session_extract/usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.betteros.Screenshot.service" &&
        grep -qxF 'DBusName=org.freedesktop.impl.portal.desktop.betteros.Screenshot' \
            "$session_extract/usr/share/xdg-desktop-portal/portals/betteros-screenshot.portal" &&
        grep -qxF 'org.freedesktop.impl.portal.Screenshot=betteros-screenshot;' \
            "$session_extract/usr/share/xdg-desktop-portal/betteros-portals.conf" || {
        printf 'The Screenshot portal is not wired to Better Screenshot\n' >&2
        exit 1
    }
    if ((DESKTOP_VALIDATE)); then
        desktop-file-validate "$session_extract/usr/share/applications/io.betteros.Screenshot.desktop" || {
            printf 'Invalid desktop entry for Better Screenshot\n' >&2
            exit 1
        }
    fi
    for required_file in \
        usr/libexec/better-os/session/start \
        usr/share/wayland-sessions/better-os.desktop \
        usr/lib/systemd/user/better-os-session.target \
        usr/lib/systemd/user/better-os-session-autostart.target \
        usr/lib/systemd/user/tracker-miner-fs-3.service.d/better-os-session.conf \
        usr/share/dconf/profile/betteros \
        usr/share/xdg-desktop-portal/betteros-portals.conf \
        "$session_shortcuts/defaults" \
        "$session_shortcuts/system_actions" \
        usr/share/doc/better-os-session/copyright \
        usr/share/doc/better-os-session/THIRD-PARTY-LICENSES.md; do
        if [[ ! -s "$session_extract/$required_file" ]]; then
            printf 'Missing %s in %s\n' "$required_file" "$session_name" >&2
            exit 1
        fi
    done
    cmp "$ROOT_DIR/LICENSE" "$session_extract/usr/share/doc/better-os-session/copyright" >/dev/null || {
        printf 'Project license notice does not match repository LICENSE in %s\n' "$session_name" >&2
        exit 1
    }
    grep -q '^# Third-Party License Notices$' \
        "$session_extract/usr/share/doc/better-os-session/THIRD-PARTY-LICENSES.md" || {
        printf 'Invalid third-party license notice inventory in %s\n' "$session_name" >&2
        exit 1
    }
    [[ -x "$session_extract/usr/libexec/better-os/session/start" ]] || {
        printf 'The session launcher is not executable in %s\n' "$session_name" >&2
        exit 1
    }
    if ldd "$session_extract/usr/libexec/better-os/session/start" | grep -q 'not found'; then
        printf 'Unresolved dynamic library in %s\n' "$session_name" >&2
        exit 1
    fi
    "$session_extract/usr/libexec/better-os/session/start" --version >/dev/null || {
        printf 'The session launcher does not answer --version\n' >&2
        exit 1
    }
    # GDM runs exactly the launcher, and the session declares Better OS first.
    session_file="$session_extract/usr/share/wayland-sessions/better-os.desktop"
    for line in \
        'Exec=/usr/libexec/better-os/session/start' \
        'TryExec=/usr/libexec/better-os/session/start' \
        'Name=Better OS' \
        'DesktopNames=BetterOS;COSMIC'; do
        grep -qxF "$line" "$session_file" || {
            printf 'The session file does not say %s\n' "$line" >&2
            exit 1
        }
    done
    # Not desktop-file-validate: DesktopNames is the display managers' key,
    # not the desktop-entry specification's, and the validator refuses it.
    # The target binds graphical-session.target, which is what starts and
    # stops every existing Better OS unit with the session.
    session_target="$session_extract/usr/lib/systemd/user/better-os-session.target"
    for line in \
        'BindsTo=graphical-session.target' \
        'Wants=graphical-session-pre.target' \
        'ConditionPathExists=%t/better-os/session/restore.json'; do
        grep -qxF "$line" "$session_target" || {
            printf 'better-os-session.target does not say %s\n' "$line" >&2
            exit 1
        }
    done
    # A condition does not cover what a unit wants, so the XDG autostart
    # target and Tracker, which carry no condition of ours, are wanted only by
    # the second target the launcher starts, never by the first, which a
    # start under GNOME would then pull them in with.
    if grep -qE '^(Wants|Requires)=(xdg-desktop-autostart\.target|tracker-miner-fs-3\.service)$' \
        "$session_target"; then
        printf 'better-os-session.target pulls in autostart or Tracker unconditioned\n' >&2
        exit 1
    fi
    autostart_target="$session_extract/usr/lib/systemd/user/better-os-session-autostart.target"
    for line in \
        'PartOf=better-os-session.target' \
        'ConditionPathExists=%t/better-os/session/restore.json' \
        'Wants=xdg-desktop-autostart.target' \
        'Before=xdg-desktop-autostart.target' \
        'Wants=tracker-miner-fs-3.service'; do
        grep -qxF "$line" "$autostart_target" || {
            printf 'better-os-session-autostart.target does not say %s\n' "$line" >&2
            exit 1
        }
    done
    grep -qxF 'user-db:betteros' "$session_extract/usr/share/dconf/profile/betteros" &&
        [[ "$(head -1 "$session_extract/usr/share/dconf/profile/betteros")" == 'user-db:betteros' ]] &&
        grep -qxF 'user-db:user' "$session_extract/usr/share/dconf/profile/betteros" || {
        printf 'The betteros dconf profile is not user-db:betteros over user-db:user\n' >&2
        exit 1
    }
    grep -qxF 'default=cosmic;gtk;' "$session_extract/usr/share/xdg-desktop-portal/betteros-portals.conf" &&
        grep -qxF 'org.freedesktop.impl.portal.Secret=gnome-keyring;' \
            "$session_extract/usr/share/xdg-desktop-portal/betteros-portals.conf" || {
        printf 'betteros-portals.conf does not name COSMIC, GTK, and the Secret backend\n' >&2
        exit 1
    }
    # Every unit of the session is the target's: started by it, stopped with
    # it, and never by graphical-session.target, which would start it under
    # GNOME too.
    session_units=("$session_extract"/usr/lib/systemd/user/*.service)
    if ((${#session_units[@]} == 0)); then
        printf '%s ships no unit\n' "$session_name" >&2
        exit 1
    fi
    for unit in "${session_units[@]}" "$session_target"; do
        if grep -Eq '^WantedBy=.*graphical-session\.target' "$unit"; then
            printf '%s is WantedBy=graphical-session.target and would start under GNOME\n' "${unit##*/}" >&2
            exit 1
        fi
    done
    # Nothing of the session starts outside one: the target and each unit
    # require the record the launcher writes (ticket 203's review).
    in_session='ConditionPathExists=%t/better-os/session/restore.json'
    for unit in "${session_units[@]}" "$session_target"; do
        grep -qxF "$in_session" "$unit" || {
            printf '%s can start without a Better OS session (no %s)\n' "${unit##*/}" "$in_session" >&2
            exit 1
        }
    done
    for unit in "${session_units[@]}"; do
        case "${unit##*/}" in
            # The one unit that runs in any session, to put back what a
            # session that ended without its launcher left.
            better-os-session-leftovers.service)
                # GNOME's own early target too: a session whose launcher and
                # guard both died leaves graphical-session-pre.target active.
                grep -qxF 'WantedBy=graphical-session-pre.target gnome-session-pre.target' "$unit" &&
                    grep -qxF 'Before=graphical-session-pre.target gnome-session-pre.target' "$unit" || {
                    printf 'The leftovers unit does not run in every session\n' >&2
                    exit 1
                }
                continue
                ;;
            # Wanted by the target; it stops the target when the launcher
            # ends, and puts the environment back.
            better-os-session-guard.service)
                grep -qxF 'Wants=better-os-session-guard.service' "$session_target" &&
                    grep -qxF 'ExecStopPost=/usr/libexec/better-os/session/start --restore' "$unit" || {
                    printf 'The guard does not hold the target or put the environment back\n' >&2
                    exit 1
                }
                ;;
            *)
                grep -qxF "Wants=${unit##*/}" "$session_target" || {
                    printf 'better-os-session.target does not start %s\n' "${unit##*/}" >&2
                    exit 1
                }
                ;;
        esac
        grep -qxF 'PartOf=better-os-session.target' "$unit" || {
            printf '%s does not stop with better-os-session.target\n' "${unit##*/}" >&2
            exit 1
        }
    done
    session_control="$WORK_DIR/$session_name-control"
    dpkg-deb --control "$session_path" "$session_control"
    grep -qxF "better_os_always_on_units='better-os-session-leftovers.service'" "$session_control/postinst" || {
        printf 'The leftovers unit is not enabled for every person at install\n' >&2
        exit 1
    }
    # dconf's default-equivalent profile, which D-Bus activation names after
    # the session, ships in better-manager (which the session depends on) so
    # it never leaves with the session.
    if [[ -e "$session_extract/usr/share/dconf/profile/betteros-default" ]]; then
        printf 'betteros-default must ship in better-manager, not in %s\n' "$session_name" >&2
        exit 1
    fi
    assert_nothing_is_enabled_at_install "$session_name" "$session_extract"
    assert_user_units_restart_on_upgrade "$session_name" "$session_path" "$session_extract"
    printf 'Verified %s (%s)\n' "$session_path" "$EXPECTED_ARCH"
fi

# The privileged service is packaged differently from the desktop applications:
# it has no graphics dependencies, its binary lives in /usr/libexec because a
# person never starts it, and it is the only package that ships the policy and
# transport files that decide who may change this machine.
daemon_name="better-manager-daemon"
if [[ -n "$RELEASE_TARGET" ]]; then
    daemon_paths=("$DIST_DIR/${daemon_name}_"*"_${RELEASE_TARGET}_${EXPECTED_ARCH}.deb")
else
    daemon_paths=("$DIST_DIR/${daemon_name}_"*.deb)
fi
if [[ ${#daemon_paths[@]} -ne 1 ]]; then
    printf 'Expected exactly one target-specific package for %s\n' "$daemon_name" >&2
    exit 1
fi
daemon_path="${daemon_paths[0]}"
daemon_extract="$WORK_DIR/$daemon_name"

if [[ ! -f "$daemon_path" || ! -f "$daemon_path.sha256" ]]; then
    printf 'Missing package or checksum: %s\n' "$daemon_name" >&2
    exit 1
fi
(
    cd "$DIST_DIR"
    sha256sum --check "$(basename "$daemon_path.sha256")"
)

daemon_depends="$(dpkg-deb -f "$daemon_path" Depends)"
[[ "$(dpkg-deb -f "$daemon_path" Installed-Size)" =~ ^[1-9][0-9]*$ ]] || {
    printf 'Missing Installed-Size for %s\n' "$daemon_name" >&2
    exit 1
}
if [[ "$daemon_depends" =~ (^|,)[[:space:]]*[^,]*-dev([[:space:]]|,|$) ]]; then
    printf 'Build-time development package leaked into %s: %s\n' "$daemon_name" "$daemon_depends" >&2
    exit 1
fi
for required_dependency in dbus apt dpkg; do
    if ! printf '%s\n' "$daemon_depends" | grep -Eq "(^|,)[[:space:]]*${required_dependency}([[:space:]]|,|$)"; then
        printf 'Missing runtime dependency for %s: %s\n' "$daemon_name" "$required_dependency" >&2
        exit 1
    fi
done
if printf '%s\n' "$daemon_depends" | grep -Eq 'libwayland|libfontconfig|libxkbcommon'; then
    printf 'Graphics dependency leaked into the privileged service: %s\n' "$daemon_depends" >&2
    exit 1
fi

dpkg-deb --extract "$daemon_path" "$daemon_extract"
for required_file in \
    usr/libexec/better-manager-daemon \
    usr/lib/systemd/system/better-manager-daemon.service \
    usr/lib/systemd/system/better-hardware-restore.service \
    usr/lib/systemd/system/better-greeter-watch.service \
    usr/share/dbus-1/system-services/org.betteros.Manager1.service \
    usr/share/dbus-1/system.d/org.betteros.Manager1.conf \
    usr/share/polkit-1/actions/org.betteros.manager.policy \
    usr/lib/systemd/system-sleep/better-os-usb-recovery \
    usr/share/doc/better-manager-daemon/copyright \
    usr/share/doc/better-manager-daemon/THIRD-PARTY-LICENSES.md; do
    if [[ ! -s "$daemon_extract/$required_file" ]]; then
        printf 'Missing %s in %s\n' "$required_file" "$daemon_name" >&2
        exit 1
    fi
done
[[ -x "$daemon_extract/usr/libexec/better-manager-daemon" ]] || {
    printf 'The privileged service binary is not executable\n' >&2
    exit 1
}

# Ticket 101 (ADR 0046): the sleep hook is executable, hands both of
# systemd-sleep's arguments to the daemon's fixed subcommand, and carries no
# logic of its own: no module command, no sysfs path, no condition.
usb_hook="$daemon_extract/usr/lib/systemd/system-sleep/better-os-usb-recovery"
[[ -x "$usb_hook" ]] || {
    printf 'The USB-C sleep hook is not executable\n' >&2
    exit 1
}
if [[ "$(grep -v '^#' "$usb_hook" | grep -v '^$')" != 'exec /usr/libexec/better-manager-daemon --after-sleep "$1" "$2"' ]]; then
    printf 'The USB-C sleep hook must only exec the daemon with --after-sleep\n' >&2
    exit 1
fi
for action in org.betteros.manager.usb-c-reload org.betteros.manager.usb-controller-rebind \
    org.betteros.manager.usb-recovery-settings; do
    grep -q "$action" "$daemon_extract/usr/share/polkit-1/actions/org.betteros.manager.policy" || {
        printf 'The polkit policy does not declare %s\n' "$action" >&2
        exit 1
    }
done
grep -q 'send_interface="org.betteros.UsbRecovery1"' \
    "$daemon_extract/usr/share/dbus-1/system.d/org.betteros.Manager1.conf" || {
    printf 'The bus policy does not let callers reach org.betteros.UsbRecovery1\n' >&2
    exit 1
}

# The unit must stay D-Bus activated. An [Install] section would mean it runs
# at boot, which is not what a package manager should do.
if grep -q '^\[Install\]' "$daemon_extract/usr/lib/systemd/system/better-manager-daemon.service"; then
    printf 'The privileged service must not be enabled at boot\n' >&2
    exit 1
fi
grep -q '^BusName=org.betteros.Manager1$' \
    "$daemon_extract/usr/lib/systemd/system/better-manager-daemon.service" || {
    printf 'The privileged service unit does not claim the expected bus name\n' >&2
    exit 1
}
grep -q 'org.betteros.manager.apply-transaction' \
    "$daemon_extract/usr/share/polkit-1/actions/org.betteros.manager.policy" || {
    printf 'The polkit policy does not declare the apply action\n' >&2
    exit 1
}
# ADR 0014: the repair has its own action. A daemon that asks polkit for an
# action its policy does not declare is refused every time.
grep -q 'org.betteros.manager.repair-package-system' \
    "$daemon_extract/usr/share/polkit-1/actions/org.betteros.manager.policy" || {
    printf 'The polkit policy does not declare the repair action\n' >&2
    exit 1
}

# Ticket 86: each hardware control has its own polkit action, the bus policy
# lets callers reach the interface, /sys stays read-only to the daemon (the
# writes go through a transient helper unit, ADR 0029), and the boot-time
# restore is enabled by the postinst.
for action in org.betteros.manager.set-charge-limit org.betteros.manager.set-fan-mode; do
    grep -q "$action" "$daemon_extract/usr/share/polkit-1/actions/org.betteros.manager.policy" || {
        printf 'The polkit policy does not declare %s\n' "$action" >&2
        exit 1
    }
done
grep -q 'send_interface="org.betteros.Hardware1"' \
    "$daemon_extract/usr/share/dbus-1/system.d/org.betteros.Manager1.conf" || {
    printf 'The bus policy does not let callers reach org.betteros.Hardware1\n' >&2
    exit 1
}
# Ticket 127 (ADR 0032): the drive choices have their own polkit action,
# the bus policy lets callers reach Drives1, and removing the package removes
# every fstab line and udev rule it wrote.
grep -q 'org.betteros.manager.drive-mounting' \
    "$daemon_extract/usr/share/polkit-1/actions/org.betteros.manager.policy" || {
    printf 'The polkit policy does not declare org.betteros.manager.drive-mounting\n' >&2
    exit 1
}
grep -q 'send_interface="org.betteros.Drives1"' \
    "$daemon_extract/usr/share/dbus-1/system.d/org.betteros.Manager1.conf" || {
    printf 'The bus policy does not let callers reach org.betteros.Drives1\n' >&2
    exit 1
}
dpkg-deb --ctrl-tarfile "$daemon_path" | tar -xO ./prerm \
    | grep -q -- '/usr/libexec/better-manager-daemon --remove-drive-entries' || {
    printf "The daemon's prerm does not remove the drive entries it wrote\n" >&2
    exit 1
}
# Ticket 136 (ADR 0034): the keyboard colour has its own polkit action, the
# boot-time restore starts for a stored colour as well as a stored limit, and
# removal gives the keyboard back to its firmware and deletes the choice.
grep -q 'org.betteros.manager.keyboard-lighting' \
    "$daemon_extract/usr/share/polkit-1/actions/org.betteros.manager.policy" || {
    printf 'The polkit policy does not declare org.betteros.manager.keyboard-lighting\n' >&2
    exit 1
}
for condition in hardware.json keyboard-lighting.json; do
    grep -qx "ConditionPathExists=|/var/lib/better-os/$condition" \
        "$daemon_extract/usr/lib/systemd/system/better-hardware-restore.service" || {
        printf 'The restore unit does not start for a stored %s\n' "$condition" >&2
        exit 1
    }
done
dpkg-deb --ctrl-tarfile "$daemon_path" | tar -xO ./prerm \
    | grep -q -- '/usr/libexec/better-manager-daemon --release-hardware' || {
    printf "The daemon's prerm does not give the keyboard back to its firmware\n" >&2
    exit 1
}
dpkg-deb --ctrl-tarfile "$daemon_path" | tar -xO ./postrm \
    | grep -q -- 'rm -f /var/lib/better-os/keyboard-lighting.json' || {
    printf "The daemon's postrm does not delete the keyboard colour it kept\n" >&2
    exit 1
}
dpkg-deb --ctrl-tarfile "$daemon_path" | tar -xO ./postrm \
    | grep -q -- '/var/lib/better-os/hardware.json /var/lib/better-os/hardware-before.json' || {
    printf "The daemon's postrm does not delete the charge limit it kept on removal\n" >&2
    exit 1
}
# No udev rule hands a hidraw node to anyone (ADR 0034: the daemon's helper
# opens it, never the session).
if find "$daemon_extract" -path '*/udev/rules.d/*' -type f -print -quit | grep -q .; then
    printf 'The daemon package ships a udev rule; ADR 0034 grants no hidraw access\n' >&2
    exit 1
fi
for unit in better-manager-daemon.service better-hardware-restore.service better-greeter-watch.service; do
    unit_file="$daemon_extract/usr/lib/systemd/system/$unit"
    if ! grep -qx 'BindReadOnlyPaths=/sys' "$unit_file" \
        || ! grep -qx 'ProtectKernelTunables=yes' "$unit_file" \
        || grep -Eq '^(ReadWritePaths|BindPaths)=.*/sys' "$unit_file"; then
        printf '%s must keep /sys read-only and open nothing under it (ADR 0029)\n' "$unit" >&2
        exit 1
    fi
done
grep -q '^ExecStart=/usr/libexec/better-manager-daemon --restore-hardware$' \
    "$daemon_extract/usr/lib/systemd/system/better-hardware-restore.service" || {
    printf 'The restore unit does not run the daemon with --restore-hardware\n' >&2
    exit 1
}
dpkg-deb --ctrl-tarfile "$daemon_path" | tar -xO ./postinst | grep -q 'enable better-hardware-restore.service' || {
    printf 'The daemon postinst does not enable better-hardware-restore.service\n' >&2
    exit 1
}

# Ticket 140 (ADR 0033): the login screen watch runs the daemon's own mode,
# is off the boot's critical path (no default dependencies, so wanting it
# adds no After= to graphical.target), has a hard start timeout, and is
# enabled on install and disabled with its records removed on removal. Its
# off switch has its own polkit action and the bus policy lets callers reach
# it.
watch_unit="$daemon_extract/usr/lib/systemd/system/better-greeter-watch.service"
for line in \
    'ExecStart=/usr/libexec/better-manager-daemon --watch-login-screen' \
    'Type=oneshot' \
    'RemainAfterExit=yes' \
    'DefaultDependencies=no' \
    'TimeoutStartSec=180' \
    'WantedBy=graphical.target' \
    'StateDirectoryMode=0755'; do
    grep -qx "$line" "$watch_unit" || {
        printf 'better-greeter-watch.service lacks %s\n' "$line" >&2
        exit 1
    }
done
if grep -Eq '^(After|Requires|BindsTo|Before)=.*(gdm|display-manager|graphical)' "$watch_unit"; then
    printf 'better-greeter-watch.service must not be ordered against GDM or graphical.target\n' >&2
    exit 1
fi
grep -q 'org.betteros.manager.login-screen-watch' \
    "$daemon_extract/usr/share/polkit-1/actions/org.betteros.manager.policy" || {
    printf 'The polkit policy does not declare org.betteros.manager.login-screen-watch\n' >&2
    exit 1
}
grep -q 'send_interface="org.betteros.BootWatch1"' \
    "$daemon_extract/usr/share/dbus-1/system.d/org.betteros.Manager1.conf" || {
    printf 'The bus policy does not let callers reach org.betteros.BootWatch1\n' >&2
    exit 1
}
# Enabled on a first install, and on an upgrade only if it was enabled, so
# an administrator's disable survives (packaging/maintainer/greeter-watch.sh,
# tested by packaging/tests/greeter-watch.test.sh).
dpkg-deb --ctrl-tarfile "$daemon_path" | tar -xO ./postinst \
    | grep -q '^    better_os_greeter_watch_configure "${2:-}"$' || {
    printf 'The daemon postinst does not configure better-greeter-watch.service\n' >&2
    exit 1
}
dpkg-deb --ctrl-tarfile "$daemon_path" | tar -xO ./postinst | grep -q 'was-enabled' || {
    printf 'The daemon postinst re-enables better-greeter-watch.service unconditionally\n' >&2
    exit 1
}
dpkg-deb --ctrl-tarfile "$daemon_path" | tar -xO ./prerm | grep -q '^    better_os_greeter_watch_disable$' || {
    printf 'The daemon prerm does not disable better-greeter-watch.service\n' >&2
    exit 1
}
dpkg-deb --ctrl-tarfile "$daemon_path" | tar -xO ./postrm | grep -q 'rm -rf /var/lib/better-os/boot-watch' || {
    printf 'The daemon postrm does not remove the login screen watch records\n' >&2
    exit 1
}

# Ticket 105: the daemon is restarted by an upgrade from outside Better
# Manager, never stopped by one, and never stopped or restarted from inside its
# own unit, where that would kill the dpkg run installing it.
daemon_control="$WORK_DIR/$daemon_name-control"
dpkg-deb --control "$daemon_path" "$daemon_control"
for script in postinst prerm postrm; do
    sh -n "$daemon_control/$script" || {
        printf 'The %s of %s does not parse as sh\n' "$script" "$daemon_name" >&2
        exit 1
    }
done
grep -q '! better_os_daemon_transaction_in_progress; then' "$daemon_control/postinst" || {
    printf 'The daemon postinst can restart a daemon in the middle of a transaction\n' >&2
    exit 1
}
grep -q 'try-restart better-manager-daemon.service' "$daemon_control/postinst" || {
    printf 'The daemon postinst does not restart a running daemon after an upgrade\n' >&2
    exit 1
}
for script in postinst prerm; do
    grep -q '! inside_daemon_unit' "$daemon_control/$script" || {
        printf 'The daemon %s can stop the unit it runs inside\n' "$script" >&2
        exit 1
    }
done
grep -q '^    remove | deconfigure)$' "$daemon_control/prerm" || {
    printf 'The daemon prerm stops the daemon on an upgrade\n' >&2
    exit 1
}

if ldd "$daemon_extract/usr/libexec/better-manager-daemon" | grep -q 'not found'; then
    printf 'Unresolved dynamic library in %s\n' "$daemon_name" >&2
    exit 1
fi

printf 'Verified %s (%s)\n' "$daemon_path" "$EXPECTED_ARCH"

# The boot splash (ADR 0048): a plymouth two-step theme and nothing else. Its
# images are generated, so the check reads what the package holds rather than
# trusting the build: the theme file with no end animation in any mode, every
# image two-step looks up, the 60 frames, and maintainer scripts that switch
# the default.plymouth alternative and rebuild every kernel's initramfs.
splash_name="better-boot-splash"
if [[ -n "$RELEASE_TARGET" ]]; then
    splash_paths=("$DIST_DIR/${splash_name}_"*"_${RELEASE_TARGET}_${EXPECTED_ARCH}.deb")
else
    splash_paths=("$DIST_DIR/${splash_name}_"*.deb)
fi
if [[ ${#splash_paths[@]} -ne 1 ]]; then
    printf 'Expected exactly one target-specific package for %s\n' "$splash_name" >&2
    exit 1
fi
splash_path="${splash_paths[0]}"
splash_extract="$WORK_DIR/$splash_name"
splash_control="$WORK_DIR/$splash_name.control"
if [[ ! -f "$splash_path" || ! -f "$splash_path.sha256" ]]; then
    printf 'Missing package or checksum: %s\n' "$splash_name" >&2
    exit 1
fi
(
    cd "$DIST_DIR"
    sha256sum --check "$(basename "$splash_path.sha256")"
)
[[ "$(dpkg-deb -f "$splash_path" Package)" == "$splash_name" ]] || {
    printf 'Unexpected package name in %s\n' "$splash_path" >&2
    exit 1
}
[[ "$(dpkg-deb -f "$splash_path" Architecture)" == "$EXPECTED_ARCH" ]] || {
    printf '%s is not built for %s\n' "$splash_name" "$EXPECTED_ARCH" >&2
    exit 1
}
[[ "$(dpkg-deb -f "$splash_path" Depends)" == "plymouth, plymouth-label, initramfs-tools" ]] || {
    printf '%s depends on %s\n' "$splash_name" "$(dpkg-deb -f "$splash_path" Depends)" >&2
    exit 1
}
[[ "$(dpkg-deb -f "$splash_path" Installed-Size)" =~ ^[1-9][0-9]*$ ]] || {
    printf '%s has no Installed-Size\n' "$splash_name" >&2
    exit 1
}
dpkg-deb --extract "$splash_path" "$splash_extract"
dpkg-deb --control "$splash_path" "$splash_control"
splash_dir="usr/share/plymouth/themes/better-os"
for required_file in \
    "$splash_dir/better-os.plymouth" \
    "$splash_dir/better-os.grub" \
    "$splash_dir/watermark.png" \
    "$splash_dir/lock.png" \
    "$splash_dir/entry.png" \
    "$splash_dir/bullet.png" \
    "$splash_dir/capslock.png" \
    usr/share/doc/better-boot-splash/copyright \
    usr/share/doc/better-boot-splash/THIRD-PARTY-LICENSES.md; do
    if [[ ! -s "$splash_extract/$required_file" ]]; then
        printf 'Missing %s in %s\n' "$required_file" "$splash_name" >&2
        exit 1
    fi
done
frames=("$splash_extract/$splash_dir"/throbber-*.png)
if [[ ${#frames[@]} -ne 60 ]]; then
    printf '%s has %d animation frames, not 60\n' "$splash_name" "${#frames[@]}" >&2
    exit 1
fi
for index in $(seq -f '%04g' 1 60); do
    [[ -s "$splash_extract/$splash_dir/throbber-$index.png" ]] || {
        printf '%s lacks throbber-%s.png\n' "$splash_name" "$index" >&2
        exit 1
    }
done
# Every image is a PNG, and the watermark and every frame are the same size,
# which is what puts the light on the mark.
for image in "$splash_extract/$splash_dir"/*.png; do
    [[ "$(head -c 8 "$image" | od -An -tx1 | tr -d ' \n')" == 89504e470d0a1a0a ]] || {
        printf '%s is not a PNG\n' "$image" >&2
        exit 1
    }
done
png_size() { od -An -tu1 -j16 -N8 "$1" | tr -s ' ' | sed 's/^ //'; }
watermark_size="$(png_size "$splash_extract/$splash_dir/watermark.png")"
for frame in "${frames[@]}"; do
    [[ "$(png_size "$frame")" == "$watermark_size" ]] || {
        printf '%s is not the size of the watermark\n' "$frame" >&2
        exit 1
    }
done
# Nothing else: the theme, its grub colour, its images, and the notices. No
# background.png (a frame covers the mark with the flat background colour,
# which a background image would show through) and no box.png (the field has
# no card).
unexpected="$(
    cd "$splash_extract" && find . -type f | sed 's|^\./||' | grep -Ev \
        "^($splash_dir/(better-os\.(plymouth|grub)|(watermark|lock|entry|bullet|capslock)\.png|throbber-[0-9]{4}\.png)|usr/share/doc/better-boot-splash/(copyright|THIRD-PARTY-LICENSES\.md))$" || true
)"
if [[ -n "$unexpected" ]]; then
    printf '%s ships files it should not:\n%s\n' "$splash_name" "$unexpected" >&2
    exit 1
fi
splash_direction="$(tr -d '[:space:]' < "$ROOT_DIR/packaging/boot-splash/directions/DEFAULT")"
splash_theme_source="$ROOT_DIR/packaging/boot-splash/directions/$splash_direction.plymouth"
if [[ ! -f "$splash_theme_source" ]]; then
    printf 'packaging/boot-splash/directions/DEFAULT names no theme file: %s\n' "$splash_direction" >&2
    exit 1
fi
theme_file="$splash_extract/$splash_dir/better-os.plymouth"
grep -qx 'ModuleName=two-step' "$theme_file" &&
    grep -qx "ImageDir=/$splash_dir" "$theme_file" || {
    printf 'The boot splash theme is not a two-step theme reading its own directory\n' >&2
    exit 1
}
for mode in boot-up shutdown reboot updates system-upgrade firmware-upgrade system-reset; do
    awk -v group="[$mode]" '
        $0 == group { inside = 1; next }
        /^\[/ { inside = 0 }
        inside && $0 == "UseEndAnimation=false" { found = 1 }
        END { exit found ? 0 : 1 }
    ' "$theme_file" || {
        printf 'The boot splash mode %s does not turn its end animation off\n' "$mode" >&2
        exit 1
    }
done
if grep -Eiq '^UseEndAnimation=(1|y|yes|true)$' "$theme_file"; then
    printf 'The boot splash turns an end animation on\n' >&2
    exit 1
fi
cmp "$splash_theme_source" "$theme_file" >/dev/null || {
    printf 'The packaged theme file is not packaging/boot-splash/directions/%s.plymouth\n' "$splash_direction" >&2
    exit 1
}
# The frames cover the mark with the background, which is invisible only on
# one flat colour.
[[ "$(sed -n 's/^BackgroundStartColor=//p' "$theme_file")" == "$(sed -n 's/^BackgroundEndColor=//p' "$theme_file")" ]] || {
    printf 'The boot splash background is not one flat colour\n' >&2
    exit 1
}
# shellcheck disable=SC2016 # the maintainer script's own text, unexpanded
grep -qF 'update-alternatives --install "$better_os_boot_splash_link" default.plymouth' "$splash_control/postinst" &&
    grep -qF -- '--slave "$better_os_boot_splash_grub_link" default.plymouth.grub' "$splash_control/postinst" &&
    grep -qx "better_os_boot_splash_priority=300" "$splash_control/postinst" &&
    grep -qx 'better_os_boot_splash_postinst "$@"' "$splash_control/postinst" || {
    printf 'The boot splash postinst does not register the default.plymouth alternative at 300\n' >&2
    exit 1
}
# shellcheck disable=SC2016 # the maintainer script's own text, unexpanded
grep -qF 'update-alternatives --remove default.plymouth "$better_os_boot_splash_theme"' "$splash_control/prerm" &&
    grep -qx 'better_os_boot_splash_prerm "$@"' "$splash_control/prerm" || {
    printf 'The boot splash prerm does not remove its alternative\n' >&2
    exit 1
}
for script in postinst prerm; do
    grep -qF 'update-initramfs -u -k all' "$splash_control/$script" &&
        grep -qF 'systemd-run --quiet --wait --pipe --collect' "$splash_control/$script" || {
        printf 'The boot splash %s does not rebuild every initramfs outside the daemon sandbox\n' "$script" >&2
        exit 1
    }
    # One named unit, so two rebuilds never run at once.
    grep -qF "better_os_boot_splash_unit='better-boot-splash-initramfs'" "$splash_control/$script" &&
        grep -qF -- '--unit="$better_os_boot_splash_unit"' "$splash_control/$script" || {
        printf 'The boot splash %s does not rebuild in the named unit\n' "$script" >&2
        exit 1
    }
done
# A failed rebuild fails an install but only warns on removal, and purge
# forgets the checksum stamp.
grep -qE '^ +better_os_boot_splash_rebuild warn$' "$splash_control/prerm" &&
    grep -qE '^ +better_os_boot_splash_rebuild strict$' "$splash_control/postinst" &&
    grep -qx 'better_os_boot_splash_postrm "$@"' "$splash_control/postrm" || {
    printf 'The boot splash scripts do not fail installs and warn on removals, or postrm is missing\n' >&2
    exit 1
}
cmp "$ROOT_DIR/LICENSE" "$splash_extract/usr/share/doc/better-boot-splash/copyright" >/dev/null || {
    printf 'Project license notice does not match repository LICENSE in %s\n' "$splash_name" >&2
    exit 1
}
printf 'Verified %s (%s)\n' "$splash_path" "$EXPECTED_ARCH"
