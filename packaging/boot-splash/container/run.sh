#!/usr/bin/env bash
# Builds the two images (they need the network for apt), then runs each
# boot splash check in a fresh container with no network and removes it:
# check.sh on a host that has plymouth, check-fresh.sh on one that does not.
# Never run either check on a machine you care about: they change the boot
# splash and rebuild every initramfs.
#
#   packaging/boot-splash/container/run.sh dist/<target> 24.04
set -euo pipefail
ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)"
DIST_DIR="${1:?the directory holding the built better-boot-splash package}"
RELEASE="${2:?the Ubuntu release, 22.04 or 24.04}"
HERE="$ROOT_DIR/packaging/boot-splash/container"

shopt -s nullglob
packages=("$DIST_DIR"/better-boot-splash_*.deb)
if ((${#packages[@]} != 1)); then
    printf 'Expected exactly one better-boot-splash package in %s\n' "$DIST_DIR" >&2
    exit 1
fi

NAME=""
# shellcheck disable=SC2317 # called by the EXIT trap
cleanup() {
    if [[ -n "$NAME" ]]; then
        docker rm -f "$NAME" >/dev/null 2>&1 || true
    fi
}
trap cleanup EXIT

# run_check IMAGE_VARIANT WITH_PLYMOUTH SCRIPT
run_check() {
    local variant="$1" with_plymouth="$2" script="$3"
    local image="better-os-boot-splash-$variant:$RELEASE"
    NAME="better-os-boot-splash-$variant-$$"
    docker image inspect "$image" >/dev/null 2>&1 \
        || docker build --build-arg "UBUNTU_RELEASE=$RELEASE" --build-arg "WITH_PLYMOUTH=$with_plymouth" \
            -t "$image" "$HERE"
    docker run -d --name "$NAME" --privileged --network none --cgroupns=private \
        --tmpfs /run --tmpfs /run/lock "$image" >/dev/null
    for _ in $(seq 1 50); do
        state="$(docker exec "$NAME" systemctl is-system-running 2>/dev/null || true)"
        [[ "$state" == "running" || "$state" == "degraded" ]] && break
        sleep 0.2
    done
    docker cp "${packages[0]}" "$NAME:/opt/better-boot-splash.deb"
    docker cp "$HERE/$script" "$NAME:/check.sh"
    local status=0
    docker exec -e BETTER_OS_E2E_CONTAINER=1 "$NAME" bash /check.sh /opt/better-boot-splash.deb || status=$?
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    NAME=""
    return "$status"
}

# Both run, so the probe without plymouth reports even when the first fails.
failed=0
run_check with-plymouth 1 check.sh || failed=1
run_check fresh 0 check-fresh.sh || failed=1
exit "$failed"
