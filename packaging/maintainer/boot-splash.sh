# shellcheck shell=sh
# better-boot-splash's maintainer scripts (engineering/specs/boot-splash.md,
# ADR 0048): the Better OS splash is chosen the Debian way, as one candidate
# of the `default.plymouth` alternative, and the initramfs of every installed
# kernel is rebuilt whenever what it carries changes.
#
# Appended to the package's postinst, prerm and postrm by
# packaging/build-deb.sh, which then calls better_os_boot_splash_postinst,
# _prerm or _postrm with the script's own arguments. Every command is looked
# up on PATH and every path is a variable, so packaging/tests/boot-splash.test.sh
# drives it against a scratch alternatives database and stand-ins for the
# rest.
#
# - postinst configure registers the theme at priority 300. Ubuntu's themes
#   are at 100 to 110, Zorin's zorin-logo at 200, and the hand-made
#   zorin-logo-noend ticket 139 suggested at 210, so in automatic mode the
#   Better OS splash is chosen. An alternative someone set by hand (manual
#   mode) stays theirs: update-alternatives --install never changes a manual
#   choice.
# - The initramfs is rebuilt only when the splash it carries changes: when
#   configuring makes this theme the selected one, when it stays selected but
#   its files changed (a checksum of the theme directory is kept in
#   $better_os_boot_splash_stamp after each rebuild that carried it), and
#   after a removal that took the selected theme away. `-k all`, because a
#   machine keeps more than one kernel and `-u` alone rebuilds only the
#   newest.
# - A failed rebuild fails the install (postinst configure), so Better
#   Manager rolls it back. On removal and on dpkg's abort paths a failed
#   rebuild is a warning that names the command to run, and the removal goes
#   on: update-initramfs writes the new image beside the old one and renames
#   it only when it is complete, so a failed rebuild leaves the old initramfs
#   in place and bootable, and a removal that could not finish would leave
#   the package impossible to remove or roll back.
# - prerm remove takes the theme out of the alternative, so update-alternatives
#   goes back to the best remaining candidate (automatic mode) or keeps the
#   person's own choice (manual mode), and rebuilds then, while the theme's
#   files are still on disk but no longer referenced. The stamp goes with it;
#   postrm purge deletes it too.
#
# The rebuild runs in a transient system unit, always named
# better-boot-splash-initramfs.service, when systemd is running and this is
# not a chroot. Better Manager installs packages from inside
# better-manager-daemon.service, whose ProtectKernelModules=yes makes
# /usr/lib/modules inaccessible to everything it runs, dpkg's maintainer
# scripts included; mkinitramfs there would find no modules and build an
# initramfs without drivers. A transient unit runs in PID 1's context with
# the whole file system, as the touchpad package's coldplug unit does. The
# fixed name means two rebuilds never run at once: while one is running, the
# script waits for it (up to 15 minutes) and then starts its own, because the
# one running may have read the theme before this one changed it. If dpkg is
# killed while the unit runs, the unit runs to the end on its own (it belongs
# to PID 1, not to dpkg) and is then unloaded (--collect); the package stays
# half-configured and `dpkg --configure -a` runs this again. In a chroot or a
# container without systemd the rebuild runs in place.

better_os_boot_splash_link='/usr/share/plymouth/themes/default.plymouth'
better_os_boot_splash_grub_link='/usr/share/plymouth/themes/default.grub'
better_os_boot_splash_dir="${better_os_boot_splash_dir:-/usr/share/plymouth/themes/better-os}"
better_os_boot_splash_theme='/usr/share/plymouth/themes/better-os/better-os.plymouth'
better_os_boot_splash_grub='/usr/share/plymouth/themes/better-os/better-os.grub'
better_os_boot_splash_priority=300
better_os_boot_splash_stamp="${better_os_boot_splash_stamp:-/var/lib/better-os/boot-splash.sha256}"
better_os_boot_splash_unit='better-boot-splash-initramfs'
better_os_boot_splash_wait_seconds="${better_os_boot_splash_wait_seconds:-900}"

# The theme the alternative selects now, or nothing.
better_os_boot_splash_selected() {
    update-alternatives --query default.plymouth 2>/dev/null | sed -n 's/^Value: //p'
}

better_os_boot_splash_register() {
    update-alternatives --install "$better_os_boot_splash_link" default.plymouth \
        "$better_os_boot_splash_theme" "$better_os_boot_splash_priority" \
        --slave "$better_os_boot_splash_grub_link" default.plymouth.grub \
        "$better_os_boot_splash_grub"
}

# One checksum of every file in the theme directory, names included.
better_os_boot_splash_checksum() {
    (
        cd "$better_os_boot_splash_dir" 2>/dev/null || exit 0
        find . -type f | LC_ALL=C sort | while IFS= read -r file; do
            sha256sum "$file"
        done | sha256sum | cut -d' ' -f1
    )
}

better_os_boot_splash_unit_active() {
    systemctl is-active --quiet "$better_os_boot_splash_unit.service" 2>/dev/null
}

# Waits until no rebuild of this package runs, or the limit passes.
better_os_boot_splash_wait_for_unit() {
    waited=0
    while better_os_boot_splash_unit_active; do
        if [ "$waited" -ge "$better_os_boot_splash_wait_seconds" ]; then
            echo "better-boot-splash: an earlier initramfs rebuild is still running after ${waited}s" >&2
            return 1
        fi
        sleep 1
        waited=$((waited + 1))
    done
}

# Rebuilds every kernel's initramfs; returns non-zero when that failed.
better_os_boot_splash_run_rebuild() {
    if ! command -v update-initramfs >/dev/null 2>&1; then
        echo "better-boot-splash: update-initramfs is not installed; the initramfs was not rebuilt" >&2
        return 0
    fi
    if [ -d "${better_os_boot_splash_systemd_dir:-/run/systemd/system}" ] &&
        command -v systemd-run >/dev/null 2>&1 &&
        ! systemd-detect-virt --quiet --chroot 2>/dev/null; then
        attempts=0
        while :; do
            better_os_boot_splash_wait_for_unit || return 1
            if systemd-run --quiet --wait --pipe --collect --service-type=exec \
                --unit="$better_os_boot_splash_unit" \
                --property=Description="Rebuild the initramfs for the Better OS boot splash" \
                update-initramfs -u -k all; then
                return 0
            fi
            # Another run took the name between the wait and the start: wait
            # for it and start again. Any other failure is the rebuild's own.
            attempts=$((attempts + 1))
            if better_os_boot_splash_unit_active && [ "$attempts" -lt 3 ]; then
                continue
            fi
            return 1
        done
    fi
    update-initramfs -u -k all
}

# Rebuilds and records what the initramfs now carries. With `strict`, a
# failure fails the script; otherwise it is a warning.
better_os_boot_splash_rebuild() {
    if better_os_boot_splash_run_rebuild; then
        if [ "$(better_os_boot_splash_selected)" = "$better_os_boot_splash_theme" ]; then
            mkdir -p "$(dirname "$better_os_boot_splash_stamp")"
            better_os_boot_splash_checksum > "$better_os_boot_splash_stamp"
        else
            rm -f "$better_os_boot_splash_stamp"
        fi
        return 0
    fi
    if [ "$1" = strict ]; then
        echo "better-boot-splash: rebuilding the initramfs failed" >&2
        return 1
    fi
    echo "better-boot-splash: warning: rebuilding the initramfs failed; the previous initramfs is still in place and boots. Run 'sudo update-initramfs -u -k all' to bring the splash up to date." >&2
    rm -f "$better_os_boot_splash_stamp"
    return 0
}

# postinst configure [old-version] | abort-remove | abort-upgrade | abort-deconfigure
better_os_boot_splash_postinst() {
    case "$1" in
        configure | abort-remove | abort-deconfigure)
            before="$(better_os_boot_splash_selected)"
            better_os_boot_splash_register
            if [ "$(better_os_boot_splash_selected)" != "$better_os_boot_splash_theme" ]; then
                return 0
            fi
            if [ "$before" = "$better_os_boot_splash_theme" ] &&
                [ -f "$better_os_boot_splash_stamp" ] &&
                [ "$(cat "$better_os_boot_splash_stamp")" = "$(better_os_boot_splash_checksum)" ]; then
                return 0
            fi
            if [ "$1" = configure ]; then
                better_os_boot_splash_rebuild strict
            else
                better_os_boot_splash_rebuild warn
            fi
            ;;
    esac
}

# prerm remove | deconfigure | upgrade | failed-upgrade
better_os_boot_splash_prerm() {
    case "$1" in
        remove | deconfigure)
            was_selected=no
            if [ "$(better_os_boot_splash_selected)" = "$better_os_boot_splash_theme" ]; then
                was_selected=yes
            fi
            update-alternatives --remove default.plymouth "$better_os_boot_splash_theme"
            rm -f "$better_os_boot_splash_stamp"
            if [ "$was_selected" = yes ]; then
                better_os_boot_splash_rebuild warn
            fi
            ;;
    esac
}

# postrm remove | purge | upgrade | failed-upgrade | abort-install | abort-upgrade | disappear
better_os_boot_splash_postrm() {
    case "$1" in
        purge | remove | disappear)
            rm -f "$better_os_boot_splash_stamp"
            rmdir "$(dirname "$better_os_boot_splash_stamp")" 2>/dev/null || true
            ;;
    esac
}
