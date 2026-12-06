# A disposable Ubuntu with systemd as PID 1, plymouth, initramfs-tools and a
# kernel, for the boot splash's end-to-end check (ADR 0048,
# packaging/boot-splash/container/check.sh). Everything apt needs is installed
# here, so the check itself runs with no network.
ARG UBUNTU_RELEASE=24.04
FROM ubuntu:${UBUNTU_RELEASE}
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        systemd systemd-sysv dbus initramfs-tools zstd \
        plymouth plymouth-label plymouth-theme-spinner \
        linux-image-virtual \
    && rm -rf /var/lib/apt/lists/*
STOPSIGNAL SIGRTMIN+3
CMD ["/usr/sbin/init"]
