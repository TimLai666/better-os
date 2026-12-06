#!/usr/bin/env bash
# shellcheck disable=SC1091,SC2015,SC2016 # the fragment is sourced by path at run time; checks read "test && pass || fail"; single quotes hold the stand-ins' own expansions
# Drives packaging/maintainer/boot-splash.sh (ADR 0047) with the real
# update-alternatives on a scratch root (--root, --admindir, --log all inside
# it) and stand-ins for update-initramfs, systemd-run and systemd-detect-virt
# that only record what they were asked. Nothing outside the scratch
# directory is read or written, and no real systemd or initramfs is touched.
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf -- "$WORK_DIR"' EXIT
FAILURES=0
fail() { printf 'FAIL: %s\n' "$1" >&2; FAILURES=$((FAILURES + 1)); }
pass() { printf 'ok: %s\n' "$1"; }

REAL_ALTERNATIVES="$(command -v update-alternatives)"
THEMES='/usr/share/plymouth/themes'
OURS="$THEMES/better-os/better-os.plymouth"
ZORIN="$THEMES/zorin-logo/zorin-logo.plymouth"
NOEND="$THEMES/zorin-logo-noend/zorin-logo-noend.plymouth"
BGRT="$THEMES/bgrt/bgrt.plymouth"
SCRATCH="$WORK_DIR/root"
STUBS="$WORK_DIR/stubs"
LOG="$WORK_DIR/calls"

setup() {
    rm -rf -- "$SCRATCH" "$STUBS"
    : > "$LOG"
    for theme in better-os zorin-logo zorin-logo-noend bgrt; do
        mkdir -p "$SCRATCH$THEMES/$theme"
        printf '[Plymouth Theme]\nModuleName=two-step\n' > "$SCRATCH$THEMES/$theme/$theme.plymouth"
        printf 'clear\n' > "$SCRATCH$THEMES/$theme/$theme.grub"
    done
    mkdir -p "$SCRATCH/etc/alternatives" "$SCRATCH/var/lib/dpkg/alternatives" "$SCRATCH/var/log" "$STUBS"
    mkdir -p "$WORK_DIR/systemd"
    # The alternatives this machine (Zorin OS 18) has, and the hand-made one
    # ticket 139 suggested.
    alternatives --install "$THEMES/default.plymouth" default.plymouth "$BGRT" 110
    alternatives --install "$THEMES/default.plymouth" default.plymouth "$ZORIN" 200 \
        --slave "$THEMES/default.grub" default.plymouth.grub "$THEMES/zorin-logo/zorin-logo.grub"
    alternatives --install "$THEMES/default.plymouth" default.plymouth "$NOEND" 210 \
        --slave "$THEMES/default.grub" default.plymouth.grub "$THEMES/zorin-logo/zorin-logo.grub"

    cat > "$STUBS/update-alternatives" <<EOF
#!/bin/sh
exec "$REAL_ALTERNATIVES" --root "$SCRATCH" --admindir "$SCRATCH/var/lib/dpkg/alternatives" --log "$SCRATCH/var/log/alternatives.log" "\$@"
EOF
    cat > "$STUBS/update-initramfs" <<EOF
#!/bin/sh
echo "update-initramfs \$*" >> "$LOG"
exit "\${STUB_INITRAMFS_STATUS:-0}"
EOF
    cat > "$STUBS/systemd-run" <<EOF
#!/bin/sh
echo "systemd-run \$*" >> "$LOG"
exit "\${STUB_INITRAMFS_STATUS:-0}"
EOF
    cat > "$STUBS/systemd-detect-virt" <<EOF
#!/bin/sh
exit "\${STUB_CHROOT:-1}"
EOF
    chmod 0755 "$STUBS"/*
}

alternatives() {
    "$REAL_ALTERNATIVES" --root "$SCRATCH" --admindir "$SCRATCH/var/lib/dpkg/alternatives" \
        --log "$SCRATCH/var/log/alternatives.log" "$@" >/dev/null
}

selected() {
    "$REAL_ALTERNATIVES" --root "$SCRATCH" --admindir "$SCRATCH/var/lib/dpkg/alternatives" \
        --query default.plymouth | sed -n 's/^Value: //p'
}

status() {
    "$REAL_ALTERNATIVES" --root "$SCRATCH" --admindir "$SCRATCH/var/lib/dpkg/alternatives" \
        --query default.plymouth | sed -n 's/^Status: //p'
}

# Runs one maintainer script action the way build-deb.sh writes it.
run() {
    local function_name="$1"
    shift
    env PATH="$STUBS:/usr/bin:/bin" \
        better_os_boot_splash_systemd_dir="${SYSTEMD_DIR:-$WORK_DIR/systemd}" \
        sh -e -c '. "$1"; shift; "$@"' sh "$ROOT_DIR/packaging/maintainer/boot-splash.sh" \
        "better_os_boot_splash_$function_name" "$@" 2>"$WORK_DIR/stderr"
}

rebuilds() { grep -c 'update-initramfs' "$LOG" || true; }

# 1. A fresh install outranks Zorin's theme and the hand-made one, and
#    rebuilds every kernel's initramfs through a transient unit.
setup
run postinst configure && pass 'postinst configure succeeds' || fail 'postinst configure failed'
[ "$(selected)" = "$OURS" ] && pass 'the Better OS theme is selected' || fail "selected: $(selected)"
[ "$(status)" = auto ] && pass 'the alternative stays automatic' || fail "status: $(status)"
grep -qx 'systemd-run --quiet --wait --pipe --collect --service-type=exec --property=Description=Rebuild the initramfs for the Better OS boot splash update-initramfs -u -k all' "$LOG" &&
    pass 'the initramfs of every kernel is rebuilt in a transient unit' || fail "calls: $(cat "$LOG")"
[ "$(rebuilds)" = 1 ] && pass 'one rebuild' || fail "rebuilds: $(rebuilds)"
[ "$(readlink "$SCRATCH/etc/alternatives/default.plymouth.grub")" = "$THEMES/better-os/better-os.grub" ] &&
    pass 'the grub slave follows' || fail 'the grub slave does not point at the Better OS file'

# 2. An upgrade (configure again) keeps it and rebuilds for the new images;
#    prerm upgrade changes nothing.
: > "$LOG"
run prerm upgrade 0.2.18 && [ ! -s "$LOG" ] && [ "$(selected)" = "$OURS" ] &&
    pass 'prerm upgrade changes nothing' || fail 'prerm upgrade acted'
run postinst configure 0.2.17 && [ "$(rebuilds)" = 1 ] && [ "$(selected)" = "$OURS" ] &&
    pass 'an upgrade rebuilds once and stays selected' || fail "upgrade: $(selected), $(cat "$LOG")"

# 3. Removal gives the alternative back to the best remaining candidate, the
#    hand-made zorin-logo-noend, and rebuilds.
: > "$LOG"
run prerm remove && pass 'prerm remove succeeds' || fail 'prerm remove failed'
[ "$(selected)" = "$NOEND" ] && pass 'removal leaves the hand-made theme selected' || fail "selected: $(selected)"
[ "$(status)" = auto ] && pass 'still automatic after removal' || fail "status: $(status)"
[ "$(rebuilds)" = 1 ] && pass 'removal rebuilds once' || fail "rebuilds: $(rebuilds)"
"$REAL_ALTERNATIVES" --root "$SCRATCH" --admindir "$SCRATCH/var/lib/dpkg/alternatives" --list default.plymouth |
    grep -qF "$OURS" && fail 'the Better OS theme is still registered' || pass 'the Better OS theme is no longer registered'

# 4. A choice made by hand (manual mode) is never changed, and nothing is
#    rebuilt, at install or at removal.
setup
alternatives --set default.plymouth "$ZORIN"
run postinst configure && [ "$(selected)" = "$ZORIN" ] && [ "$(status)" = manual ] && [ ! -s "$LOG" ] &&
    pass 'a manual choice survives install, with no rebuild' || fail "manual install: $(selected) $(status) $(cat "$LOG")"
run prerm remove && [ "$(selected)" = "$ZORIN" ] && [ "$(status)" = manual ] && [ ! -s "$LOG" ] &&
    pass 'a manual choice survives removal, with no rebuild' || fail "manual removal: $(selected) $(status) $(cat "$LOG")"

# 5. Chosen by hand: removing it falls back to the best automatic candidate.
setup
alternatives --install "$THEMES/default.plymouth" default.plymouth "$OURS" 300 \
    --slave "$THEMES/default.grub" default.plymouth.grub "$THEMES/better-os/better-os.grub"
alternatives --set default.plymouth "$OURS"
run prerm remove && [ "$(selected)" = "$NOEND" ] && [ "$(rebuilds)" = 1 ] &&
    pass 'removing a manually chosen Better OS theme falls back and rebuilds' || fail "manual ours: $(selected) $(cat "$LOG")"

# 6. Without systemd, or in a chroot, the rebuild runs in place.
setup
SYSTEMD_DIR="$WORK_DIR/no-systemd" run postinst configure &&
    grep -qx 'update-initramfs -u -k all' "$LOG" && ! grep -q systemd-run "$LOG" &&
    pass 'without systemd the rebuild runs in place' || fail "no systemd: $(cat "$LOG")"
setup
STUB_CHROOT=0 run postinst configure &&
    grep -qx 'update-initramfs -u -k all' "$LOG" && ! grep -q systemd-run "$LOG" &&
    pass 'in a chroot the rebuild runs in place' || fail "chroot: $(cat "$LOG")"

# 7. A rebuild that fails fails the script: the install is not reported done,
#    and a failed removal is undone by postinst abort-remove.
setup
STUB_INITRAMFS_STATUS=1 run postinst configure && fail 'a failed rebuild was not reported' ||
    pass 'a failed rebuild fails postinst'
setup
run postinst configure
STUB_INITRAMFS_STATUS=1 run prerm remove && fail 'a failed rebuild did not fail prerm' ||
    pass 'a failed rebuild fails prerm'
[ "$(selected)" = "$NOEND" ] && pass 'the alternative had already moved' || fail "selected: $(selected)"
: > "$LOG"
run postinst abort-remove && [ "$(selected)" = "$OURS" ] && [ "$(rebuilds)" = 1 ] &&
    pass 'abort-remove puts the theme back and rebuilds' || fail "abort-remove: $(selected) $(cat "$LOG")"

# 8. No update-initramfs at all: the theme is registered and the script says
#    the initramfs was not rebuilt.
setup
rm "$STUBS/update-initramfs"
run postinst configure && [ "$(selected)" = "$OURS" ] && grep -q 'was not rebuilt' "$WORK_DIR/stderr" &&
    pass 'without update-initramfs it registers and says so' || fail 'without update-initramfs'

# 9. build-deb.sh's own scripts call the fragment with their arguments.
grep -q 'add_boot_splash_scripts "\$staging_dir"' "$ROOT_DIR/packaging/build-deb.sh" &&
    pass 'build-deb.sh appends the fragment' || fail 'build-deb.sh does not append the fragment'

if ((FAILURES > 0)); then
    printf '%d failure(s)\n' "$FAILURES" >&2
    exit 1
fi
printf 'All boot splash maintainer script checks passed.\n'
