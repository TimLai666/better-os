#!/usr/bin/env bash
# shellcheck disable=SC1091,SC2015,SC2016 # the fragment is sourced by path at run time; checks read "test && pass || fail"; single quotes hold the stand-ins' own expansions
# Drives packaging/maintainer/boot-splash.sh (ADR 0048) with the real
# update-alternatives on a scratch root (--root, --admindir, --log all inside
# it) and stand-ins for update-initramfs, systemd-run, systemctl and
# systemd-detect-virt that only record what they were asked. The theme
# directory and the checksum stamp are scratch paths too. Nothing outside the
# scratch directory is read or written, and no real systemd or initramfs is
# touched.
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
THEME_DIR="$WORK_DIR/theme"
STAMP="$WORK_DIR/var-lib-better-os/boot-splash.sha256"
BUSY="$WORK_DIR/busy"

setup() {
    rm -rf -- "$SCRATCH" "$STUBS" "$THEME_DIR" "${STAMP%/*}"
    : > "$LOG"
    echo 0 > "$BUSY"
    for theme in better-os zorin-logo zorin-logo-noend bgrt; do
        mkdir -p "$SCRATCH$THEMES/$theme"
        printf '[Plymouth Theme]\nModuleName=two-step\n' > "$SCRATCH$THEMES/$theme/$theme.plymouth"
        printf 'clear\n' > "$SCRATCH$THEMES/$theme/$theme.grub"
    done
    mkdir -p "$THEME_DIR"
    printf '[Plymouth Theme]\nName=Better OS\n' > "$THEME_DIR/better-os.plymouth"
    printf 'frame one\n' > "$THEME_DIR/throbber-0001.png"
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
    # is-active answers "active" while the busy counter is above zero, and
    # counts it down on every question; "always" keeps it active.
    cat > "$STUBS/systemctl" <<EOF
#!/bin/sh
echo "systemctl \$*" >> "$LOG.systemctl"
left="\$(cat "$BUSY")"
if [ "\$left" = always ]; then exit 0; fi
if [ "\$left" -gt 0 ]; then echo \$((left - 1)) > "$BUSY"; exit 0; fi
exit 3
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
        better_os_boot_splash_dir="$THEME_DIR" \
        better_os_boot_splash_stamp="$STAMP" \
        better_os_boot_splash_wait_seconds="${WAIT_SECONDS:-900}" \
        sh -e -c '. "$1"; shift; "$@"' sh "$ROOT_DIR/packaging/maintainer/boot-splash.sh" \
        "better_os_boot_splash_$function_name" "$@" 2>"$WORK_DIR/stderr"
}

rebuilds() { grep -c 'update-initramfs' "$LOG" || true; }

# 1. A fresh install outranks Zorin's theme and the hand-made one, and
#    rebuilds every kernel's initramfs through the one named transient unit.
setup
run postinst configure && pass 'postinst configure succeeds' || fail 'postinst configure failed'
[ "$(selected)" = "$OURS" ] && pass 'the Better OS theme is selected' || fail "selected: $(selected)"
[ "$(status)" = auto ] && pass 'the alternative stays automatic' || fail "status: $(status)"
grep -qx 'systemd-run --quiet --wait --pipe --collect --service-type=exec --unit=better-boot-splash-initramfs --property=Description=Rebuild the initramfs for the Better OS boot splash update-initramfs -u -k all' "$LOG" &&
    pass 'the initramfs of every kernel is rebuilt in the named transient unit' || fail "calls: $(cat "$LOG")"
[ "$(rebuilds)" = 1 ] && pass 'one rebuild' || fail "rebuilds: $(rebuilds)"
[ -s "$STAMP" ] && pass 'what the initramfs carries is recorded' || fail 'no checksum stamp'
[ "$(readlink "$SCRATCH/etc/alternatives/default.plymouth.grub")" = "$THEMES/better-os/better-os.grub" ] &&
    pass 'the grub slave follows' || fail 'the grub slave does not point at the Better OS file'

# 2. An upgrade that changes nothing in the theme rebuilds nothing; one that
#    changes a file rebuilds once. prerm upgrade changes nothing.
: > "$LOG"
run prerm upgrade 0.2.18 && [ ! -s "$LOG" ] && [ "$(selected)" = "$OURS" ] &&
    pass 'prerm upgrade changes nothing' || fail 'prerm upgrade acted'
run postinst configure 0.2.17 && [ "$(rebuilds)" = 0 ] && [ "$(selected)" = "$OURS" ] &&
    pass 'an upgrade with the same theme does not rebuild' || fail "unchanged upgrade: $(cat "$LOG")"
printf 'frame one, redrawn\n' > "$THEME_DIR/throbber-0001.png"
before_stamp="$(cat "$STAMP")"
run postinst configure 0.2.17 && [ "$(rebuilds)" = 1 ] && [ "$(cat "$STAMP")" != "$before_stamp" ] &&
    pass 'an upgrade that changed the theme rebuilds once and records it' || fail "changed upgrade: $(cat "$LOG")"

# 3. Removal gives the alternative back to the best remaining candidate, the
#    hand-made zorin-logo-noend, rebuilds, and forgets the stamp.
: > "$LOG"
run prerm remove && pass 'prerm remove succeeds' || fail 'prerm remove failed'
[ "$(selected)" = "$NOEND" ] && pass 'removal leaves the hand-made theme selected' || fail "selected: $(selected)"
[ "$(status)" = auto ] && pass 'still automatic after removal' || fail "status: $(status)"
[ "$(rebuilds)" = 1 ] && pass 'removal rebuilds once' || fail "rebuilds: $(rebuilds)"
[ ! -e "$STAMP" ] && pass 'removal forgets the stamp' || fail 'the stamp outlived removal'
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
run prerm remove && [ "$(selected)" = "$NOEND" ] && [ "$(status)" = auto ] && [ "$(rebuilds)" = 1 ] &&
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

# 7. A failed rebuild fails an install, so it is rolled back; on removal and
#    on dpkg's abort paths it is a warning and the removal finishes.
setup
STUB_INITRAMFS_STATUS=1 run postinst configure && fail 'a failed rebuild did not fail the install' ||
    pass 'a failed rebuild fails postinst configure'
[ ! -e "$STAMP" ] && pass 'a failed install records nothing' || fail 'a failed install wrote the stamp'
setup
run postinst configure
STUB_INITRAMFS_STATUS=1 run prerm remove && pass 'a failed rebuild does not stop the removal' ||
    fail 'a failed rebuild failed prerm remove'
grep -q "warning: rebuilding the initramfs failed" "$WORK_DIR/stderr" &&
    grep -q "sudo update-initramfs -u -k all" "$WORK_DIR/stderr" &&
    pass 'the removal warns and names the command' || fail "removal stderr: $(cat "$WORK_DIR/stderr")"
[ "$(selected)" = "$NOEND" ] && [ ! -e "$STAMP" ] &&
    pass 'the alternative moved and the stamp is gone' || fail "selected: $(selected)"
: > "$LOG"
STUB_INITRAMFS_STATUS=1 run postinst abort-remove && [ "$(selected)" = "$OURS" ] && [ "$(rebuilds)" = 1 ] &&
    grep -q 'warning:' "$WORK_DIR/stderr" &&
    pass 'abort-remove puts the theme back, and a failed rebuild there is a warning' ||
    fail "abort-remove: $(selected) $(cat "$LOG")"

# 8. No update-initramfs at all: the theme is registered and the script says
#    the initramfs was not rebuilt.
setup
rm "$STUBS/update-initramfs"
run postinst configure && [ "$(selected)" = "$OURS" ] && grep -q 'was not rebuilt' "$WORK_DIR/stderr" &&
    pass 'without update-initramfs it registers and says so' || fail 'without update-initramfs'

# 9. Two rebuilds never run at once: while the named unit is active the
#    script waits, then starts its own; past the limit an install fails and
#    a removal warns.
setup
echo 2 > "$BUSY"
run postinst configure && [ "$(rebuilds)" = 1 ] && [ "$(cat "$BUSY")" = 0 ] &&
    pass 'a running rebuild is waited for, then one more runs' || fail "busy: $(cat "$LOG"), $(cat "$BUSY")"
grep -q 'systemctl is-active --quiet better-boot-splash-initramfs.service' "$LOG.systemctl" &&
    pass 'it asks systemd about the named unit' || fail 'it never asked about the unit'
setup
echo always > "$BUSY"
WAIT_SECONDS=2 run postinst configure && fail 'an install went ahead beside a running rebuild' ||
    pass 'an install fails when the earlier rebuild never ends'
[ "$(rebuilds)" = 0 ] && pass 'and starts no second rebuild' || fail "rebuilds: $(rebuilds)"
setup
run postinst configure
echo always > "$BUSY"
WAIT_SECONDS=2 run prerm remove && grep -q 'warning:' "$WORK_DIR/stderr" &&
    pass 'a removal beside a rebuild that never ends warns and finishes' || fail 'busy removal'

# 10. Purge forgets the stamp even when prerm could not.
setup
run postinst configure
run postrm purge && [ ! -e "$STAMP" ] && [ ! -d "${STAMP%/*}" ] &&
    pass 'purge removes the stamp and its empty directory' || fail 'purge left the stamp'

# 11. build-deb.sh's own scripts call the fragment with their arguments.
grep -q 'add_boot_splash_scripts "\$staging_dir"' "$ROOT_DIR/packaging/build-deb.sh" &&
    grep -q 'for script in postinst prerm postrm; do' "$ROOT_DIR/packaging/build-deb.sh" &&
    pass 'build-deb.sh appends the fragment to postinst, prerm and postrm' ||
    fail 'build-deb.sh does not append the fragment to all three scripts'

if ((FAILURES > 0)); then
    printf '%d failure(s)\n' "$FAILURES" >&2
    exit 1
fi
printf 'All boot splash maintainer script checks passed.\n'
