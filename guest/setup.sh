#!/bin/sh
# Runs inside the VM at its first start. Setup runs it again if the guest agent
# is missing.
set -eu
export DEBIAN_FRONTEND=noninteractive

# SSH over the direct line. Ubuntu sets this up itself when it sees the line.
# First, because it needs no internet.
if ! systemctl is-active --quiet sshd-vsock.socket; then
    modprobe vmw_vsock_virtio_transport
    systemctl daemon-reload
    systemctl start sshd-vsock.socket
fi

# The guest agent: the host can ask how things are.
apt-get -q -o DPkg::Lock::Timeout=600 update
apt-get -q -o DPkg::Lock::Timeout=600 install -y qemu-guest-agent
systemctl start qemu-guest-agent

# TRIM: deleted files give their space back to the host.
systemctl enable --now fstrim.timer
