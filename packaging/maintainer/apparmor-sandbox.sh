# shellcheck shell=sh disable=SC2154 # build-deb.sh writes the header that sets the better_os_* variables
# Installs, loads, unloads and removes the AppArmor profile of Better Files'
# sandbox launcher (ticket 331, ADR 0049), the way dh_apparmor's snippets do
# (Ubuntu's apparmor source, debian/debhelper/postinst-apparmor and
# postrm-apparmor), with two differences the owner's rule asks for:
#
#   - the profile is copied into /etc/apparmor.d only where this machine's
#     AppArmor reads it (`apparmor_parser -Q -K`: its ABI 4.0 and its `userns`
#     rule), so on Ubuntu 22.04, whose AppArmor 3 has neither and which does
#     not restrict user namespaces, nothing is installed and nothing at boot
#     can fail on it;
#   - removal unloads it from the kernel and deletes the file and its cache,
#     leaving nothing (AGENTS.md: nothing a component installed outlives it).
#
# Header variables set by the generated script:
#   better_os_apparmor_source   the profile the package ships
#   better_os_apparmor_profile  where AppArmor loads it from
#   better_os_apparmor_cache    the parser's cache root
#   better_os_apparmor_name     the profile's file name, for the cache
#   better_os_apparmor_disabled the marker dh_apparmor honours: a file there
#                               (/etc/apparmor.d/disable/<name>) means the
#                               administrator turned the profile off
#   better_os_apparmor_parser   the parser command
#   better_os_aa_enabled        the command that says whether AppArmor is on

better_os_apparmor_postinst() {
    case "$1" in
        configure | abort-remove | abort-upgrade) ;;
        *) return 0 ;;
    esac
    if ! command -v "$better_os_apparmor_parser" >/dev/null 2>&1 ||
        ! "$better_os_apparmor_parser" -Q -K "$better_os_apparmor_source" >/dev/null 2>&1; then
        # No AppArmor, or one that cannot read the profile (any longer: an
        # earlier configure may have loaded it): nothing is granted.
        better_os_apparmor_forget
        return 0
    fi
    install -m 0644 "$better_os_apparmor_source" "$better_os_apparmor_profile"
    # As dh_apparmor: a profile the administrator disabled is not loaded.
    if [ -e "$better_os_apparmor_disabled" ]; then
        return 0
    fi
    if "$better_os_aa_enabled" --quiet 2>/dev/null; then
        "$better_os_apparmor_parser" -r -T -W "$better_os_apparmor_profile" || true
    fi
}

# Unloads the profile if it is loaded, and deletes it and its cache.
better_os_apparmor_forget() {
    if [ -e "$better_os_apparmor_profile" ] && "$better_os_aa_enabled" --quiet 2>/dev/null; then
        "$better_os_apparmor_parser" -R "$better_os_apparmor_profile" >/dev/null 2>&1 || true
    fi
    rm -f "$better_os_apparmor_profile"
    for cached in "$better_os_apparmor_cache"/*/"$better_os_apparmor_name"; do
        if [ -e "$cached" ]; then
            rm -f "$cached"
        fi
    done
}

better_os_apparmor_prerm() {
    [ "$1" = remove ] || return 0
    if [ -e "$better_os_apparmor_profile" ] && "$better_os_aa_enabled" --quiet 2>/dev/null; then
        "$better_os_apparmor_parser" -R "$better_os_apparmor_profile" >/dev/null 2>&1 || true
    fi
}

better_os_apparmor_postrm() {
    case "$1" in
        remove | purge) ;;
        *) return 0 ;;
    esac
    # prerm unloaded it; what is left is the file and its cache.
    rm -f "$better_os_apparmor_profile"
    for cached in "$better_os_apparmor_cache"/*/"$better_os_apparmor_name"; do
        if [ -e "$cached" ]; then
            rm -f "$cached"
        fi
    done
}
