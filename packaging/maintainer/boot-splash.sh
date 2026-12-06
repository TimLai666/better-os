# shellcheck shell=sh
# better-boot-splash's maintainer scripts (engineering/specs/boot-splash.md,
# ADR 0048): the Better OS splash is chosen the Debian way, as one candidate
# of the `default.plymouth` alternative, and the initramfs of every installed
# kernel is rebuilt whenever what it carries changes.
#
# Appended to the package's postinst and prerm by packaging/build-deb.sh,
# which then calls better_os_boot_splash_postinst or _prerm with the script's
# own arguments. Every command is looked up on PATH, so
# packaging/tests/boot-splash.test.sh drives it against a scratch
# alternatives database and stand-ins for the rest.
#
# - postinst configure registers the theme at priority 300. Ubuntu's themes
#   are at 100 to 110, Zorin's zorin-logo at 200, and the hand-made
#   zorin-logo-noend ticket 139 suggested at 210, so in automatic mode the
#   Better OS splash is chosen. An alternative someone set by hand (manual
#   mode) stays theirs: update-alternatives --install never changes a manual
#   choice.
# - The initramfs is rebuilt only when the splash it carries changes: after
#   an install or an upgrade that leaves this theme selected, and after a
#   removal that took the selected theme away. `-k all`, because a machine
#   keeps more than one kernel and `-u` alone rebuilds only the newest.
# - prerm remove takes the theme out of the alternative, so update-alternatives
#   goes back to the best remaining candidate (automatic mode) or keeps the
#   person's own choice (manual mode), and rebuilds then, while the theme's
#   files are still on disk but no longer referenced. If that rebuild fails,
#   the removal fails and dpkg calls postinst abort-remove, which puts the
#   theme back.
#
# The rebuild runs in a transient system unit when systemd is running and this
# is not a chroot. Better Manager installs packages from inside
# better-manager-daemon.service, whose ProtectKernelModules=yes makes
# /usr/lib/modules inaccessible to everything it runs, dpkg's maintainer
# scripts included; mkinitramfs there would find no modules and build an
# initramfs without drivers. A transient unit runs in PID 1's context with
# the whole file system, as the touchpad package's coldplug unit does. In a
# chroot or a container without systemd it runs in place.

better_os_boot_splash_link='/usr/share/plymouth/themes/default.plymouth'
better_os_boot_splash_grub_link='/usr/share/plymouth/themes/default.grub'
better_os_boot_splash_theme='/usr/share/plymouth/themes/better-os/better-os.plymouth'
better_os_boot_splash_grub='/usr/share/plymouth/themes/better-os/better-os.grub'
better_os_boot_splash_priority=300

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

better_os_boot_splash_rebuild() {
    if ! command -v update-initramfs >/dev/null 2>&1; then
        echo "better-boot-splash: update-initramfs is not installed; the initramfs was not rebuilt" >&2
        return 0
    fi
    if [ -d "${better_os_boot_splash_systemd_dir:-/run/systemd/system}" ] &&
        command -v systemd-run >/dev/null 2>&1 &&
        ! systemd-detect-virt --quiet --chroot 2>/dev/null; then
        systemd-run --quiet --wait --pipe --collect --service-type=exec \
            --property=Description="Rebuild the initramfs for the Better OS boot splash" \
            update-initramfs -u -k all
    else
        update-initramfs -u -k all
    fi
}

# postinst configure [old-version] | abort-remove | abort-upgrade | abort-deconfigure
better_os_boot_splash_postinst() {
    case "$1" in
        configure | abort-remove | abort-deconfigure)
            better_os_boot_splash_register
            if [ "$(better_os_boot_splash_selected)" = "$better_os_boot_splash_theme" ]; then
                better_os_boot_splash_rebuild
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
            if [ "$was_selected" = yes ]; then
                better_os_boot_splash_rebuild
            fi
            ;;
    esac
}
