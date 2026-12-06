# A disposable Ubuntu with systemd as PID 1, initramfs-tools and a kernel,
# for the boot splash's end-to-end checks (ADR 0048,
# packaging/boot-splash/container/). Everything apt needs is installed or
# downloaded here, so the checks themselves run with no network.
#
# WITH_PLYMOUTH=1 (check.sh): plymouth, plymouth-label and the spinner theme
# installed. WITH_PLYMOUTH=0 (check-fresh.sh): the same three only downloaded
# into apt's cache, and apt's lists kept, so the check can install them
# offline through the daemon-like sandbox.
ARG UBUNTU_RELEASE=24.04
FROM ubuntu:${UBUNTU_RELEASE}
ARG WITH_PLYMOUTH=1
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        systemd systemd-sysv dbus initramfs-tools zstd linux-image-virtual \
    && if [ "$WITH_PLYMOUTH" = 1 ]; then \
        apt-get install -y --no-install-recommends plymouth plymouth-label plymouth-theme-spinner \
        && rm -rf /var/lib/apt/lists/*; \
    else \
        apt-get install -y --no-install-recommends --download-only plymouth plymouth-label plymouth-theme-spinner; \
    fi
STOPSIGNAL SIGRTMIN+3
CMD ["/usr/sbin/init"]
