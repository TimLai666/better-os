#!/usr/bin/env bash
# shellcheck disable=SC2015 # checks read "test && pass || fail"
# The boot splash on a machine that has no plymouth yet (ticket 325's open
# P1), inside the disposable container run.sh starts from the image built
# with WITH_PLYMOUTH=0: systemd as PID 1, initramfs-tools and a kernel, and
# plymouth, plymouth-label and plymouth-theme-spinner downloaded into apt's
# cache but not installed.
#
# It installs better-boot-splash the way Better Manager does, from inside a
# unit sandboxed like better-manager-daemon.service, so apt installs plymouth
# there too. plymouth's own postinst and initramfs-tools' trigger run
# update-initramfs inside that sandbox, where ProtectKernelModules=yes hides
# /usr/lib/modules; the boot splash's own rebuild runs outside it. This
# counts the kernel modules in every initramfs afterwards and says whether a
# module-less initramfs was left behind.
#
# The finding is reported, not enforced: what to do about rebuilds that
# other packages run inside the daemon's sandbox is the owner's decision
# (ticket 325). Set BETTER_OS_P1_FIXED=1 once it is fixed, and a module-less
# initramfs fails the check.
#
#   check-fresh.sh /opt/better-boot-splash.deb
set -Eeuo pipefail
# A step that stops the check says which one, instead of ending it silently.
# shellcheck disable=SC2317 # called by the ERR trap
on_error() {
    local rc=$?
    printf 'FAIL: line %s stopped the check: %s (exit %s)\n' "${BASH_LINENO[0]}" "$BASH_COMMAND" "$rc" >&2
}
trap on_error ERR

if [[ "${BETTER_OS_E2E_CONTAINER:-}" != 1 ]]; then
    printf 'This check installs plymouth and rebuilds the initramfs; run it through run.sh\n' >&2
    exit 2
fi
DEB="${1:?the better-boot-splash package}"
WORK="$(mktemp -d)"
FAILURES=0
fail() { printf 'FAIL: %s\n' "$1" >&2; FAILURES=$((FAILURES + 1)); }
pass() { printf 'ok: %s\n' "$1"; }

SANDBOX=(
    -p ProtectHome=yes -p PrivateTmp=yes -p ProtectKernelModules=yes
    -p ProtectKernelTunables=yes -p BindReadOnlyPaths=/sys -p ProtectKernelLogs=yes
    -p ProtectClock=yes -p ProtectControlGroups=yes -p RestrictRealtime=yes
    -p RestrictNamespaces=yes -p LockPersonality=yes -p SystemCallArchitectures=native
    -p "RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK" -p DevicePolicy=closed
)
as_daemon() {
    systemd-run --quiet --wait --pipe --collect --service-type=exec \
        -E DEBIAN_FRONTEND=noninteractive "${SANDBOX[@]}" "$@"
}
modules_in() { lsinitramfs "$1" | grep -c '\.ko' || true; }

if dpkg-query -W -f '${Status}' plymouth 2>/dev/null | grep -q 'install ok installed'; then
    fail 'plymouth is already installed, so this image cannot show the case'
fi
declare -A before
for initrd in /boot/initrd.img-*; do
    before[$initrd]="$(modules_in "$initrd")"
    printf 'before: %s has %s modules\n' "$initrd" "${before[$initrd]}"
done

as_daemon apt-get install -y "$DEB" >"$WORK/install.log" 2>&1 &&
    pass 'apt installs the package and plymouth from inside the daemon-like sandbox' ||
    { cat "$WORK/install.log" >&2; fail 'the install failed'; }
grep -E 'update-initramfs|initramfs|W: ' "$WORK/install.log" | sed 's/^/  log: /' || true

moduleless=0
for initrd in /boot/initrd.img-*; do
    count="$(modules_in "$initrd")"
    printf 'after: %s has %s modules (%s before)\n' "$initrd" "$count" "${before[$initrd]:-none}"
    if [[ "$count" -eq 0 ]]; then
        moduleless=$((moduleless + 1))
    fi
done
if ((moduleless > 0)); then
    printf 'P1 REPRODUCED: %d initramfs image(s) have no kernel modules after installing through the daemon-like sandbox\n' "$moduleless"
    if [[ "${BETTER_OS_P1_FIXED:-}" == 1 ]]; then
        fail 'an initramfs was left without modules'
    fi
else
    printf 'P1 NOT REPRODUCED: every initramfs kept its modules\n'
fi

rm -rf "$WORK"
if ((FAILURES > 0)); then
    printf '%d failure(s)\n' "$FAILURES" >&2
    exit 1
fi
printf 'The fresh-host check finished.\n'
