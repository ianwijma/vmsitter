#!/usr/bin/env bash
# The vmsitter test machine: Alpine in QEMU, as a normal user.
#
#   tests/machine/machine.sh up               a fresh Alpine machine with an empty 80 GB disk
#   tests/machine/machine.sh up --practice    the same, plus libvirt and a tiny VM "vmsitter"
#   tests/machine/machine.sh up --one-disk mbr|gpt
#                                             one disk of 120 GB, Alpine on 32 GB of it and the
#                                             rest free. gpt starts with UEFI (package "ovmf")
#   tests/machine/machine.sh up ... --memory GB
#                                             more memory than the usual 4 GB, and up to 8 CPUs.
#                                             For a VM with Ubuntu Desktop in it
#   tests/machine/machine.sh save NAME        shut the machine down and keep a copy of its disks
#   tests/machine/machine.sh up --saved NAME [--memory GB]
#                                             start from such a copy
#   tests/machine/machine.sh ssh [command]    log in as root, or run one command
#   tests/machine/machine.sh copy FILE... DIR copy files or folders into the machine
#   tests/machine/machine.sh down             stop it and delete its disks
#
# Needs: /dev/kvm, qemu-system-x86_64, ssh, scp, ssh-keygen, wget, python3.
# The first "up" downloads 420 MB and installs Alpine. Later ones start from a saved copy,
# so "up" gives a fresh machine whenever none is running: after "down", and also after a
# "poweroff" inside it. To restart it and keep its disks, use "reboot" inside it.
#
# Files, all under ~/.cache/vmsitter-test (or $VMSITTER_TEST_CACHE):
#   downloads/, base/           shared by all worktrees: Alpine, the saved copies
#   id_ed25519                  the key that logs in as root
#   machines/<id>/              this worktree's machine: disks, console.log, ports
#
# Ports, on 127.0.0.1 only. Each worktree gets its own pair, "up" prints them:
#   first port   SSH of the machine
#   second port  SSH of a VM inside it that has its own address (10.0.2.16)
#
# Inside the machine: disk 1 is /dev/vda (system), disk 2 is /dev/vdb (80 GB).
# Without --practice, /dev/vdb is empty.
#
# The practice machine has volume group "vmsitter", thin pool "pool" and the disk "vm" on
# /dev/vdb. The libvirt VM "vmsitter" runs Alpine from it, with the guest agent, a screen,
# the console in /var/log/vmsitter-console.log and the product name "vmsitter VM".
# It starts with the machine. It takes the second address, so its SSH is on the second port.

set -euo pipefail

ALPINE=3.25
ALPINE_FULL=3.25.1
NETBOOT_SHA256=d5bb8a55d95e9f3afd7d69460bf4cf3ec7e53a9d5d62883a205162ecf0316221
MIRROR=dl-cdn.alpinelinux.org/alpine
# Raise this when the install steps below change, so the saved copies are made again.
IMAGE=2

CACHE=${VMSITTER_TEST_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/vmsitter-test}
ROOT=$(cd "$(dirname "$0")/../.." && pwd -P)
ID=$(printf %s "$ROOT" | sha256sum | cut -c1-8)
DIR=$CACHE/machines/$ID
KEY=$CACHE/id_ed25519
BASE=$CACHE/base/alpine-$ALPINE_FULL-$IMAGE
OVMF_CODE=${VMSITTER_TEST_OVMF_CODE:-/usr/share/OVMF/OVMF_CODE_4M.fd}
OVMF_VARS=${VMSITTER_TEST_OVMF_VARS:-/usr/share/OVMF/OVMF_VARS_4M.fd}

HTTP_PID=
BUILDING=
MEMORY=4096
CPUS=4

say() { printf '%s\n' "$*" >&2; }
die() { say "error: $*"; exit 1; }

need() {
    local program
    for program in "$@"; do
        command -v "$program" >/dev/null || die "'$program' is missing. Install it and try again."
    done
}

check_host() {
    # Machines only start on the computer that is kept for tests. Elsewhere, the
    # owner of that computer names it in VMSITTER_TEST_HOST.
    local name
    name=$(uname -n)
    [ "$name" = vmsitter-iso-test ] || [ "${VMSITTER_TEST_HOST:-}" = "$name" ] ||
        die "$name is not the computer for test machines. If it is one, set VMSITTER_TEST_HOST=$name."
    need qemu-system-x86_64 ssh scp ssh-keygen wget python3 sha256sum tar truncate flock timeout
    [ -e /dev/kvm ] || die "/dev/kvm is missing. Turn on virtualization (VT-x or AMD-V) in the firmware, and load the kvm module."
    [ -r /dev/kvm ] && [ -w /dev/kvm ] || die "no access to /dev/kvm. Add your user to the 'kvm' group and log in again."
}

check_nested() {
    grep -qs '^[Y1]' /sys/module/kvm_intel/parameters/nested /sys/module/kvm_amd/parameters/nested ||
        die "nested virtualization is off, so the practice VM cannot run. Turn on the 'nested' option of kvm_intel or kvm_amd."
}

# The pid of this folder's QEMU, if it runs.
running() {
    local pid
    pid=$(cat "$1/qemu.pid" 2>/dev/null) || return 1
    tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null | grep -qF -- "$1/qemu.pid" || return 1
    echo "$pid"
}

port_used() { (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; }

free_port() {
    local port=$1
    while port_used "$port"; do port=$((port + 2)); done
    echo "$port"
}

# remote FOLDER [command]: SSH into the machine of that folder.
remote() {
    local dir=$1 port
    shift
    read -r port _ <"$dir/ports"
    # Only the test key: your own keys and SSH settings would get in the way.
    ssh -F /dev/null -o IdentitiesOnly=yes -o BatchMode=yes \
        -i "$KEY" -p "$port" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o LogLevel=ERROR -o ConnectTimeout=5 -o ServerAliveInterval=15 root@127.0.0.1 "$@"
}

# wait_for SECONDS FOLDER command: until the command works inside the machine.
wait_for() {
    local end=$((SECONDS + $1)) dir=$2
    shift 2
    until timeout 10 bash -c "$(declare -f remote); KEY=\$1; shift; remote \"\$@\"" _ "$KEY" "$dir" "$@" </dev/null >/dev/null 2>&1; do
        running "$dir" >/dev/null || die "QEMU stopped. See $dir/console.log"
        [ "$SECONDS" -lt "$end" ] || die "no answer from the machine. See $dir/console.log"
        sleep 1
    done
}

# start FOLDER [more QEMU options]: uses system.raw in the folder, and data.raw and
# vars.fd (UEFI) when they are there.
start() {
    local dir=$1 ssh_port vm_port cpus more=()
    shift
    [ ! -f "$dir/data.raw" ] || more+=(-drive "file=$dir/data.raw,if=virtio,format=raw,discard=unmap")
    [ ! -f "$dir/vars.fd" ] || more+=(
        -drive "if=pflash,format=raw,readonly=on,file=$OVMF_CODE"
        -drive "if=pflash,format=raw,file=$dir/vars.fd"
    )
    ssh_port=$(free_port $((20000 + 16#$ID % 5000 * 2)))
    vm_port=$(free_port $((ssh_port + 1)))
    echo "$ssh_port $vm_port" >"$dir/ports"
    cpus=$(nproc)
    [ "$cpus" -le "$CPUS" ] || cpus=$CPUS
    qemu-system-x86_64 -enable-kvm -cpu host -smp "$cpus" -m "$MEMORY" \
        -drive "file=$dir/system.raw,if=virtio,format=raw,discard=unmap" \
        "${more[@]}" \
        -netdev "user,id=net,hostfwd=tcp:127.0.0.1:$ssh_port-:22,hostfwd=tcp:127.0.0.1:$vm_port-10.0.2.16:22" \
        -device virtio-net-pci,netdev=net -device virtio-rng-pci \
        -display none -serial "file:$dir/console.log" \
        -monitor "unix:$dir/monitor.sock,server=on,wait=off" \
        -pidfile "$dir/qemu.pid" -daemonize "$@" 9>&-
}

# Kill QEMU and wait until it is gone.
stop() {
    local pid
    pid=$(running "$1") || return 0
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 50); do
        running "$1" >/dev/null || return 0
        sleep 0.2
    done
    kill -9 "$pid" 2>/dev/null || true
}

# Shut down from the inside, so the disks are clean before we save them.
power_off() {
    remote "$1" 'sync; poweroff' || true
    for _ in $(seq 90); do
        running "$1" >/dev/null || return 0
        sleep 1
    done
    die "the machine did not shut down. See $1/console.log"
}

cleanup() {
    [ -z "$HTTP_PID" ] || kill "$HTTP_PID" 2>/dev/null || true
    [ -z "$BUILDING" ] || stop "$BUILDING"
}
trap cleanup EXIT

copy_disks() {
    local disk
    rm -f "$2/data.raw" "$2/vars.fd"
    for disk in system.raw data.raw vars.fd; do
        [ ! -f "$1/$disk" ] || cp --sparse=always --reflink=auto "$1/$disk" "$2/$disk"
    done
}

download() {
    local tar=$CACHE/downloads/alpine-netboot-$ALPINE_FULL-x86_64.tar.gz
    NETBOOT=$CACHE/downloads/netboot-$ALPINE_FULL
    [ ! -f "$NETBOOT/complete" ] || return 0
    mkdir -p "$NETBOOT"
    say "Downloading Alpine $ALPINE_FULL (420 MB)..."
    echo "$NETBOOT_SHA256  $tar" | sha256sum -c --status >/dev/null 2>&1 || {
        timeout 1800 wget -q -c -T 60 -O "$tar" "https://$MIRROR/v$ALPINE/releases/x86_64/${tar##*/}" ||
            die "the download failed. Run 'up' again to continue it."
        echo "$NETBOOT_SHA256  $tar" | sha256sum -c --status || {
            rm -f "$tar"
            die "the download is damaged (wrong checksum). Run 'up' again."
        }
    }
    tar -xzf "$tar" -C "$NETBOOT" --wildcards '*vmlinuz-virt' '*initramfs-virt' '*modloop-virt'
    touch "$NETBOOT/complete"
}

# Install Alpine from the network files onto an empty disk.
# build_base FOLDER [mbr|gpt]: with mbr or gpt there is one disk of 120 GB, and Alpine
# only gets the first 32 GB of it. mbr starts with a BIOS, gpt with UEFI.
build_base() {
    local base=$1 table=${2:-} work=$CACHE/base/work${2:+-$2} web http_port boot
    download
    say "Installing Alpine (once)..."
    stop "$work"
    rm -rf "$work"
    web=$work/web
    mkdir -p "$web"
    boot=$(dirname "$(find "$NETBOOT" -name vmlinuz-virt | head -1)")
    cp "$boot/modloop-virt" "$KEY.pub" "$web/"
    case "$table" in
    '')
        truncate -s 16G "$work/system.raw"
        truncate -s 80G "$work/data.raw"
        ;;
    mbr) truncate -s 120G "$work/system.raw" ;;
    gpt)
        truncate -s 120G "$work/system.raw"
        cp "$OVMF_VARS" "$work/vars.fd"
        ;;
    esac

    http_port=$(free_port 18000)
    python3 -m http.server "$http_port" --bind 127.0.0.1 --directory "$web" >"$work/http.log" 2>&1 9>&- &
    HTTP_PID=$!
    BUILDING=$work
    start "$work" -kernel "$boot/vmlinuz-virt" -initrd "$boot/initramfs-virt" -append \
        "console=ttyS0 ip=dhcp alpine_repo=http://$MIRROR/v$ALPINE/main modloop=http://10.0.2.2:$http_port/modloop-virt ssh_key=http://10.0.2.2:$http_port/id_ed25519.pub"
    wait_for 300 "$work" true

    timeout 600 bash -c "$(declare -f remote); KEY=\$1; remote \"\$2\" sh -s -- \"\$3\" \"\$4\"" _ \
        "$KEY" "$work" "https://$MIRROR/v$ALPINE" "$table" >"$CACHE/base/install$table.log" 2>&1 <<'EOF' || die "the install failed. See $CACHE/base/install$table.log"
set -eu
table=${2:-}
printf '%s\n' "$1/main" "$1/community" >/etc/apk/repositories
printf 'auto lo\niface lo inet loopback\n\nauto eth0\niface eth0 inet dhcp\n' >/etc/network/interfaces
setup-hostname testhost
apk update -q
apk add -q openssh
rc-update -q add networking boot
rc-update -q add sshd default
mkdir -p /target
if [ -z "$table" ]; then
    ERASE_DISKS=/dev/vda SWAP_SIZE=0 setup-disk -q -m sys /dev/vda
    for part in /dev/vda[0-9]; do
        mount "$part" /target 2>/dev/null || continue
        [ -d /target/etc ] && break
        umount /target
    done
    boot=$(blkid -L boot || echo /dev/vda1)
    mountpoint -q /target/boot || mount "$boot" /target/boot
else
    # The steps of skill/SKILL.md: partitions by hand, then Alpine into a mounted folder.
    apk add -q sfdisk e2fsprogs dosfstools
    if [ "$table" = mbr ]; then
        printf 'label: dos\nsize=300M, type=83, bootable\nsize=31G, type=83\n' | sfdisk -q /dev/vda
        boot_at=/boot
    else
        printf 'label: gpt\nsize=300M, type=uefi\nsize=31G, type=linux\n' | sfdisk -q /dev/vda
        boot_at=/boot/efi
    fi
    mdev -s
    if [ "$table" = mbr ]; then mkfs.ext4 -q /dev/vda1; else mkfs.vfat -F 32 /dev/vda1; fi
    mkfs.ext4 -q /dev/vda2
    modprobe ext4
    modprobe vfat
    mount -t ext4 /dev/vda2 /target
    mkdir -p "/target$boot_at"
    mount "/dev/vda1" "/target$boot_at"
    setup-disk -q -m sys /target
    # setup-disk writes no start code to the disk when it gets a folder.
    [ "$table" != mbr ] || dd if=/usr/share/syslinux/mbr.bin of=/dev/vda bs=440 count=1 conv=notrunc
fi
cp -a /root/.ssh /target/root/
# psi=1 gives the stall stats.
if [ "$table" = gpt ]; then
    sed -i 's/^GRUB_CMDLINE_LINUX_DEFAULT="/&psi=1 console=ttyS0 /' /target/etc/default/grub
    sed -i '/^[[:space:]]*linux[[:space:]]/s/$/ psi=1 console=ttyS0/' /target/boot/grub/grub.cfg
    grep -q psi=1 /target/boot/grub/grub.cfg
else
    sed -i '/^ *APPEND /s/$/ psi=1 console=ttyS0/' /target/boot/extlinux.conf
    sed -i 's/^default_kernel_opts="/&psi=1 console=ttyS0 /' /target/etc/update-extlinux.conf
    grep -q psi=1 /target/boot/extlinux.conf
fi
EOF
    power_off "$work"
    kill "$HTTP_PID" 2>/dev/null || true
    HTTP_PID=
    BUILDING=
    mkdir -p "$base"
    copy_disks "$work" "$base"
    touch "$base/complete"
    rm -rf "$work"
}

# Add libvirt and the tiny VM to a copy of the plain machine.
build_practice() {
    local work=$CACHE/base/work-practice
    say "Making the practice machine (once)..."
    stop "$work"
    rm -rf "$work"
    mkdir -p "$work"
    copy_disks "$BASE" "$work"
    BUILDING=$work
    start "$work"
    wait_for 180 "$work" true

    timeout 900 bash -c "$(declare -f remote); KEY=\$1; remote \"\$2\" sh -s" _ "$KEY" "$work" \
        >"$CACHE/base/practice.log" 2>&1 <<'EOF' || die "the practice setup failed. See $CACHE/base/practice.log"
set -eu
apk add -q libvirt libvirt-daemon libvirt-client libvirt-qemu qemu-system-x86_64 qemu-img lvm2 device-mapper-dmeventd thin-provisioning-tools e2fsprogs
printf '%s\n' tun macvtap macvlan vhost_net >>/etc/modules
for m in tun macvtap macvlan vhost_net ext4; do modprobe "$m"; done
rc-update -q add lvm boot
rc-update -q add libvirtd default
rc-service -q libvirtd start

# The pool: 64 KB blocks, 5% spare.
pvcreate -q /dev/vdb
vgcreate -q vmsitter /dev/vdb
lvcreate -q --type thin-pool -c 64k -l 95%FREE -n pool vmsitter || {
    sleep 5
    lvcreate -q --type thin-pool -c 64k -l 95%FREE -n pool vmsitter
}
lvcreate -q -V 4G -T vmsitter/pool -n vm
mkfs.ext4 -q /dev/vmsitter/vm

mount /dev/vmsitter/vm /mnt
mkdir -p /mnt/etc/apk /mnt/proc /mnt/dev
cp -a /etc/apk/keys /etc/apk/repositories /mnt/etc/apk/
mount -t proc proc /mnt/proc
mount -o bind /dev /mnt/dev
apk add -q --root /mnt --initdb alpine-base linux-virt qemu-guest-agent openssh
echo vmsitter-vm >/mnt/etc/hostname
echo '/dev/vda / ext4 rw,relatime 0 1' >/mnt/etc/fstab
cp /etc/network/interfaces /mnt/etc/network/interfaces
echo 'ttyS0::respawn:/sbin/getty -L 115200 ttyS0 vt100' >>/mnt/etc/inittab
cp -a /root/.ssh /mnt/root/
for s in devfs dmesg mdev hwdrivers; do chroot /mnt rc-update -q add "$s" sysinit; done
for s in modules hostname bootmisc networking; do chroot /mnt rc-update -q add "$s" boot; done
for s in sshd qemu-guest-agent; do chroot /mnt rc-update -q add "$s" default; done
for s in mount-ro killprocs savecache; do chroot /mnt rc-update -q add "$s" shutdown; done
mkdir -p /var/lib/practice
cp /mnt/boot/vmlinuz-virt /mnt/boot/initramfs-virt /var/lib/practice/
umount /mnt/proc /mnt/dev /mnt

cat >/var/lib/practice/vmsitter.xml <<'XML'
<domain type='kvm'>
  <name>vmsitter</name>
  <memory unit='MiB'>512</memory>
  <vcpu>2</vcpu>
  <sysinfo type='smbios'>
    <system><entry name='product'>vmsitter VM</entry></system>
  </sysinfo>
  <os>
    <type arch='x86_64' machine='q35'>hvm</type>
    <kernel>/var/lib/practice/vmlinuz-virt</kernel>
    <initrd>/var/lib/practice/initramfs-virt</initrd>
    <cmdline>root=/dev/vda rootfstype=ext4 modules=ext4 console=ttyS0 quiet</cmdline>
    <smbios mode='sysinfo'/>
  </os>
  <features><acpi/><apic/></features>
  <cpu mode='host-passthrough'/>
  <devices>
    <disk type='block' device='disk'>
      <driver name='qemu' type='raw' cache='none' discard='unmap'/>
      <source dev='/dev/vmsitter/vm'/>
      <target dev='vda' bus='virtio'/>
    </disk>
    <interface type='direct'>
      <mac address='52:54:00:76:6d:01'/>
      <source dev='eth0' mode='bridge'/>
      <model type='virtio'/>
    </interface>
    <serial type='pty'>
      <log file='/var/log/vmsitter-console.log' append='on'/>
    </serial>
    <console type='pty'/>
    <channel type='unix'>
      <target type='virtio' name='org.qemu.guest_agent.0'/>
    </channel>
    <graphics type='vnc' listen='127.0.0.1'/>
    <video><model type='vga'/></video>
  </devices>
</domain>
XML
virsh -q define /var/lib/practice/vmsitter.xml
virsh -q autostart vmsitter
virsh -q start vmsitter
EOF
    wait_for 300 "$work" "virsh qemu-agent-command vmsitter '{\"execute\":\"guest-ping\"}'"
    remote "$work" 'virsh -q shutdown vmsitter; for i in $(seq 90); do virsh domstate vmsitter | grep -q "shut off" && exit 0; sleep 1; done; exit 1' ||
        die "the practice VM did not shut down. See $work/console.log"
    power_off "$work"
    BUILDING=
    mkdir -p "$BASE-practice"
    copy_disks "$work" "$BASE-practice"
    touch "$BASE-practice/complete"
    rm -rf "$work"
}

up() {
    local practice='' table='' kind='' from=$BASE pid ssh_port vm_port
    local saved=''
    while [ $# -gt 0 ]; do
        case "$1" in
        --practice) practice=yes kind=practice ;;
        --one-disk)
            table=${2:-}
            [ "$table" = mbr ] || [ "$table" = gpt ] || die "use: up --one-disk mbr|gpt"
            kind=one-disk-$table
            from=$BASE-$table
            shift
            ;;
        --memory)
            [[ ${2:-} =~ ^[0-9]+$ ]] || die "use: up --memory GB"
            MEMORY=$(($2 * 1024)) CPUS=8
            shift
            ;;
        --saved)
            [[ ${2:-} =~ ^[A-Za-z0-9._-]+$ ]] || die "use: up --saved NAME"
            saved=$CACHE/base/saved-$2
            [ -f "$saved/complete" ] || die "there is no saved machine '$2'"
            kind=saved-$2
            shift
            ;;
        *) die "unknown option '$1'" ;;
        esac
        shift
    done
    [ -z "$saved" ] || [ -z "$practice$table" ] || die "--saved cannot be used with --practice or --one-disk"
    check_host
    [ -z "$practice" ] || check_nested
    [ "$table" != gpt ] || { [ -f "$OVMF_CODE" ] && [ -f "$OVMF_VARS" ]; } ||
        die "no UEFI firmware ($OVMF_CODE). Install the 'ovmf' package."
    mkdir -p "$CACHE/downloads" "$CACHE/base" "$DIR"

    if pid=$(running "$DIR"); then
        [ "$(cat "$DIR/kind")" = "$kind" ] || die "another kind of machine is running. Run 'down' first."
        say "The machine is already running."
    else
        # Only one build at a time. Other worktrees wait here and then use the result.
        exec 9>"$CACHE/lock"
        flock -w 2400 9 || die "another 'up' is still making the saved copy."
        [ -f "$KEY" ] || ssh-keygen -q -t ed25519 -N '' -C vmsitter-test -f "$KEY"
        if [ -n "$saved" ]; then
            from=$saved
        elif [ -n "$table" ]; then
            [ -f "$from/complete" ] || build_base "$from" "$table"
        else
            [ -f "$BASE/complete" ] || build_base "$BASE"
        fi
        if [ -n "$practice" ]; then
            [ -f "$BASE-practice/complete" ] || build_practice
            from=$BASE-practice
        fi
        exec 9>&-

        copy_disks "$from" "$DIR"
        printf %s "$kind" >"$DIR/kind"
        BUILDING=$DIR
        start "$DIR"
    fi
    wait_for 120 "$DIR" true
    [ -z "$practice" ] || wait_for 180 "$DIR" "virsh qemu-agent-command vmsitter '{\"execute\":\"guest-ping\"}'"
    BUILDING=

    read -r ssh_port vm_port <"$DIR/ports"
    say "Ready after ${SECONDS}s."
    say "  log in:      $0 ssh"
    say "  SSH port:    $ssh_port (127.0.0.1)"
    say "  second port: $vm_port (VM with its own address)"
    say "  key:         $KEY"
    say "  folder:      $DIR"
}

must_run() { running "$DIR" >/dev/null || die "the machine is not running. Run '$0 up' first."; }

case "${1:-}" in
up) shift; up "$@" ;;
save)
    [[ ${2:-} =~ ^[A-Za-z0-9._-]+$ ]] || die "use: $0 save NAME"
    must_run
    power_off "$DIR"
    saved=$CACHE/base/saved-$2
    rm -rf "$saved"
    mkdir -p "$saved"
    copy_disks "$DIR" "$saved"
    touch "$saved/complete"
    say "Saved. Start from it with: $0 up --saved $2"
    ;;
ssh) shift; must_run; remote "$DIR" "$@" ;;
copy)
    shift
    [ $# -ge 2 ] || die "use: $0 copy FILE... DIR"
    must_run
    read -r port _ <"$DIR/ports"
    scp -q -r -F /dev/null -o IdentitiesOnly=yes -o BatchMode=yes -i "$KEY" -P "$port" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o LogLevel=ERROR -o ConnectTimeout=5 "${@:1:$#-1}" "root@127.0.0.1:${!#}"
    ;;
down)
    stop "$DIR"
    rm -rf "$DIR"
    say "The machine is gone."
    ;;
*) sed -n '2,/^$/s/^# \{0,1\}//p' "$0"; [ -z "${1:-}" ] || exit 1 ;;
esac
