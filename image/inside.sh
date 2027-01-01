#!/bin/sh
# Runs inside the Alpine container of build.sh. Never run this on a real machine.
#
#   /src    the repository, read only      /cache  downloaded packages
#   /work   for this build                 /out    dist/
set -eu
[ -f /.dockerenv ] || { echo "error: only run through image/build.sh" >&2; exit 1; }

# Also after an error. The check runs in the background, so wait for it first.
trap 'wait; chown -R "$OWNER" /cache /work /out' EXIT
IMAGE=/src/image
MIRROR=https://dl-cdn.alpinelinux.org/alpine/$ALPINE_BRANCH
ISO=/work/iso
LIVE=/work/live

say() { echo "== $*"; }
list() { sed 's/#.*//' "$@" | tr -s ' \t' '\n' | sed '/^$/d' | sort -u; }

# The stick that we publish never erases by itself: every line of its settings is off.
if grep -Ev '^[[:space:]]*(#|$)' "$IMAGE/stick/settings.toml"; then
    echo "error: image/stick/settings.toml has a line that is not commented out" >&2
    exit 1
fi

# What `vms setup` installs has to be on the stick.
missing=$(sed -n '/^const PACKAGES/,/^];/s/^ *"\([^"]*\)",$/\1/p' /src/src/setup.rs |
    while read -r name; do list "$IMAGE/packages-host" | grep -qx -- "$name" || echo "$name"; done)
[ -z "$missing" ] || { echo "error: not in image/packages-host: $missing" >&2; exit 1; }

say "Tools"
apk add -q xorriso mtools dosfstools squashfs-tools grub grub-bios grub-efi mkinitfs kmod

say "Package indexes"
mkdir -p "$ISO/apks/main/x86_64" "$ISO/apks/community/x86_64" /cache/main /cache/community
for repo in main community; do
    wget -q -T 60 -O "$ISO/apks/$repo/x86_64/APKINDEX.tar.gz" "$MIRROR/$repo/x86_64/APKINDEX.tar.gz"
done
printf '%s\n' "$ISO/apks/main" "$ISO/apks/community" >/work/repositories
# apk, with our stick as the only source. It checks the signature of both indexes.
stick_apk() { apk --repositories-file /work/repositories --keys-dir /etc/apk/keys --no-cache "$@"; }

say "Packages"
# What both lists need together, as apk would install it.
mkdir -p /work/resolve
stick_apk --root /work/resolve --initdb add -q
# shellcheck disable=SC2046 # one word per package
stick_apk --root /work/resolve add --simulate $(list "$IMAGE/packages-host" "$IMAGE/packages-live") |
    sed -n 's/^.*Installing \([^ ]*\) (\([^)]*\)).*/\1 \2/p' | sort >/work/packages
[ -s /work/packages ] || { echo "error: apk found no packages" >&2; exit 1; }
for repo in main community; do
    tar -xzOf "$ISO/apks/$repo/x86_64/APKINDEX.tar.gz" APKINDEX |
        awk -v repo="$repo" '/^P:/ { name = substr($0, 3) } /^V:/ { print name, substr($0, 3), repo }'
done >/work/index
awk 'NR == FNR { repo[$1 " " $2] = $3; next }
     { if (!($0 in repo)) { print "not in an index: " $0 >"/dev/stderr"; exit 1 }
       print repo[$0] "/" $1 "-" $2 ".apk" }' /work/index /work/packages >/work/files
# Kept between builds. A part of a file is never left under its own name.
MIRROR=$MIRROR xargs -P 8 -I{} sh -c '
    [ -f "/cache/{}" ] && exit 0
    repo=${1%/*}
    wget -q -T 60 -O "/cache/{}.part" "$MIRROR/$repo/x86_64/${1#*/}" && mv "/cache/{}.part" "/cache/{}"
' sh {} </work/files
while read -r file; do
    cp "/cache/$file" "$ISO/apks/${file%/*}/x86_64/"
done </work/files
# Signatures. A damaged download fails here, and is gone for the next build.
apk verify --keys-dir /etc/apk/keys -q "$ISO"/apks/*/x86_64/*.apk || {
    while read -r file; do
        apk verify --keys-dir /etc/apk/keys -q "/cache/$file" || rm -f "/cache/$file"
    done </work/files
    echo "error: a package did not pass its check. Run the build again" >&2
    exit 1
}

# GRUB and syslinux set themselves up after an install, which needs a real disk.
# Off while we install here. Their own files are put back afterwards.
BOOT_FILES="etc/update-grub.conf etc/update-extlinux.conf"
hold_boot_setup() {
    mkdir -p "$1/etc"
    for file in $BOOT_FILES; do echo disable_trigger=1 >"$1/$file"; done
}
give_boot_setup_back() {
    for file in $BOOT_FILES; do
        rm "$1/$file"
        [ ! -f "$1/$file.apk-new" ] || mv "$1/$file.apk-new" "$1/$file"
    done
}

say "Check: the host installs from the stick alone"
mkdir -p /work/check
hold_boot_setup /work/check
# shellcheck disable=SC2046
stick_apk --root /work/check --initdb add -q $(list "$IMAGE/packages-host") >/work/check.log 2>&1 &
check=$!

say "The start system"
mkdir -p "$LIVE/etc/apk"
cp -r /etc/apk/keys "$LIVE/etc/apk/"
hold_boot_setup "$LIVE"
# shellcheck disable=SC2046
stick_apk --root "$LIVE" --initdb add -q $(list "$IMAGE/packages-live") >/work/live.log 2>&1 ||
    { cat /work/live.log >&2; exit 1; }
give_boot_setup_back "$LIVE"
wait "$check" || { cat /work/check.log >&2; echo "error: apk cannot install the host from the stick" >&2; exit 1; }
rm -rf /work/check /work/resolve

say "Our program"
until [ -f /work/vmsitter ]; do
    [ ! -f /work/failed ] || { echo "error: the program did not build" >&2; exit 1; }
    sleep 1
done
mkdir -p "$LIVE/usr/local/bin" "$LIVE/usr/local/sbin"
install -m 755 /work/vmsitter "$LIVE/usr/local/bin/vmsitter"
ln -s vmsitter "$LIVE/usr/local/bin/vms"
install -m 755 "$IMAGE/live/vmsitter-start" "$LIVE/usr/local/sbin/vmsitter-start"
install -m 644 "$IMAGE/live/inittab" "$LIVE/etc/inittab"
# One of the two signs of our ISO. The other is on the kernel's start line.
echo "This machine was started from the vmsitter stick." >"$LIVE/etc/vmsitter-iso"
echo vmsitter >"$LIVE/etc/hostname"
printf '127.0.0.1 localhost vmsitter\n' >"$LIVE/etc/hosts"
printf '%s\n' /media/iso/apks/main /media/iso/apks/community >"$LIVE/etc/apk/repositories"
mkdir -p "$LIVE/media/iso" "$LIVE/media/isofile" "$LIVE/media/vmsitter"

# LVM must not switch on by itself: a disk with an old system on it would look in use.
# Only the rule that switches volumes on: the one that names them has to stay.
rm -f "$LIVE"/usr/lib/udev/rules.d/69-dm-lvm*.rules "$LIVE"/lib/udev/rules.d/69-dm-lvm*.rules
cat >"$LIVE/etc/lvm/lvmlocal.conf" <<'EOF'
global {
    event_activation = 0
}
activation {
    auto_activation_volume_list = []
}
EOF

for entry in sysinit:devfs sysinit:dmesg sysinit:udev sysinit:udev-trigger sysinit:udev-settle \
    boot:modules boot:sysctl boot:hostname boot:bootmisc \
    default:udev-postmount shutdown:killprocs shutdown:mount-ro; do
    service=${entry#*:}
    [ -f "$LIVE/etc/init.d/$service" ] || { echo "error: no service $service" >&2; exit 1; }
    mkdir -p "$LIVE/etc/runlevels/${entry%:*}"
    ln -sf "/etc/init.d/$service" "$LIVE/etc/runlevels/${entry%:*}/$service"
done
# Nobody logs in over the network: there is no SSH server at all.
[ ! -e "$LIVE/usr/sbin/sshd" ] || { echo "error: an SSH server is in the start system" >&2; exit 1; }
sed -i 's/^root:[^:]*:/root:*:/' "$LIVE/etc/shadow"
grep -q '^root:\*:' "$LIVE/etc/shadow" || { echo "error: root's password is not locked" >&2; exit 1; }

say "Kernel and initramfs"
kernel=$(ls "$LIVE/lib/modules")
depmod -b "$LIVE" "$kernel"
# The id says which stick we are: the initramfs looks for the drive with this file.
id=$(cat /proc/sys/kernel/random/uuid)
mkdir -p "$ISO/boot/grub" "$ISO/vmsitter"
echo "$id" >"$ISO/vmsitter/id-$id"
cp "$LIVE/boot/vmlinuz-lts" "$ISO/boot/vmlinuz"
sed "s/@ID@/$id/" "$IMAGE/init" >/work/init
mkdir -p /work/features.d
cat >/work/features.d/vmsitter.modules <<'EOF'
kernel/fs/isofs
kernel/fs/squashfs
kernel/fs/overlayfs
kernel/fs/fat
kernel/fs/exfat
kernel/fs/ntfs3
kernel/fs/nls
kernel/drivers/block/loop.*
EOF
echo 'features="ata base cdrom ext4 mmc nvme scsi usb virtio vmsitter"' >/work/mkinitfs.conf
mkinitfs -q -b "$LIVE" -P /work/features.d -c /work/mkinitfs.conf -i /work/init \
    -o "$ISO/boot/initramfs" "$kernel"
for module in squashfs isofs overlay vfat exfat ntfs3 loop usb-storage; do
    zcat "$ISO/boot/initramfs" | cpio -t 2>/dev/null | grep -q "/$module\.ko" ||
        { echo "error: the initramfs has no module $module" >&2; exit 1; }
done

say "The start system, packed"
mksquashfs "$LIVE" "$ISO/vmsitter/live.sqfs" -quiet -noappend -no-progress \
    -comp zstd -Xcompression-level 19 -wildcards -e 'boot/*' 'var/cache/apk/*'

say "Boot loaders"
sed "s/@ID@/$id/" "$IMAGE/grub.cfg" >"$ISO/boot/grub/grub.cfg"
cat >/work/early.cfg <<EOF
search --no-floppy --set=root --file /vmsitter/id-$id
set prefix=(\$root)/boot/grub
configfile \$prefix/grub.cfg
EOF
modules="part_msdos part_gpt iso9660 fat ext2 search search_label search_fs_file configfile normal
    linux chain test echo regexp sleep all_video"
# shellcheck disable=SC2086
grub-mkimage -O i386-pc-eltorito -d /usr/lib/grub/i386-pc -p /boot/grub -c /work/early.cfg \
    -o "$ISO/boot/grub/bios.img" biosdisk drivemap $modules
# shellcheck disable=SC2086
grub-mkimage -O x86_64-efi -d /usr/lib/grub/x86_64-efi -p /boot/grub -c /work/early.cfg \
    -o /work/bootx64.efi efifwsetup connectefi $modules
truncate -s 8M /work/efi.img
mkfs.vfat -n VMS_EFI /work/efi.img >/dev/null
mmd -i /work/efi.img ::EFI ::EFI/BOOT
mcopy -i /work/efi.img /work/bootx64.efi ::EFI/BOOT/BOOTX64.EFI
# Also in the ISO's own files, for tools that copy those to a stick.
mkdir -p "$ISO/EFI/BOOT"
cp /work/bootx64.efi "$ISO/EFI/BOOT/BOOTX64.EFI"

say "The drive for your keys and settings"
truncate -s 64M /work/drive.img
mkfs.vfat -F 32 -s 1 -n VMSITTER /work/drive.img >/dev/null
mmd -i /work/drive.img ::ssh-keys
mcopy -i /work/drive.img "$IMAGE/stick/settings.toml" ::settings.toml
# With the line ends of Windows, for Notepad.
sed 's/$/\r/' "$IMAGE/stick/README.txt" >/work/README.txt
mcopy -i /work/drive.img /work/README.txt ::README.txt

say "The ISO"
out=/out/vmsitter-$VERSION.iso
rm -f "$out"
# Partitions of the stick: 1 the ISO itself, 2 the drive VMSITTER, 3 the start part for UEFI.
xorriso -report_about WARNING -as mkisofs -o "$out" -V VMSITTER_ISO \
    -iso-level 3 -J -r -partition_offset 16 \
    --grub2-mbr /usr/lib/grub/i386-pc/boot_hybrid.img --mbr-force-bootable \
    -c boot/boot.cat -b boot/grub/bios.img -no-emul-boot -boot-load-size 4 -boot-info-table \
    --grub2-boot-info \
    -eltorito-alt-boot -e --interval:appended_partition_3:all:: -no-emul-boot \
    -append_partition 2 0x0c /work/drive.img \
    -append_partition 3 0xef /work/efi.img \
    "$ISO"
cp /work/packages "/out/vmsitter-$VERSION.packages.txt"

say "Size"
du -sh "$out" "$ISO/vmsitter/live.sqfs" "$ISO/apks" "$ISO/boot/initramfs"
[ "$(stat -c %s "$out")" -lt 2000000000 ] || { echo "error: too large for GitHub Releases" >&2; exit 1; }
rm -rf "$LIVE" "$ISO"
