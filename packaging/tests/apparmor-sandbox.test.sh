#!/usr/bin/env bash
# shellcheck disable=SC1091,SC2015,SC2034,SC2317 # the fragment is sourced from the repository at run time; checks read "test && pass || fail"; the better_os_* variables are read by the sourced fragment; the stand-ins are run through those variables
# Drives packaging/maintainer/apparmor-sandbox.sh (ticket 331, ADR 0049)
# against a scratch /etc/apparmor.d and cache, with stand-ins for
# apparmor_parser and aa-enabled that record what they were asked. Nothing
# outside the scratch directory is read or written, and no profile is loaded.
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf -- "$WORK_DIR"' EXIT
FAILURES=0
fail() { printf 'FAIL: %s\n' "$1" >&2; FAILURES=$((FAILURES + 1)); }
pass() { printf 'ok: %s\n' "$1"; }

. "$ROOT_DIR/packaging/maintainer/apparmor-sandbox.sh"

better_os_apparmor_source="$WORK_DIR/usr/lib/better-os/apparmor/better-files-sandbox"
better_os_apparmor_profile="$WORK_DIR/etc/apparmor.d/better-files-sandbox"
better_os_apparmor_cache="$WORK_DIR/var/cache/apparmor"
better_os_apparmor_name='better-files-sandbox'
better_os_apparmor_disabled="$WORK_DIR/etc/apparmor.d/disable/better-files-sandbox"
better_os_apparmor_parser='stand_in_parser'
better_os_aa_enabled='stand_in_aa_enabled'
LOG="$WORK_DIR/log"

READS_PROFILE=1
ENABLED=1
stand_in_parser() {
    printf 'parser %s\n' "$*" >> "$LOG"
    case "$1" in
        -Q) [ "$READS_PROFILE" = 1 ] ;;
        *) return 0 ;;
    esac
}
stand_in_aa_enabled() { [ "$ENABLED" = 1 ]; }

fresh() {
    rm -rf -- "${WORK_DIR:?}/etc" "${WORK_DIR:?}/var" "${WORK_DIR:?}/usr" "$LOG"
    mkdir -p "$(dirname "$better_os_apparmor_source")" "$(dirname "$better_os_apparmor_profile")" \
        "$better_os_apparmor_cache/0123abcd.0"
    cp "$ROOT_DIR/packaging/apparmor/better-files-sandbox" "$better_os_apparmor_source"
    : > "$LOG"
}

# 24.04: the profile is read, installed and loaded; removal unloads it and
# leaves nothing.
fresh
better_os_apparmor_postinst configure
cmp -s "$better_os_apparmor_source" "$better_os_apparmor_profile" && pass 'installed where AppArmor loads it' || fail 'not installed'
grep -qx "parser -r -T -W $better_os_apparmor_profile" "$LOG" && pass 'loaded' || fail 'not loaded'
: > "$better_os_apparmor_cache/0123abcd.0/better-files-sandbox"
better_os_apparmor_prerm upgrade
grep -q -- '-R' "$LOG" && fail 'unloaded on upgrade' || pass 'kept loaded on upgrade'
better_os_apparmor_prerm remove
grep -qx "parser -R $better_os_apparmor_profile" "$LOG" && pass 'unloaded on removal' || fail 'not unloaded'
better_os_apparmor_postrm remove
[ ! -e "$better_os_apparmor_profile" ] && [ ! -e "$better_os_apparmor_cache/0123abcd.0/better-files-sandbox" ] &&
    pass 'removal leaves no profile and no cache' || fail 'something left after removal'
better_os_apparmor_postrm purge && pass 'purge after removal is quiet' || fail 'purge failed'

# A removal that was undone puts it back.
fresh
better_os_apparmor_postinst configure
better_os_apparmor_prerm remove
better_os_apparmor_postinst abort-remove
[ -e "$better_os_apparmor_profile" ] && pass 'an undone removal reinstalls it' || fail 'not back after abort-remove'

# 22.04: its AppArmor cannot read the profile; nothing is installed, so
# nothing at boot can fail on it.
fresh
READS_PROFILE=0
better_os_apparmor_postinst configure
[ ! -e "$better_os_apparmor_profile" ] && pass 'not installed where AppArmor cannot read it' || fail 'installed on an AppArmor that cannot read it'
grep -q -- ' -r ' "$LOG" && fail 'loaded anyway' || pass 'nothing loaded'
better_os_apparmor_prerm remove
better_os_apparmor_postrm remove && pass 'removal is quiet there' || fail 'removal failed'
READS_PROFILE=1

# The administrator disabled it, as dh_apparmor honours: installed, not
# loaded.
fresh
mkdir -p "$(dirname "$better_os_apparmor_disabled")"
: > "$better_os_apparmor_disabled"
better_os_apparmor_postinst configure
[ -e "$better_os_apparmor_profile" ] && ! grep -q -- ' -r ' "$LOG" && pass 'a disabled profile is not loaded' || fail 'a disabled profile was loaded'
rm -f "$better_os_apparmor_disabled"

# An AppArmor that read it once and no longer does (a downgrade): the loaded
# profile is unloaded, and the file and its cache go.
fresh
better_os_apparmor_postinst configure
: > "$better_os_apparmor_cache/0123abcd.0/better-files-sandbox"
: > "$LOG"
READS_PROFILE=0
better_os_apparmor_postinst configure
grep -qx "parser -R $better_os_apparmor_profile" "$LOG" && pass 'unloaded when no longer read' || fail 'left loaded when no longer read'
[ ! -e "$better_os_apparmor_profile" ] && [ ! -e "$better_os_apparmor_cache/0123abcd.0/better-files-sandbox" ] &&
    pass 'and its file and cache go' || fail 'file or cache left when no longer read'
READS_PROFILE=1

# AppArmor off: installed for the next boot, not loaded now.
fresh
ENABLED=0
better_os_apparmor_postinst configure
[ -e "$better_os_apparmor_profile" ] && ! grep -q -- ' -r ' "$LOG" && pass 'installed, not loaded, with AppArmor off' || fail 'wrong with AppArmor off'
better_os_apparmor_prerm remove
grep -q -- '-R' "$LOG" && fail 'unloaded with AppArmor off' || pass 'no unload with AppArmor off'
ENABLED=1

# No AppArmor at all.
fresh
better_os_apparmor_parser='no_such_parser_better_os'
better_os_apparmor_postinst configure
[ ! -e "$better_os_apparmor_profile" ] && pass 'nothing without AppArmor' || fail 'installed without AppArmor'
better_os_apparmor_parser='stand_in_parser'

# The profile itself, where a real parser is here (CI installs apparmor).
if command -v apparmor_parser >/dev/null 2>&1; then
    apparmor_parser -Q -K "$ROOT_DIR/packaging/apparmor/better-files-sandbox" && pass 'the real parser reads the profile' || fail 'the real parser refuses the profile'
fi

if [ "$FAILURES" -gt 0 ]; then
    printf '%s check(s) failed\n' "$FAILURES" >&2
    exit 1
fi
printf 'all apparmor-sandbox checks passed\n'
