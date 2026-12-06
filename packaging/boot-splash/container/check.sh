#!/usr/bin/env bash
# shellcheck disable=SC2015 # checks read "test && pass || fail"
# The boot splash's end-to-end check (ADR 0048), inside the disposable
# container packaging/boot-splash/container/run.sh starts: systemd as PID 1, a
# real dpkg, apt, update-alternatives, plymouth, initramfs-tools, and a kernel.
# It installs and removes the built better-boot-splash package the way Better
# Manager does, from inside a unit sandboxed like better-manager-daemon.service,
# and reads what really ended up in every kernel's initramfs.
#
#   check.sh /opt/better-boot-splash.deb
#
# It changes the alternatives and the initramfs of the machine it runs on, so
# it refuses to run anywhere but that container.
set -Eeuo pipefail
# A step that stops the check says which one, instead of ending it silently.
# shellcheck disable=SC2317 # called by the ERR trap
on_error() {
    local rc=$?
    printf 'FAIL: line %s stopped the check: %s (exit %s)\n' "${BASH_LINENO[0]}" "$BASH_COMMAND" "$rc" >&2
}
trap on_error ERR

if [[ "${BETTER_OS_E2E_CONTAINER:-}" != 1 ]]; then
    printf 'This check changes the boot splash and the initramfs; run it through run.sh\n' >&2
    exit 2
fi
DEB="${1:?the better-boot-splash package}"
THEMES=/usr/share/plymouth/themes
OURS="$THEMES/better-os/better-os.plymouth"
STANDIN="$THEMES/noend-standin/noend-standin.plymouth"
BGRT="$THEMES/bgrt/bgrt.plymouth"
WORK="$(mktemp -d)"
FAILURES=0
fail() { printf 'FAIL: %s\n' "$1" >&2; FAILURES=$((FAILURES + 1)); }
pass() { printf 'ok: %s\n' "$1"; }

selected() { update-alternatives --query default.plymouth | sed -n 's/^Value: //p'; }
status() { update-alternatives --query default.plymouth | sed -n 's/^Status: //p'; }

# The properties of better-manager-daemon.service that reach what it runs:
# packaging/daemon/better-manager-daemon.service. ProtectKernelModules= is
# the one that matters here: it makes /usr/lib/modules inaccessible.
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

# Two kernels, as on a real machine after an update: the image's own and a
# copy under another version, each with its own initramfs.
first="$(find /lib/modules -mindepth 1 -maxdepth 1 -printf '%f\n' | sort | head -n 1)"
second="${first}-second"
if [[ ! -d "/lib/modules/$second" ]]; then
    cp -a "/lib/modules/$first" "/lib/modules/$second"
    cp "/boot/vmlinuz-$first" "/boot/vmlinuz-$second"
    [[ -f "/boot/config-$first" ]] && cp "/boot/config-$first" "/boot/config-$second"
    update-initramfs -c -k "$second" >/dev/null 2>&1
fi
KERNELS=("$first" "$second")

# The mimic is real: inside the sandbox the modules cannot be read.
if as_daemon test -r "/usr/lib/modules/$first/modules.dep"; then
    fail 'the daemon-like sandbox can read /usr/lib/modules, so it proves nothing'
else
    pass 'inside the daemon-like sandbox /usr/lib/modules is unreadable'
fi

# A stand-in for the hand-made zorin-logo-noend (ticket 139) at priority 210.
mkdir -p "$THEMES/noend-standin"
sed 's/^Name=.*/Name=Stand-in at 210/' "$THEMES/spinner/spinner.plymouth" > "$STANDIN"
update-alternatives --install "$THEMES/default.plymouth" default.plymouth "$STANDIN" 210 >/dev/null
update-initramfs -u -k all >/dev/null 2>&1

# An initramfs with no theme lists nothing; the checks below say what is
# missing rather than stopping here.
themes_in() {
    local listing
    listing="$(lsinitramfs "/boot/initrd.img-$1")"
    { grep 'usr/share/plymouth/themes' <<<"$listing" || true; } | sort
}
modules_in() { lsinitramfs "/boot/initrd.img-$1" | grep -c '\.ko' || true; }
default_in() {
    local dir="$WORK/unpacked-$1"
    rm -rf "$dir"
    unmkinitramfs "/boot/initrd.img-$1" "$dir"
    find "$dir" -path '*/usr/share/plymouth/themes/default.plymouth' -print -quit
}
snapshot() {
    local label="$1" kernel
    for kernel in "${KERNELS[@]}"; do
        themes_in "$kernel" > "$WORK/$label-$kernel.themes"
        modules_in "$kernel" > "$WORK/$label-$kernel.modules"
        stat -c %Y "/boot/initrd.img-$kernel" > "$WORK/$label-$kernel.mtime"
    done
}

[[ "$(selected)" == "$STANDIN" ]] && pass 'the stand-in at 210 is selected before install' ||
    fail "before install: $(selected)"
snapshot before

# Install the way Better Manager does: apt inside the daemon's sandbox. The
# container has no network, so nothing is downloaded; apt-get's --no-download
# would hand dpkg the package's bare file name, which it refuses ("Pathname
# to install is not absolute").
as_daemon apt-get install -y "$DEB" >"$WORK/install.log" 2>&1 &&
    pass 'apt installs the package from inside the daemon-like sandbox' ||
    { cat "$WORK/install.log" >&2; fail 'the install failed'; }
[[ "$(selected)" == "$OURS" ]] && pass 'the Better OS splash is the selected alternative' ||
    fail "after install: $(selected)"
[[ "$(status)" == auto ]] && pass 'the alternative stays automatic' || fail "status: $(status)"
for kernel in "${KERNELS[@]}"; do
    listing="$(themes_in "$kernel")"
    for file in better-os.plymouth watermark.png throbber-0001.png throbber-0060.png entry.png bullet.png lock.png capslock.png; do
        grep -q "usr/share/plymouth/themes/better-os/$file$" <<<"$listing" ||
            fail "the initramfs of $kernel lacks $file"
    done
    [[ "$(modules_in "$kernel")" -gt 0 && "$(modules_in "$kernel")" == "$(cat "$WORK/before-$kernel.modules")" ]] &&
        pass "the initramfs of $kernel kept its $(modules_in "$kernel") modules" ||
        fail "the initramfs of $kernel has $(modules_in "$kernel") modules, $(cat "$WORK/before-$kernel.modules") before"
    link="$(default_in "$kernel")"
    target="$(readlink "$link" || true)"
    [[ "$target" == "$OURS" ]] && pass "the initramfs of $kernel boots the Better OS splash" ||
        fail "default.plymouth in the initramfs of $kernel points at '$target'"
    theme_file="$(dirname "$link")/better-os/better-os.plymouth"
    [[ "$(grep -c '^UseEndAnimation=false$' "$theme_file")" == 7 ]] &&
        ! grep -q '^UseEndAnimation=true' "$theme_file" &&
        pass "every mode in the initramfs of $kernel has UseEndAnimation=false" ||
        fail "the theme in the initramfs of $kernel has an end animation"
done
[[ -s /var/lib/better-os/boot-splash.sha256 ]] && pass 'the install records what the initramfs carries' ||
    fail 'no checksum stamp after the install'

# Installing the same package again (an upgrade that changes no theme file)
# rebuilds nothing.
snapshot installed
sleep 1
as_daemon apt-get install -y --reinstall "$DEB" >"$WORK/reinstall.log" 2>&1 &&
    pass 'apt reinstalls the package' || { cat "$WORK/reinstall.log" >&2; fail 'the reinstall failed'; }
for kernel in "${KERNELS[@]}"; do
    [[ "$(stat -c %Y "/boot/initrd.img-$kernel")" == "$(cat "$WORK/installed-$kernel.mtime")" ]] &&
        pass "an unchanged upgrade leaves the initramfs of $kernel alone" ||
        fail "an unchanged upgrade rebuilt the initramfs of $kernel"
done
[[ "$(selected)" == "$OURS" ]] && pass 'still selected after the upgrade' || fail "after reinstall: $(selected)"

# Remove the same way: everything goes back.
as_daemon apt-get remove -y better-boot-splash >"$WORK/remove.log" 2>&1 &&
    pass 'apt removes the package from inside the daemon-like sandbox' ||
    { cat "$WORK/remove.log" >&2; fail 'the removal failed'; }
[[ "$(selected)" == "$STANDIN" ]] && pass 'removal gives the stand-in at 210 back' ||
    fail "after removal: $(selected)"
update-alternatives --list default.plymouth | grep -qxF "$OURS" &&
    fail 'the Better OS theme is still a candidate' || pass 'the Better OS theme is no longer a candidate'
for kernel in "${KERNELS[@]}"; do
    themes_in "$kernel" > "$WORK/after-$kernel.themes"
    cmp -s "$WORK/before-$kernel.themes" "$WORK/after-$kernel.themes" &&
        pass "the initramfs of $kernel carries exactly the themes it had before" ||
        { diff "$WORK/before-$kernel.themes" "$WORK/after-$kernel.themes" >&2 || true; fail "the initramfs of $kernel differs"; }
    [[ "$(readlink "$(default_in "$kernel")")" == "$STANDIN" ]] &&
        pass "the initramfs of $kernel boots the stand-in again" || fail "the initramfs of $kernel does not boot the stand-in"
done
[[ ! -e "$THEMES/better-os" ]] && pass 'the theme directory is gone' || fail 'the theme directory is left behind'
[[ ! -e /var/lib/better-os/boot-splash.sha256 ]] && pass 'the checksum stamp is gone' || fail 'the stamp outlived removal'

# The person chose the Better OS theme by hand (manual mode), then removes
# the package: the alternative falls back to the best remaining candidate in
# automatic mode, and every initramfs follows.
as_daemon apt-get install -y "$DEB" >"$WORK/install-ours.log" 2>&1 ||
    { cat "$WORK/install-ours.log" >&2; fail 'the install before choosing by hand failed'; }
update-alternatives --set default.plymouth "$OURS" >/dev/null
[[ "$(status)" == manual ]] && pass 'the Better OS theme is chosen by hand' || fail "status: $(status)"
as_daemon apt-get remove -y better-boot-splash >"$WORK/remove-ours.log" 2>&1 ||
    { cat "$WORK/remove-ours.log" >&2; fail 'removing a hand-chosen splash failed'; }
[[ "$(selected)" == "$STANDIN" && "$(status)" == auto ]] &&
    pass 'removing a hand-chosen splash falls back to the stand-in, automatically' ||
    fail "after removing a hand-chosen splash: $(selected) $(status)"
for kernel in "${KERNELS[@]}"; do
    [[ "$(readlink "$(default_in "$kernel")")" == "$STANDIN" ]] &&
        pass "the initramfs of $kernel follows the fallback" || fail "the initramfs of $kernel kept the removed theme"
done

# A removal whose rebuild fails still removes the package, warns with the
# command to run, and leaves the old initramfs in place.
as_daemon apt-get install -y "$DEB" >"$WORK/install-fail.log" 2>&1 ||
    { cat "$WORK/install-fail.log" >&2; fail 'the install before the failing rebuild failed'; }
snapshot failing
mkdir -p /usr/local/sbin
printf '#!/bin/sh\necho "update-initramfs: failing on purpose" >&2\nexit 1\n' > /usr/local/sbin/update-initramfs
chmod 0755 /usr/local/sbin/update-initramfs
sleep 1
as_daemon apt-get remove -y better-boot-splash >"$WORK/remove-fail.log" 2>&1 &&
    pass 'a removal whose rebuild fails still succeeds' ||
    { cat "$WORK/remove-fail.log" >&2; fail 'a failing rebuild blocked the removal'; }
grep -q "sudo update-initramfs -u -k all" "$WORK/remove-fail.log" &&
    pass 'it warns and names the command' || fail 'no warning about the failed rebuild'
dpkg-query -W -f '${Status}' better-boot-splash 2>/dev/null | grep -q 'not-installed\|config-files' &&
    pass 'the package is removed, not half-configured' || fail "status: $(dpkg-query -W -f '${Status}' better-boot-splash 2>&1)"
[[ "$(selected)" == "$STANDIN" ]] && pass 'the alternative moved anyway' || fail "after the failed rebuild: $(selected)"
for kernel in "${KERNELS[@]}"; do
    [[ "$(stat -c %Y "/boot/initrd.img-$kernel")" == "$(cat "$WORK/failing-$kernel.mtime")" ]] &&
        [[ "$(modules_in "$kernel")" -gt 0 ]] &&
        pass "the initramfs of $kernel is the previous one, intact" || fail "the initramfs of $kernel changed"
done
rm -f /usr/local/sbin/update-initramfs
update-initramfs -u -k all >/dev/null 2>&1

# A choice made by hand is never taken over, and nothing is rebuilt for it.
update-alternatives --set default.plymouth "$BGRT" >/dev/null
update-initramfs -u -k all >/dev/null 2>&1
snapshot manual
sleep 1
as_daemon apt-get install -y "$DEB" >"$WORK/install-manual.log" 2>&1 ||
    { cat "$WORK/install-manual.log" >&2; fail 'the install in manual mode failed'; }
[[ "$(selected)" == "$BGRT" && "$(status)" == manual ]] &&
    pass 'a manual choice survives the install' || fail "manual install: $(selected) $(status)"
as_daemon apt-get purge -y better-boot-splash >"$WORK/purge-manual.log" 2>&1 ||
    { cat "$WORK/purge-manual.log" >&2; fail 'the purge in manual mode failed'; }
[[ "$(selected)" == "$BGRT" && "$(status)" == manual ]] &&
    pass 'a manual choice survives the purge' || fail "manual purge: $(selected) $(status)"
for kernel in "${KERNELS[@]}"; do
    [[ "$(stat -c %Y "/boot/initrd.img-$kernel")" == "$(cat "$WORK/manual-$kernel.mtime")" ]] &&
        pass "the initramfs of $kernel was not rebuilt for a splash it does not show" ||
        fail "the initramfs of $kernel was rebuilt in manual mode"
done
[[ ! -e /var/lib/better-os/boot-splash.sha256 ]] && pass 'purge leaves no stamp' || fail 'the stamp outlived purge'

rm -rf "$WORK"
if ((FAILURES > 0)); then
    printf '%d failure(s)\n' "$FAILURES" >&2
    exit 1
fi
printf 'The boot splash installs, boots in every initramfs, and removes cleanly.\n'
