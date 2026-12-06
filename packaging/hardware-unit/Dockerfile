# A disposable Ubuntu 24.04 with systemd 255 as PID 1 and journald, for the
# hardware helpers' sandbox (ADR 0029, narrowed by ADR 0034): the daemon and
# the restore cannot write /sys, the transient helper writes its one file and
# nothing else, and the LampArray helper's unit starts and fails cleanly with
# no hidraw device, and the USB-C recovery's helper units (ADR 0046) start
# with their own lists. The daemon's own unit reads the modules tree and
# builds an initramfs with drivers in it (ADR 0050), so the image carries
# initramfs-tools, cryptsetup's initramfs hook, and one kernel's modules
# (never loaded: the container shares the runner's kernel, and these are
# another kernel's files). CI runs it on
# every push. Everything apt needs is installed here, so the check itself runs
# with no network.
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
    && apt-get install -y --no-install-recommends systemd systemd-sysv util-linux dbus \
        initramfs-tools-core kmod cpio zstd cryptsetup-initramfs dmsetup \
    && image="$(LC_ALL=C apt-cache depends linux-image-virtual \
        | awk '/Depends: linux-image-[0-9]/ { print $2; exit }')" \
    && release="${image#linux-image-}" \
    && test -n "$release" \
    && apt-get install -y --no-install-recommends "linux-modules-$release" \
    && depmod "$release" \
    && test -s "/usr/lib/modules/$release/modules.dep" \
    && rm -rf /var/lib/apt/lists/*
# initramfs-tools brings udev. In a privileged container its coldplug would
# send events to the runner's own devices; the check needs only its files.
RUN systemctl mask systemd-udevd.service systemd-udev-trigger.service \
    systemd-udev-settle.service systemd-udevd-control.socket systemd-udevd-kernel.socket
STOPSIGNAL SIGRTMIN+3
CMD ["/usr/sbin/init"]
