#!/usr/bin/env bash
# Builds the image (it needs the network for apt), then runs the boot splash
# check in a fresh container with no network and removes it. Never run
# check.sh on a machine you care about: it changes the boot splash and
# rebuilds every initramfs.
#
#   packaging/boot-splash/container/run.sh dist/<target> 24.04
set -euo pipefail
ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)"
DIST_DIR="${1:?the directory holding the built better-boot-splash package}"
RELEASE="${2:?the Ubuntu release, 22.04 or 24.04}"
IMAGE="better-os-boot-splash:$RELEASE"
NAME="better-os-boot-splash-$$"

shopt -s nullglob
packages=("$DIST_DIR"/better-boot-splash_*.deb)
if ((${#packages[@]} != 1)); then
    printf 'Expected exactly one better-boot-splash package in %s\n' "$DIST_DIR" >&2
    exit 1
fi

docker image inspect "$IMAGE" >/dev/null 2>&1 \
    || docker build --build-arg "UBUNTU_RELEASE=$RELEASE" -t "$IMAGE" "$ROOT_DIR/packaging/boot-splash/container"

cleanup() { docker rm -f "$NAME" >/dev/null 2>&1 || true; }
trap cleanup EXIT
docker run -d --name "$NAME" --privileged --network none --cgroupns=private \
    --tmpfs /run --tmpfs /run/lock "$IMAGE" >/dev/null
for _ in $(seq 1 50); do
    state="$(docker exec "$NAME" systemctl is-system-running 2>/dev/null || true)"
    [[ "$state" == "running" || "$state" == "degraded" ]] && break
    sleep 0.2
done
docker cp "${packages[0]}" "$NAME:/opt/better-boot-splash.deb"
docker cp "$ROOT_DIR/packaging/boot-splash/container/check.sh" "$NAME:/check.sh"
docker exec -e BETTER_OS_E2E_CONTAINER=1 "$NAME" bash /check.sh /opt/better-boot-splash.deb
