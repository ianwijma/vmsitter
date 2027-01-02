#!/usr/bin/env python3
"""Tries the ISO in QEMU, as a USB drive. Every disk is an image file.

    image/test.py [name ...]     all tries, or only the named ones

Needs /dev/kvm, qemu-system-x86_64, OVMF, docker, ssh-keygen, and the saved one-disk
machines of tests/machine/machine.sh (`up --one-disk mbr` and `gpt`, once).

Only one test machine runs at a time, of at most 6 GB, and it does not start when
less than 1.5 GB of memory would stay free.

Everything is under ~/.cache/vmsitter-iso (or $VMSITTER_ISO_CACHE): test/ is made
again each time, pictures/ has the screens. Disk commands only run inside the test
machines. Docker only handles the files on the stick's own drive, with mtools.
"""

import fcntl
import hashlib
import os
import shutil
import socket
import struct
import subprocess
import sys
import time
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CACHE = Path(os.environ.get("VMSITTER_ISO_CACHE", Path.home() / ".cache/vmsitter-iso"))
TEST = CACHE / "test"
PICTURES = CACHE / "pictures"
BASES = Path.home() / ".cache/vmsitter-test/base"
OVMF = Path("/usr/share/OVMF")
ALPINE = "alpine@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e"
GB = 1_000_000_000

# Made-up disks: the name shown by the installer, and the serial for /dev/disk/by-id.
ROCKET = ("Acme Rocket SSD", "ACME0001")
SPINNER = ("Globex Spinner HDD", "GLOBEX02")
HOST = ("Initech Cube SSD", "INITECH3")
OLD = ("Umbrella Vault HDD", "UMBRELLA4")


def by_id(disk):
    return f"/dev/disk/by-id/ata-{disk[0].replace(' ', '_')}_{disk[1]}"


# One test machine at a time on a computer, of at most 6 GB, and never one that would
# leave less than 1.5 GB free. In MiB.
MOST = 6144
SPARE = 1536
# The temporary machine that is kept for these tests.
TEST_HOST = "vmsitter-iso-test"
MACHINE_LOCK = Path.home() / ".cache/vmsitter-test-machine.lock"


def check_test_host():
    """Test machines only start on the computer that is kept for them. Anywhere else,
    such as on GitHub's machines, $VMSITTER_TEST_HOST has to name that computer."""
    name = socket.gethostname()
    if name != TEST_HOST and os.environ.get("VMSITTER_TEST_HOST") != name:
        raise RuntimeError(
            f"{name} is not the computer for test machines ({TEST_HOST}). Nothing was started. "
            "Is this really a computer for them? Then set VMSITTER_TEST_HOST to its name"
        )


def available():
    for line in Path("/proc/meminfo").read_text().splitlines():
        if line.startswith("MemAvailable:"):
            return int(line.split()[1]) // 1024
    raise RuntimeError("cannot read how much memory is free")


def reserve(memory, lock=MACHINE_LOCK, free=None):
    """The lock of the one test machine, as an open file. QEMU gets it too, so it is
    held for as long as the machine runs, also when this script is gone."""
    if memory > MOST:
        raise RuntimeError(f"a test machine gets at most {MOST} MiB, not {memory}")
    lock.parent.mkdir(parents=True, exist_ok=True)
    held = os.open(lock, os.O_RDWR | os.O_CREAT, 0o600)
    try:
        try:
            fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise RuntimeError("another test machine runs on this computer. One at a time") from None
        free = available() if free is None else free
        if free - memory < SPARE:
            raise RuntimeError(
                f"{free} MiB of memory is free: a machine of {memory} MiB would leave less than {SPARE}"
            )
    except BaseException:
        os.close(held)
        raise
    return held


class Machine:
    def __init__(
        self, name, firmware, stick, disks=(), network=True, kernel=None, nvme=None,
        memory=4096, cpus=2, ssh_port=None, extra=(),
    ):
        """Without a `stick` the machine starts from its first disk. With `ssh_port`,
        that port of this computer reaches the machine's SSH."""
        self.name, self.firmware = name, firmware
        self.folder = TEST / name
        self.folder.mkdir(parents=True, exist_ok=True)
        self.serial = self.folder / "serial.log"
        monitor = self.folder / "monitor.sock"
        monitor.unlink(missing_ok=True)
        nic = "user,model=virtio-net-pci"
        # A cable and an address, but nothing outside.
        if network == "restrict":
            nic += ",restrict=on"
        if ssh_port:
            nic += f",hostfwd=tcp:127.0.0.1:{ssh_port}-:22"
        command = [
            "qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-machine", "q35",
            "-smp", str(min(cpus, os.cpu_count() or 1)), "-m", str(memory), "-display", "none", "-vga", "std",
            "-device", "qemu-xhci,addr=0x5",
            "-monitor", f"unix:{monitor},server=on,wait=off",
            "-serial", f"file:{self.serial}",
            "-nic", nic if network else "none",
        ]
        if stick:
            command += [
                "-drive", f"if=none,id=stick,format=raw,file={stick}",
                "-device", "usb-storage,drive=stick,removable=on,bootindex=1",
            ]
        for number, (disk, path) in enumerate(disks):
            command += [
                "-drive", f"if=none,id=d{number},format=raw,file={path}",
                "-device",
                f"ide-hd,drive=d{number},bus=ide.{number},model={disk[0]},serial={disk[1]}",
            ]
        if nvme:
            # On the PCI bus before the stick, as in many PCs.
            command += [
                "-drive", f"if=none,id=n0,format=raw,file={nvme}",
                "-device", "nvme,drive=n0,serial=ACMENVME,addr=0x4",
            ]
        if firmware == "uefi":
            # Kept between two starts of one try, as a real machine keeps its settings.
            if not (self.folder / "vars.fd").exists():
                shutil.copy(OVMF / "OVMF_VARS_4M.fd", self.folder / "vars.fd")
            command += [
                "-drive", f"if=pflash,format=raw,readonly=on,file={OVMF / 'OVMF_CODE_4M.fd'}",
                "-drive", f"if=pflash,format=raw,file={self.folder / 'vars.fd'}",
            ]
        if kernel:
            command += ["-kernel", str(kernel[0]), "-initrd", str(kernel[1]), "-append", kernel[2]]
        command += extra
        check_test_host()
        self.lock = reserve(memory)
        self.process = subprocess.Popen(command, stdin=subprocess.DEVNULL, pass_fds=[self.lock])
        self.monitor = socket.socket(socket.AF_UNIX)
        for _ in range(100):
            try:
                self.monitor.connect(str(monitor))
                break
            except OSError:
                time.sleep(0.1)
        self.answer()

    def answer(self):
        data = b""
        while not data.endswith(b"(qemu) "):
            part = self.monitor.recv(4096)
            if not part:
                raise RuntimeError(f"{self.name}: QEMU stopped")
            data += part

    def ask(self, command):
        self.monitor.sendall(command.encode() + b"\n")
        self.answer()

    def key(self, *keys):
        for key in keys:
            self.ask(f"sendkey {key}")
            time.sleep(0.4)

    def type(self, text):
        names = {
            " ": "spc", "/": "slash", ".": "dot", "-": "minus", "_": "shift-minus",
            ">": "shift-dot", "&": "shift-7", "=": "equal",
        }
        for char in text:
            name = f"shift-{char.lower()}" if char.isupper() else names.get(char, char)
            self.ask(f"sendkey {name}")
            time.sleep(0.05)
        self.ask("sendkey ret")

    def picture(self, name):
        path = PICTURES / f"{self.name}-{name}.png"
        self.ask(f"screendump {path} -f png")
        return path

    def screen(self):
        path = self.folder / "screen.ppm"
        self.ask(f"screendump {path}")
        return path.read_bytes()

    def settle(self, seconds=4, limit=180):
        """Waits until the screen stops changing. A blinking cursor does not count."""
        end, since, last = time.time() + limit, time.time(), self.screen()
        while time.time() < end:
            time.sleep(0.7)
            now = self.screen()
            changed = len(now) != len(last) or sum(a != b for a, b in zip(now, last)) > 600
            if changed:
                since, last = time.time(), now
            elif time.time() - since >= seconds:
                return
        raise RuntimeError(f"{self.name}: the screen did not settle")

    def wait_installer(self, limit=180):
        """Waits for the blue of the installer's steps: nothing before them has it."""
        end = time.time() + limit
        while time.time() < end:
            # A PPM picture: three lines of header, then red, green and blue per dot.
            dots = self.screen().split(b"\n", 3)[3]
            # The exact shade differs per screen mode.
            blue = sum(
                1
                for at in range(0, len(dots) - 2, 3)
                if dots[at + 2] > 120 and dots[at] < 40 and dots[at + 1] < 40
            )
            if blue > 500:
                self.settle(3)
                return
            time.sleep(2)
        self.picture("no-installer")
        raise RuntimeError(f"{self.name}: the installer did not start")

    def menu(self):
        """Stops the countdown of the start menu, with "install" or the default left."""
        for _ in range(16):
            time.sleep(0.7)
            self.key("up")

    def wait_serial(self, text, limit=180):
        end = time.time() + limit
        while time.time() < end:
            if self.serial.exists() and text in self.serial.read_text(errors="replace"):
                return
            if self.process.poll() is not None:
                break
            time.sleep(1)
        raise RuntimeError(f"{self.name}: no `{text}` on the serial line")

    def close(self):
        self.process.kill()
        self.process.wait()
        if self.lock is not None:
            os.close(self.lock)
            self.lock = None


def fingerprint(path):
    """A checksum of the content of a sparse image, without reading the holes."""
    checksum = hashlib.sha256()
    block = 64 * 1024
    empty = bytes(block)
    with open(path, "rb") as file:
        end = file.seek(0, os.SEEK_END)
        checksum.update(struct.pack("<Q", end))
        at = 0
        while at < end:
            try:
                data_at = os.lseek(file.fileno(), at, os.SEEK_DATA)
            except OSError:
                break
            hole = os.lseek(file.fileno(), data_at, os.SEEK_HOLE)
            # Whole blocks, so that the same content always gives the same checksum.
            at = data_at // block * block
            while at < hole:
                data = os.pread(file.fileno(), block, at)
                if data != empty[: len(data)]:
                    checksum.update(struct.pack("<Q", at) + data)
                at += block
    return checksum.hexdigest()


def blank(path, size):
    with open(path, "wb") as file:
        file.truncate(size)
    return path


def sparse_copy(source, target):
    subprocess.run(["cp", "--sparse=always", "--reflink=auto", source, target], check=True)
    return target


def in_container(script, *mounts):
    command = ["docker", "run", "--rm", "--name", f"vmsitter-iso-test-{os.getpid()}"]
    command += ["-v", f"{TEST}:/test"]
    for mount in mounts:
        command += ["-v", mount]
    owner = f"{os.getuid()}:{os.getgid()}"
    script = f"set -eu; trap 'chown -R {owner} /test' EXIT; apk add -q mtools dosfstools xorriso\n{script}"
    subprocess.run(command + [ALPINE, "sh", "-c", script], check=True)


def drive_offset(iso):
    """Where the drive VMSITTER starts: the second entry of the table of partitions."""
    with open(iso, "rb") as file:
        table = file.read(512)
    entry = table[446 + 16 : 446 + 32]
    assert entry[4] == 0x0C, "partition 2 of the ISO is not the FAT drive"
    return struct.unpack("<I", entry[8:12])[0] * 512


def probe(machine, script):
    """Boots into rescue and runs the script from the stick. Output: serial line."""
    machine.menu()
    machine.key("down", "down", "ret")
    # Typed again until the script says it runs: the shell takes a while to be there.
    for attempt in range(8):
        time.sleep(10)
        machine.settle(3)
        machine.type(f"sh /media/vmsitter/{script} >/dev/ttyS0 2>&1")
        try:
            machine.wait_serial("PROBE-START", 5)
            break
        except RuntimeError:
            if attempt == 7:
                machine.picture("stuck")
                raise
    machine.wait_serial("PROBE-END", 300)
    return machine.serial.read_text(errors="replace")


# What makes the test disks. Runs inside a test machine.
PREPARE = f"""echo PROBE-START
set -ex
modprobe ext4
for disk in {by_id(HOST)} {by_id(OLD)}; do
    e2label $disk-part2 vmsitter-host
    blkid $disk-part2
done
printf 'label: gpt\\ntype=linux\\n' | sfdisk -q {by_id(SPINNER)}
udevadm settle
mkfs.ext4 -q -L holiday {by_id(SPINNER)}-part1
pvcreate -q -ff -y {by_id(ROCKET)}
vgcreate -q vmsitter {by_id(ROCKET)}
lvcreate -q -L 4G -n vm vmsitter
sync
echo PROBE-END
"""

CHECK = f"""
echo PROBE-START
echo "== signs"; cat /proc/cmdline; ls /etc/vmsitter-iso
echo "== by-id"; ls /dev/disk/by-id/
echo "== by-partuuid"; ls /dev/disk/by-partuuid/
echo "== labels"; blkid
echo "== lvm, may list but not be active"; lvs -o lv_name,lv_active vmsitter; ls /dev/mapper
echo "== tools"; for tool in sfdisk partx blkid setup-disk wipefs; do command -v $tool || echo MISSING $tool; done
echo "== network"; sleep 5; ip -4 -o addr show scope global
wget -q -T 20 -O /dev/null https://dl-cdn.alpinelinux.org/alpine/ ; echo internet-exit $?
echo "== mounts"; grep -E ' /media/' /proc/mounts
echo "== listening"; netstat -ltn; ls /usr/sbin/sshd
echo "== install in rescue"; vmsitter install --stick /media/vmsitter </dev/null
echo "== apk from the stick, no network"; apk add socat qemu-img xorriso; echo apk-exit $?
echo PROBE-END
"""


def prepare(iso):
    """The sticks, the keys and the disks that are shared by the tries."""
    shutil.rmtree(TEST, ignore_errors=True)
    TEST.mkdir(parents=True)
    PICTURES.mkdir(parents=True, exist_ok=True)
    stick = TEST / "stick"
    stick.mkdir()
    # A throwaway key. The private half stands for the mistake of putting one on the stick.
    subprocess.run(
        ["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "added-later", "-f", stick / "key"],
        check=True,
    )
    (stick / "broken.pub").write_text("ssh-ed25519 AAAAC3Nza-cut-off broken\n")
    (stick / "unattended.toml").write_text(
        # No `erase`, and that disk is not empty: refused. test-host.py installs.
        f'unattended = true\ndisk = "{by_id(SPINNER)}"\nhost_name = "otter"\n'
    )
    (stick / "prepare.sh").write_text(PREPARE)
    (stick / "check.sh").write_text(CHECK)
    for name in ("plain", "keys", "unattended", "probe"):
        sparse_copy(iso, TEST / f"{name}.iso")
    at = drive_offset(iso)
    in_container(
        f"""
for name in keys unattended; do
    mcopy -i /test/$name.iso@@{at} /test/stick/key.pub ::ssh-keys/
done
mcopy -i /test/keys.iso@@{at} /test/stick/broken.pub ::ssh-keys/
mcopy -i /test/keys.iso@@{at} /test/stick/key ::ssh-keys/id_ed25519
mcopy -o -i /test/unattended.iso@@{at} /test/stick/unattended.toml ::settings.toml
mcopy -i /test/probe.iso@@{at} /test/stick/prepare.sh /test/stick/check.sh ::

# The ISO as a file on a FAT drive, as Ventoy keeps it.
xorriso -osirrox on -indev /test/plain.iso -extract /boot/vmlinuz /test/vmlinuz \\
    -extract /boot/initramfs /test/initramfs 2>/dev/null
truncate -s 2G /test/ventoy.raw
mkfs.vfat -F 32 -n VENTOY /test/ventoy.raw >/dev/null
mcopy -i /test/ventoy.raw /test/plain.iso ::vmsitter.iso
mmd -i /test/ventoy.raw ::ssh-keys
mcopy -i /test/ventoy.raw /test/stick/key.pub ::ssh-keys/
"""
    )
    sparse_copy(BASES / "alpine-3.25.1-2-mbr/system.raw", TEST / "host-mbr.raw")
    sparse_copy(BASES / "alpine-3.25.1-2-gpt/system.raw", TEST / "host-gpt.raw")
    blank(TEST / "rocket.raw", 1000 * GB)
    blank(TEST / "spinner.raw", 500 * GB)
    machine = Machine(
        "prepare",
        "bios",
        TEST / "probe.iso",
        [
            (ROCKET, TEST / "rocket.raw"),
            (SPINNER, TEST / "spinner.raw"),
            (HOST, TEST / "host-mbr.raw"),
            (OLD, TEST / "host-gpt.raw"),
        ],
    )
    try:
        probe(machine, "prepare.sh")
    finally:
        machine.close()


def disks_for(name, *wanted):
    """Own copies of the test disks for one try, with their checksums."""
    sources = {ROCKET: "rocket.raw", SPINNER: "spinner.raw"}
    sources.update({HOST: "host-mbr.raw", OLD: "host-gpt.raw"})
    disks = [(disk, sparse_copy(TEST / sources[disk], TEST / f"{name}-{disk[1]}.raw")) for disk in wanted]
    return disks, [fingerprint(path) for _, path in disks]


def unchanged(name, disks, before):
    for (disk, path), old in zip(disks, before):
        if fingerprint(path) != old:
            raise RuntimeError(f"{name}: {disk[0]} was written to")


def walk(firmware):
    """Every step by hand, with a key that was added after the ISO was written."""
    name = f"walk-{firmware}"
    empty = (blank(TEST / f"{name}-empty.raw", 1000 * GB),)
    disks, _ = disks_for(name, SPINNER)
    disks = [(ROCKET, empty[0])] + disks
    before = [fingerprint(path) for _, path in disks]
    machine = Machine(name, firmware, TEST / "keys.iso" if firmware == "bios" else sparse_copy(TEST / "keys.iso", TEST / f"{name}.iso"), disks)
    try:
        machine.menu()
        machine.picture("0-menu")
        machine.key("ret")
        machine.settle(8)
        machine.picture("1-name")
        for step in ("2-network", "3-disk", "4-space", "5-password", "6-tools", "7-check"):
            machine.key("ret")
            machine.settle(2)
            machine.picture(step)
        # "Erase and install" is left alone here. test-host.py presses it.
        unchanged(name, disks, before)
    finally:
        machine.close()


def plain(firmware):
    """A stick that nobody changed: the steps ask for a key."""
    name = f"plain-{firmware}"
    disks, before = disks_for(name, ROCKET)
    machine = Machine(name, firmware, sparse_copy(TEST / "plain.iso", TEST / f"{name}.iso"), disks)
    try:
        machine.menu()
        machine.key("ret")
        machine.wait_installer()
        machine.picture("1-name")
        # Name, network, space. Then, with no key on the stick, the step that asks.
        for _ in range(3):
            machine.key("ret")
            machine.settle(2)
        machine.picture("2-keys")
        unchanged(name, disks, before)
    finally:
        machine.close()


def unattended(firmware):
    """settings.toml answers everything: no key is pressed at all."""
    name = f"unattended-{firmware}"
    disks, before = disks_for(name, ROCKET, SPINNER)
    machine = Machine(name, firmware, sparse_copy(TEST / "unattended.iso", TEST / f"{name}.iso"), disks)
    try:
        machine.wait_serial("installer: ended with 1")
        machine.settle(4)
        machine.picture("end")
        unchanged(name, disks, before)
    finally:
        machine.close()


def host(firmware):
    """Next to a disk with a host, the menu starts that one by itself."""
    name = f"host-{firmware}"
    disk = HOST if firmware == "bios" else OLD
    disks, before = disks_for(name, ROCKET, disk)
    machine = Machine(name, firmware, sparse_copy(TEST / "keys.iso", TEST / f"{name}.iso"), disks)
    try:
        time.sleep(7 if firmware == "bios" else 9)
        machine.picture("menu")
        # The disk was installed with its console on the serial line.
        machine.wait_serial("testhost login:", 120)
        # The host itself writes to its disk. The other one stays as it was.
        unchanged(name, disks[:1], before[:1])
    finally:
        machine.close()


def host_install(firmware):
    """Installing again is still a choice, and shows what is on the disk."""
    name = f"again-{firmware}"
    disks, before = disks_for(name, HOST)
    machine = Machine(name, firmware, sparse_copy(TEST / "keys.iso", TEST / f"{name}.iso"), disks)
    try:
        machine.menu()
        machine.key("ret")
        machine.settle(8)
        # Name, network, space, password, tools.
        for _ in range(5):
            machine.key("ret")
            machine.settle(2)
        machine.picture("check")
        unchanged(name, disks, before)
    finally:
        machine.close()


def nvme_first(firmware):
    """A drive that comes before the stick: the menu must still find its own files."""
    name = f"nvme-{firmware}"
    disk = blank(TEST / f"{name}-nvme.raw", 500 * GB)
    before = fingerprint(disk)
    stick = sparse_copy(TEST / "keys.iso", TEST / f"{name}.iso")
    machine = Machine(name, firmware, stick, nvme=disk)
    try:
        machine.menu()
        machine.key("ret")
        machine.wait_installer()
        machine.picture("installer")
        if fingerprint(disk) != before:
            raise RuntimeError(f"{name}: the NVMe disk was written to")
    finally:
        machine.close()


def rescue(firmware):
    """The rescue entry: what the start system has, without the word for installing."""
    name = f"rescue-{firmware}"
    disks, before = disks_for(name, ROCKET, SPINNER)
    # Without a network on BIOS, to see that apk needs none. With one on UEFI.
    network = firmware == "uefi"
    stick = sparse_copy(TEST / "probe.iso", TEST / f"{name}.iso")
    machine = Machine(name, firmware, stick, disks, network=network)
    try:
        output = probe(machine, "check.sh")
        (PICTURES / f"{name}.txt").write_text(output)
        wanted_lines = [
            "/etc/vmsitter-iso", by_id(ROCKET).split("/")[-1], 'LABEL="holiday"',
            "not started from the vmsitter stick", "apk-exit 0",
        ]
        if network:
            wanted_lines.append("internet-exit 0")
        if "MISSING " in output.split("== network")[0].split("== tools")[1]:
            raise RuntimeError(f"{name}: a tool is missing")
        for wanted in wanted_lines:
            if wanted not in output:
                raise RuntimeError(f"{name}: `{wanted}` is not in the output")
        if "vmsitter.iso=1" in output.split("== by-id")[0]:
            raise RuntimeError(f"{name}: rescue has the word for installing")
        unchanged(name, disks, before)
    finally:
        machine.close()


def ventoy(firmware):
    """The ISO as a file on another USB drive, started the way Ventoy's menu does."""
    name = f"ventoy-{firmware}"
    disks, before = disks_for(name, ROCKET)
    kernel = (TEST / "vmlinuz", TEST / "initramfs", "quiet loglevel=3 nomodeset vmsitter.iso=1")
    machine = Machine(name, firmware, sparse_copy(TEST / "ventoy.raw", TEST / f"{name}.img"), disks, kernel=kernel)
    try:
        machine.wait_installer()
        for _ in range(5):
            machine.key("ret")
            machine.settle(2)
        machine.picture("check")
        unchanged(name, disks, before)
    finally:
        machine.close()


TRIES = {
    "walk-bios": (walk, "bios"),
    "walk-uefi": (walk, "uefi"),
    "plain-bios": (plain, "bios"),
    "plain-uefi": (plain, "uefi"),
    "unattended-bios": (unattended, "bios"),
    "unattended-uefi": (unattended, "uefi"),
    "host-bios": (host, "bios"),
    "host-uefi": (host, "uefi"),
    "again-bios": (host_install, "bios"),
    "nvme-uefi": (nvme_first, "uefi"),
    "rescue-bios": (rescue, "bios"),
    "rescue-uefi": (rescue, "uefi"),
    "ventoy-bios": (ventoy, "bios"),
}


def main():
    names = sys.argv[1:] or list(TRIES)
    # The names become folders that are deleted.
    if unknown := [name for name in names if name not in TRIES]:
        sys.exit(f"no try {', '.join(unknown)}. There are: {', '.join(TRIES)}")
    check_test_host()
    version = next(
        line.split('"')[1]
        for line in (ROOT / "Cargo.toml").read_text().splitlines()
        if line.startswith("version = ")
    )
    iso = ROOT / "dist" / f"vmsitter-{version}.iso"
    fresh = (TEST / "probe.iso").exists() and (TEST / "iso.sha").exists()
    checksum = hashlib.sha256(iso.read_bytes() + Path(__file__).read_bytes()).hexdigest()
    if not (fresh and (TEST / "iso.sha").read_text() == checksum):
        print("Preparing the sticks and disks...", flush=True)
        prepare(iso)
        (TEST / "iso.sha").write_text(checksum)
    for name in names:
        shutil.rmtree(TEST / name, ignore_errors=True)

    failed = []
    # One machine at a time: see `reserve`.
    for name in names:
        try:
            TRIES[name][0](TRIES[name][1])
            print(f"ok    {name}", flush=True)
        except Exception as error:
            failed.append(name)
            print(f"FAIL  {name}: {error}", flush=True)
    print(f"Pictures: {PICTURES}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
