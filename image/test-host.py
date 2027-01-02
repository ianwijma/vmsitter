#!/usr/bin/env python3
"""From the stick to a host, in QEMU. Every disk is an image file.

    image/test-host.py [name ...]    all tries, or only the named ones

Needs what test.py needs, and dist/vmsitter-<version>.iso. One test machine runs at a
time (test.py has the limits). The desktop tries need about 7 GB of free memory, 40 GB
of disk and internet. desktop-uefi copies the ISO of Ubuntu Desktop from
$VMSITTER_UBUNTU (or ~/.cache/vmsitter-ubuntu-desktop), desktop-bios downloads it and
has its plug pulled during the download.

Under ~/.cache/vmsitter-iso (or $VMSITTER_ISO_CACHE): test-host/ is made again each
time, pictures/host-<time>/<try>/ (or $VMSITTER_RUN instead of host-<time>) has the
screens: the key moments by number, and in all/ every change of the screens of the
host and the VM.

The installer only runs inside the test machines. The only SSH key that goes into
them is made here and thrown away.
"""

import os
import re
import socket
import struct
import subprocess
import sys
import threading
import time
import zlib
from pathlib import Path

sys.dont_write_bytecode = True
import test as t  # noqa: E402

WORK = t.CACHE / "test-host"
RUN = t.PICTURES / (os.environ.get("VMSITTER_RUN") or time.strftime("host-%Y%m%d-%H%M"))
UBUNTU = Path(os.environ.get("VMSITTER_UBUNTU", Path.home() / ".cache/vmsitter-ubuntu-desktop"))
PASSWORD = "test-pass-1"
DATA = ("Globex Spinner HDD", "GLOBEX02")
LOCK = threading.Lock()


def say(text):
    with LOCK:
        print(f"{time.strftime('%H:%M:%S')} {text}", flush=True)


def png(path, ppm):
    _, size, _, dots = ppm.split(b"\n", 3)
    width, height = (int(word) for word in size.split())
    rows = b"".join(b"\0" + dots[y * width * 3 : (y + 1) * width * 3] for y in range(height))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows, 3)) + chunk(b"IEND", b"")
    )


def differs(one, other):
    """How many blocks of 16 dots differ. A cursor, a clock or a number is only a few."""
    if one is None or len(one) != len(other):
        return 1_000_000
    return sum(one[at : at + 48] != other[at : at + 48] for at in range(0, len(one), 48))


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def desktop_memory():
    """As much as a test machine may have here, for a VM with a desktop in it."""
    return min(t.MOST, max(4096, t.available() - t.SPARE - 256))


class Try:
    """One try: its folder, its pictures, and the machine that runs now."""

    def __init__(self, name):
        self.name = name
        self.folder = WORK / name
        self.folder.mkdir(parents=True)
        self.pictures = RUN / name
        # Of an earlier run with the same $VMSITTER_RUN.
        shutil_rmtree(self.pictures)
        (self.pictures / "all").mkdir(parents=True)
        self.number = 0
        self.started = time.time()
        self.times = []
        self.machine = None
        # When a picture of the host's and of the VM's screen was last kept.
        self.kept = {}
        self.port = free_port()
        self.key = self.folder / "key"
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "test", "-f", self.key], check=True)
        self.stop = threading.Event()
        self.watchers = []
        # The one SSH connection that all commands go through.
        self.control = self.folder / "ctl"
        self.connecting = threading.Lock()

    # Disks and the stick.

    def stick(self, settings=None):
        """A copy of the ISO with the key, and perhaps settings.toml, on its drive."""
        iso = t.sparse_copy(ISO, self.folder / "stick.iso")
        at = t.drive_offset(iso)
        inside = f"/test/{self.name}"
        command = f"mcopy -o -i {inside}/stick.iso@@{at} {inside}/key.pub ::ssh-keys/"
        if settings:
            (self.folder / "settings.toml").write_text(settings)
            command += f"\nmcopy -o -i {inside}/stick.iso@@{at} {inside}/settings.toml ::settings.toml"
        in_container(command)
        return iso

    def empty(self, name="target.raw", size=200):
        return t.blank(self.folder / name, size * t.GB)

    def data(self, name="data.raw", size=100):
        """A disk with a file system and data on it, as somebody's second disk."""
        path = self.empty(name, size)
        in_container(f"apk add -q e2fsprogs; mkfs.ext4 -q -F -L holiday /test/{self.name}/{name}")
        with open(path, "r+b") as file:
            for at in (10 * t.GB, 50 * t.GB, size * t.GB - 4096):
                file.seek(at)
                file.write(b"holiday pictures" * 256)
        return path

    # The machine.

    def start(self, firmware, stick, disks, memory=4096, cpus=4, network=True, extra=()):
        watch = self.folder / "watch.sock"
        watch.unlink(missing_ok=True)
        extra = ["-monitor", f"unix:{watch},server=on,wait=off", *extra]
        self.machine = t.Machine(
            f"../test-host/{self.name}", firmware, stick, disks, network=network,
            memory=memory, cpus=cpus, ssh_port=self.port if network is True else None, extra=extra,
        )
        self.stop = threading.Event()
        self.watchers = [threading.Thread(target=self.watch_host, args=(watch, self.stop), daemon=True)]
        self.watchers[0].start()
        return self.machine

    def watch_vm_too(self):
        thread = threading.Thread(target=self.watch_vm, args=(self.stop,), daemon=True)
        thread.start()
        self.watchers.append(thread)

    def close(self):
        """Pulls the plug."""
        self.stop.set()
        if self.machine:
            self.machine.close()
            self.machine = None
        for watcher in self.watchers:
            watcher.join(30)
        self.watchers = []
        self.disconnect()

    # Pictures.

    def keep(self, last, now, name):
        """A big change at once. A small one, such as the status line of Ubuntu's
        installer, at most once per 2 minutes."""
        change = differs(last, now)
        # A cursor is only a block or two.
        due = time.time() - self.kept.get(name, 0) >= 120
        if change <= 120 and not (due and change > 4):
            return last
        self.kept[name] = time.time()
        png(self.pictures / "all" / f"{time.strftime('%H%M%S')}-{name}.png", now)
        return now

    def watch_host(self, path, stop):
        monitor = socket.socket(socket.AF_UNIX)
        for _ in range(100):
            try:
                monitor.connect(str(path))
                break
            except OSError:
                time.sleep(0.1)

        def answer():
            data = b""
            while not data.endswith(b"(qemu) "):
                part = monitor.recv(4096)
                if not part:
                    raise OSError("QEMU stopped")
                data += part

        dump, last = self.folder / "watch.ppm", None
        try:
            answer()
            while not stop.is_set():
                monitor.sendall(f"screendump {dump}\n".encode())
                answer()
                last = self.keep(last, dump.read_bytes(), "host")
                stop.wait(2.5)
        except (OSError, ValueError):
            pass

    def vm_screen(self):
        """The screen of the VM inside the host, or of Ubuntu's installer."""
        script = (
            "d=$(virsh -c qemu:///system list --name 2>/dev/null | head -n1); [ -n \"$d\" ] && "
            "virsh -c qemu:///system qemu-monitor-command \"$d\" --hmp 'screendump /tmp/vm.ppm' >/dev/null "
            "&& cat /tmp/vm.ppm"
        )
        done = self.ssh(script, text=False)
        return done.stdout if done.returncode == 0 and done.stdout.startswith(b"P6") else None

    def watch_vm(self, stop):
        last = None
        while not stop.is_set():
            now = self.vm_screen()
            if now:
                last = self.keep(last, now, "vm")
            stop.wait(3)

    def moment(self, name, ppm=None):
        """A key moment, by number."""
        self.number += 1
        ppm = ppm or self.machine.screen()
        png(self.pictures / f"{self.number:02}-{name}.png", ppm)
        seconds = int(time.time() - self.started)
        self.times.append((name, seconds))
        (self.pictures / "times.txt").write_text("".join(f"{at:6}s  {what}\n" for what, at in self.times))
        say(f"{self.name}: {self.number:02} {name} at {seconds}s")

    # Inside the host.

    def ssh_command(self, *more):
        """`ssh` with only the throwaway key, through the shared connection."""
        return [
            "ssh", "-F", "/dev/null", "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none",
            "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
            "-o", "LogLevel=ERROR", "-o", "ConnectTimeout=5", "-o", "ServerAliveInterval=5",
            "-o", f"ControlPath={self.control}", "-i", str(self.key), "-p", str(self.port), *more,
        ]

    def connect(self):
        """Opens the shared connection, if it is not there. Without one, each command
        makes its own, so a failure here does not matter."""
        with self.connecting:
            if self.control.exists():
                return
            master = self.ssh_command("-o", "ControlPersist=120", "-M", "-N", "-f", "root@127.0.0.1")
            quiet = subprocess.DEVNULL
            try:
                subprocess.run(master, stdin=quiet, stdout=quiet, stderr=quiet, timeout=15)
            except subprocess.TimeoutExpired:
                pass

    def disconnect(self):
        if self.control.exists():
            quiet = subprocess.DEVNULL
            subprocess.run(self.ssh_command("-O", "exit", "root@127.0.0.1"), stdout=quiet, stderr=quiet)
            self.control.unlink(missing_ok=True)

    def ssh(self, command, text=True, timeout=60):
        self.connect()
        arguments = self.ssh_command("root@127.0.0.1", command)
        try:
            return subprocess.run(arguments, capture_output=True, text=text, timeout=timeout)
        except subprocess.TimeoutExpired:
            return subprocess.CompletedProcess(arguments, 255, "" if text else b"", "")

    def wait_ssh(self, limit=300):
        end = time.time() + limit
        while time.time() < end:
            if self.ssh("true").returncode == 0:
                return
            time.sleep(3)
        self.moment("no-answer")
        raise RuntimeError(f"{self.name}: the host does not answer over SSH")


def in_container(script):
    command = ["docker", "run", "--rm", "-v", f"{WORK}:/test"]
    owner = f"{os.getuid()}:{os.getgid()}"
    script = f"set -eu; trap 'chown -R {owner} /test' EXIT; apk add -q mtools\n{script}"
    subprocess.run(command + [t.ALPINE, "sh", "-c", script], check=True)


def expect_quietly(attempt, what, condition):
    if not condition:
        raise RuntimeError(f"{attempt.name}: {what}")


def expect(attempt, what, condition):
    expect_quietly(attempt, what, condition)
    say(f"{attempt.name}: ok, {what}")


# The installer on the stick.

def to_check_screen(attempt, disks=2, password=True, pictures=True):
    """Walks the steps up to the check of everything."""
    machine = attempt.machine
    moment = attempt.moment if pictures else lambda name: None
    machine.menu()
    moment("stick-menu")
    machine.key("ret")
    machine.wait_installer()
    for name in ["step-name", "step-network"] + (["step-disk"] if disks > 1 else []) + ["step-space"]:
        moment(name)
        machine.key("ret")
        machine.settle(2)
    moment("step-password")
    if password:
        machine.type(PASSWORD)
        machine.settle(2)
        machine.type(PASSWORD)
    else:
        machine.key("ret")
    machine.settle(2)
    moment("step-tools")
    machine.key("ret")
    machine.settle(3)
    moment("step-check")


def erase_and_install(attempt):
    attempt.machine.key("right")
    attempt.machine.settle(2)
    attempt.moment("erase-and-install")
    attempt.machine.key("ret")


def watch_install(attempt):
    """The steps of the install, until the restart."""
    machine = attempt.machine
    for number, name in enumerate(["split", "alpine", "packages", "files", "finish"], 1):
        machine.wait_serial(f"{number}/5", 900)
        time.sleep(1)
        attempt.moment(f"install-{name}")
    machine.wait_serial("installer: ended with 0", 300)
    time.sleep(1)
    attempt.moment("installed-restarting")


def first_start(attempt, menu):
    """After the restart: the stick's menu starts the host, which starts the setup."""
    # The help under the menu is the same, whatever is chosen in it.
    def help_text(screen):
        return screen[len(screen) * 76 // 100 : len(screen) * 86 // 100]

    end = time.time() + 120
    time.sleep(12)
    while menu and time.time() < end:
        now = attempt.machine.screen()
        if differs(help_text(menu), help_text(now)) < 40:
            time.sleep(0.5)
            attempt.moment("stick-menu-starts-the-host")
            break
        time.sleep(0.5)
    else:
        expect(attempt, "the stick's menu came back after the restart", not menu)
    attempt.wait_ssh()
    time.sleep(2)
    attempt.moment("host-first-start")


def check_host(attempt, password):
    """A normal Alpine host, and nothing of the stick's own system."""
    def output(command):
        done = attempt.ssh(command)
        return done.stdout.strip()

    start_line = output("cat /proc/cmdline")
    expect(attempt, "no sign on the start line", "vmsitter.iso" not in start_line)
    expect(attempt, "the screen is driven as on any Alpine", "nomodeset" not in start_line)
    expect(attempt, "no sign file", output("ls /etc/vmsitter-iso 2>/dev/null") == "")
    expect(attempt, "its own inittab", "vmsitter" not in output("cat /etc/inittab") and "getty" in output("cat /etc/inittab"))
    expect(attempt, "LVM as Alpine has it", output("grep -c '^[^#]*event_activation = 0' /etc/lvm/lvmlocal.conf") in ("", "0"))
    repositories = output("cat /etc/apk/repositories")
    expect(attempt, "packages from the internet", "/media/" not in repositories and "/community" in repositories)
    sshd = output("/usr/sbin/sshd -T").lower()
    expect(attempt, "SSH with keys only", "passwordauthentication no" in sshd and "kbdinteractiveauthentication no" in sshd)
    shadow = output("grep ^root: /etc/shadow").split(":")[1]
    expect(attempt, "root's password " + ("set" if password else "off"), shadow.startswith("$6$") if password else shadow == "*")
    found = output(f"grep -rl -- '{PASSWORD}' /var/log /etc /root /var/lib/vmsitter 2>/dev/null")
    expect(attempt, "the password is in no file", found == "")
    settings = output("cat /etc/vmsitter/settings.toml")
    disk = re.search(r'^disk = "(/dev/disk/by-partuuid/[^"]+)"', settings, re.M)
    expect(attempt, "the VM's disk by partuuid", disk and "unattended" not in settings)
    expect(attempt, "the link of that partuuid", output(f"readlink -f {disk[1]}").endswith("3"))
    expect(attempt, "the stall stats", output("ls /proc/pressure") != "")
    expect(attempt, "the label of a whole host", "vmsitter-host" in output("ls /dev/disk/by-label"))


def wait_setup_runs(attempt):
    end = time.time() + 600
    while time.time() < end:
        status = attempt.ssh("vms status").stdout
        if "Setup:" in status:
            say(f"{attempt.name}: vms status says\n{status}")
            attempt.moment("first-setup-runs")
            return
        time.sleep(3)
    raise RuntimeError(f"{attempt.name}: the first setup did not start")


def copy_ubuntu(attempt):
    """Puts the ISO of Ubuntu Desktop in the host, so that it is not downloaded."""
    found = sorted(UBUNTU.glob("ubuntu-*-desktop-amd64.iso"))
    expect_quietly(attempt, f"the ISO of Ubuntu Desktop is in {UBUNTU} (or set VMSITTER_UBUNTU)", found)
    iso = found[-1]
    # Not before: a cut while setup makes the VM's disk needs a person.
    end = time.time() + 600
    while "Downloading" not in attempt.ssh("cat /run/vmsitter/progress").stdout:
        expect_quietly(attempt, "the download starts", time.time() < end)
        time.sleep(3)
    # `[v]ms`, so that pkill does not find the shell that runs it.
    done = attempt.ssh(
        "rc-service vmsitter-first stop; pkill -f '[v]ms setup'; pkill wget; "
        "mkdir -p /var/lib/vmsitter/images && rm -f /var/lib/vmsitter/images/*.part && echo ready"
    )
    expect(attempt, f"setup is stopped for the copy ({done.returncode}: {done.stdout} {done.stderr})", "ready" in done.stdout)
    with open(iso, "rb") as file:
        command = attempt.ssh_command("root@127.0.0.1", f"cat >/var/lib/vmsitter/images/{iso.name}")
        subprocess.run(command, stdin=file, check=True)
    attempt.ssh("rc-service -q vmsitter-first zap; rc-service -q vmsitter-first start")


def to_desktop(attempt, limit=9000, on_download=None):
    """Waits for `vms status` to say running, with a picture at each step of setup."""
    end = time.time() + limit
    last = ""
    said = time.time()
    while time.time() < end:
        line = attempt.ssh("cat /run/vmsitter/progress 2>/dev/null").stdout.strip()
        step = re.sub(r"[0-9]+", "", line)
        if step and step != last:
            last = step
            word = re.sub(r"[^a-z]+", "-", step.lower()).strip("-")[:40]
            time.sleep(2)
            attempt.moment(f"setup-{word}")
            vm = attempt.vm_screen()
            if vm:
                attempt.moment(f"vm-{word}", vm)
        percent = re.search(r"Downloading Ubuntu, ([0-9]+)%", line)
        if on_download and percent and int(percent[1]) >= 10:
            on_download(attempt)
            on_download, last = None, ""
        if attempt.ssh("test -e /var/lib/vmsitter/first-setup-done").returncode == 0:
            break
        if time.time() - said > 300:
            say(f"{attempt.name}: at `{line}`")
            said = time.time()
        time.sleep(10)
    else:
        attempt.moment("setup-did-not-end")
        say(attempt.ssh("tail -n 30 /var/log/vmsitter-setup.log").stdout)
        raise RuntimeError(f"{attempt.name}: the setup did not end")
    status = attempt.ssh("vms status").stdout
    say(f"{attempt.name}: vms status says\n{status}")
    (attempt.pictures / "vms-status.txt").write_text(status)
    expect(attempt, "the VM runs", re.search(r"VM: +running", status) and "Healthy:   yes" in status)
    attempt.moment("host-ready")
    time.sleep(30)
    attempt.moment("desktop", attempt.vm_screen())


def untouched(attempt, what, path, before):
    expect(attempt, f"{what} was not written to", t.fingerprint(path) == before)


# The tries.

def walk_bios(attempt):
    """Every step by hand, two disks, the one with data first."""
    stick, data, target = attempt.stick(), attempt.data(), attempt.empty()
    before_data, before_stick = t.fingerprint(data), t.fingerprint(stick)
    machine = attempt.start("bios", stick, [(DATA, data), (t.ROCKET, target)])
    machine.menu()
    menu = machine.screen()
    to_check_screen(attempt)
    erase_and_install(attempt)
    watch_install(attempt)
    first_start(attempt, menu)
    check_host(attempt, password=True)
    # The password is for the keyboard.
    machine.type("root")
    time.sleep(2)
    machine.type(PASSWORD)
    time.sleep(3)
    machine.type("touch /root/typed")
    end = time.time() + 30
    while (found := attempt.ssh("test -e /root/typed").returncode) and time.time() < end:
        time.sleep(2)
    expect(attempt, "login with the keyboard", found == 0)
    attempt.moment("login-with-the-keyboard")
    wait_setup_runs(attempt)
    untouched(attempt, "the second disk", data, before_data)
    untouched(attempt, "the stick", stick, before_stick)


def desktop_uefi(attempt):
    """By hand on UEFI, two disks in the other order, all the way to the desktop."""
    stick, data, target = attempt.stick(), attempt.data(), attempt.empty()
    before_data = t.fingerprint(data)
    machine = attempt.start("uefi", stick, [(t.ROCKET, target), (DATA, data)], memory=desktop_memory(), cpus=8)
    machine.menu()
    menu = machine.screen()
    to_check_screen(attempt, password=False)
    erase_and_install(attempt)
    watch_install(attempt)
    first_start(attempt, menu)
    check_host(attempt, password=False)
    copy_ubuntu(attempt)
    attempt.watch_vm_too()
    to_desktop(attempt)
    untouched(attempt, "the second disk", data, before_data)


def desktop_bios(attempt):
    """Without a keyboard, one empty disk, the download for real, the plug pulled."""
    target = attempt.empty()
    settings = f'unattended = true\ndisk = "{t.by_id(t.ROCKET)}"\nhost_name = "otter"\n'
    stick = attempt.stick(settings)
    disks = [(t.ROCKET, target)]
    attempt.start("bios", stick, disks, memory=desktop_memory(), cpus=8)
    time.sleep(5)
    attempt.moment("stick-menu")
    watch_install(attempt)
    first_start(attempt, None)
    check_host(attempt, password=False)
    attempt.watch_vm_too()

    def pull_the_plug(attempt):
        def size():
            done = attempt.ssh("cat /var/lib/vmsitter/images/*.part | wc -c")
            return int(done.stdout or 0)

        # How large the whole file is, as the server says.
        length = attempt.ssh(
            "f=$(basename /var/lib/vmsitter/images/*.part .part); "
            "wget --spider -S -T 60 https://releases.ubuntu.com/26.04/$f 2>&1 | grep -i content-length | tail -n 1",
            timeout=90,
        ).stdout.split()
        expect_quietly(attempt, "the server says how large the ISO is", length)
        total = int(length[-1])
        before = size()
        attempt.moment("plug-pulled-during-the-download")
        attempt.close()
        attempt.start("bios", stick, disks, memory=desktop_memory(), cpus=8)
        time.sleep(5)
        attempt.moment("power-back-stick-menu")
        attempt.wait_ssh()
        # What the disk held when the power went: the newest part was not on it yet.
        kept = size()
        attempt.watch_vm_too()
        end = time.time() + 600
        while not (found := re.search(r"Downloading Ubuntu, ([0-9]+)%", attempt.ssh("cat /run/vmsitter/progress").stdout)):
            expect_quietly(attempt, "the setup goes on by itself", time.time() < end)
            time.sleep(2)
        say(f"{attempt.name}: ok, the setup goes on by itself")
        attempt.moment("download-goes-on")
        say(f"{attempt.name}: {before} bytes before the cut, {kept} after it, then {found[1]}%")
        expect(attempt, "the download goes on where the disk was", kept > 0 and int(found[1]) >= kept * 100 // total)

    to_desktop(attempt, on_download=pull_the_plug)


def refused(attempt, firmware, stick, disks, text, name, pick_install=False, **options):
    """Starts the stick and expects the installer to stop, and write nothing."""
    before = [t.fingerprint(path) for _, path in disks]
    machine = attempt.start(firmware, stick, disks, **options)
    if pick_install:
        machine.menu()
        machine.key("ret")
    machine.wait_serial("installer: ended with 1", 240)
    time.sleep(2)
    attempt.moment(name)
    attempt.close()
    for (disk, path), old in zip(disks, before):
        untouched(attempt, f"{name}: {disk[0]}", path, old)


def refusals(attempt):
    data, empty = attempt.data(), attempt.empty("empty.raw")

    def unattended(disk, more=""):
        return attempt.stick(f'unattended = true\ndisk = "{disk}"\n{more}')

    refused(attempt, "bios", unattended(t.by_id(DATA)), [(DATA, data)], "not empty", "refused-not-empty")
    refused(attempt, "bios", unattended("/dev/sda", "erase = true\n"), [(DATA, data)], "fixed name", "refused-dev-sda")
    # A fixed address on a network that leads nowhere: a way out, but no internet.
    fixed = 'host_address = "10.0.2.15/24"\nvm_address = "10.0.2.16/24"\ngateway = "10.0.2.2"\n'
    refused(
        attempt, "uefi", unattended(t.by_id(t.ROCKET), fixed), [(t.ROCKET, empty)], "no internet",
        "refused-no-internet", network="restrict",
    )
    card = ["-netdev", "user,id=n1", "-device", "virtio-net-pci,netdev=n1,id=card"]
    stick = unattended(t.by_id(t.ROCKET))
    before = t.fingerprint(empty)
    machine = attempt.start("bios", stick, [(t.ROCKET, empty)], network=False, extra=card)
    machine.ask("set_link card off")
    machine.wait_serial("installer: ended with 1", 240)
    time.sleep(2)
    attempt.moment("refused-no-cable")
    attempt.close()
    untouched(attempt, "the disk without a cable", empty, before)


def refusal_host(attempt):
    """A disk with a host: the menu starts it, and `unattended` never installs over it.
    With fixed addresses, those of QEMU's own network."""
    target = attempt.empty()
    stick = attempt.stick(
        f'unattended = true\ndisk = "{t.by_id(t.ROCKET)}"\nerase = true\n'
        'host_address = "10.0.2.15/24"\nvm_address = "10.0.2.16/24"\n'
        'gateway = "10.0.2.2"\ndns = "10.0.2.3"\n'
    )
    disks = [(t.ROCKET, target)]
    attempt.start("bios", stick, disks)
    watch_install(attempt)
    first_start(attempt, None)
    address = attempt.ssh("ip -4 -o addr show lan0").stdout
    expect(attempt, "the fixed address on lan0", "10.0.2.15/24" in address and "dynamic" not in address)
    attempt.ssh("sync; poweroff")
    time.sleep(8)
    attempt.close()
    before = t.fingerprint(target)
    refused(attempt, "bios", stick, disks, "already", "refused-host-there", pick_install=True)
    expect(attempt, "the host is as it was", t.fingerprint(target) == before)


def changed_disk(attempt):
    """The disk is swapped between choosing and writing."""
    # The same size and model: only the serial number tells them apart.
    chosen, other = attempt.empty("chosen.raw"), attempt.data("other.raw", 200)
    before = t.fingerprint(chosen), t.fingerprint(other)
    scsi = [
        "-device", "virtio-scsi-pci,id=scsi0",
        "-drive", f"if=none,id=chosen,format=raw,file={chosen}",
        "-device", "scsi-hd,id=disk,drive=chosen,bus=scsi0.0,serial=ACME0001,product=Rocket",
    ]
    machine = attempt.start("bios", attempt.stick(), [], extra=scsi)
    to_check_screen(attempt, disks=1, password=False, pictures=False)
    machine.ask("device_del disk")
    time.sleep(3)
    machine.ask(f"drive_add 0 if=none,id=other,format=raw,file={other}")
    machine.ask("device_add scsi-hd,id=disk2,drive=other,bus=scsi0.0,serial=OTHER002,product=Rocket")
    time.sleep(3)
    erase_and_install(attempt)
    machine.wait_serial("installer: ended with 1", 240)
    time.sleep(2)
    attempt.moment("refused-disk-changed")
    attempt.close()
    untouched(attempt, "the chosen disk", chosen, before[0])
    untouched(attempt, "the disk that took its place", other, before[1])


def older_vm(attempt):
    """Another disk holds a VM of vmsitter: the setup would take that one. Refused."""
    old, target = attempt.empty("old.raw", 100), attempt.empty()
    stick = attempt.stick()
    at = t.drive_offset(ISO)
    (attempt.folder / "prepare.sh").write_text(
        "echo PROBE-START\n"
        f"pvcreate -q -ff -y {t.by_id(DATA)} && vgcreate -q vmsitter {t.by_id(DATA)}\n"
        "sync\necho PROBE-END\n"
    )
    inside = f"/test/{attempt.name}"
    in_container(f"mcopy -o -i {inside}/stick.iso@@{at} {inside}/prepare.sh ::")
    machine = attempt.start("bios", stick, [(DATA, old), (t.ROCKET, target)])
    t.probe(machine, "prepare.sh")
    attempt.close()
    settings = f'unattended = true\ndisk = "{t.by_id(t.ROCKET)}"\n'
    disks = [(DATA, old), (t.ROCKET, target)]
    refused(attempt, "bios", attempt.stick(settings), disks, "holds a VM", "refused-older-vm-on-another-disk")


def cut(attempt):
    """The plug pulled during the split and during Alpine's install. It starts over."""
    for number, (step, wait) in enumerate((("1/5", 0.2), ("2/5", 12), ("3/5", 5))):
        firmware = "uefi" if number == 2 else "bios"
        target = attempt.empty(f"target-{number}.raw")
        stick = attempt.stick()
        disks = [(t.ROCKET, target)]
        machine = attempt.start(firmware, stick, disks)
        to_check_screen(attempt, disks=1, password=False, pictures=False)
        erase_and_install(attempt)
        machine.wait_serial(step, 600)
        time.sleep(wait)
        attempt.moment(f"plug-pulled-at-{number + 1}")
        attempt.close()
        (attempt.folder / "vars.fd").unlink(missing_ok=True)
        # Again from the stick: the installer, not a half host.
        machine = attempt.start(firmware, stick, disks)
        to_check_screen(attempt, disks=1, password=False, pictures=False)
        attempt.moment(f"starts-over-check-{number + 1}")
        erase_and_install(attempt)
        watch_install(attempt)
        first_start(attempt, None)
        check_host(attempt, password=False)
        attempt.close()


def cut_setup(attempt):
    """The plug pulled while the first setup makes the pool. With its mark it starts
    over by itself. Without the mark it refuses and changes nothing."""
    lvm = "pvs --noheadings -o pv_name,pv_uuid,vg_name; lvs -a --noheadings -o lv_name,segtype vmsitter"
    # Frozen as soon as this works: with the mark and perhaps nothing else, and with
    # the volume there.
    marked = "[ -e /var/lib/vmsitter/making-pool ]"
    volume = "pvs --noheadings -o pv_name 2>/dev/null | grep -q ."
    for number, (moment, keep_mark) in enumerate(((marked, True), (volume, True), (volume, False))):
        target = attempt.empty(f"target-{number}.raw")
        stick = attempt.stick(f'unattended = true\ndisk = "{t.by_id(t.ROCKET)}"\n')
        disks = [(t.ROCKET, target)]
        attempt.start("bios", stick, disks)
        watch_install(attempt)
        end = time.time() + 300
        time.sleep(15)
        while attempt.ssh("true").returncode != 0:
            expect_quietly(attempt, "the host answers", time.time() < end)
            time.sleep(0.5)
        frozen = attempt.ssh(f"until {moment}; do sleep 0.05; done; pkill -STOP -f '[v]ms setup'", timeout=200)
        expect(attempt, f"setup is frozen ({frozen.returncode} {frozen.stderr})", frozen.returncode == 0)
        # The LVM command that was running ends by itself.
        time.sleep(5)
        if not keep_mark:
            attempt.ssh("rm /var/lib/vmsitter/making-pool")
        attempt.ssh("sync")
        done = attempt.ssh(f"{{ {lvm}; }} 2>&1")
        say(f"{attempt.name}: cut {number + 1} ({done.returncode} {done.stderr}), with this on the disk:\n{done.stdout}")
        whole = re.search(r"^ +vm +thin", done.stdout, re.M)
        expect(attempt, "the pool was not finished", not whole)
        attempt.moment(f"plug-pulled-while-making-the-pool-{number + 1}")
        attempt.close()

        attempt.start("bios", stick, disks)
        attempt.wait_ssh()
        end = time.time() + 400
        if keep_mark:
            while "Downloading" not in attempt.ssh("cat /run/vmsitter/progress").stdout:
                expect_quietly(attempt, "setup starts over and goes on", time.time() < end)
                time.sleep(3)
            say(attempt.ssh("cat /var/log/vmsitter-setup.log").stdout)
            expect(attempt, "it went on by itself, to the download", True)
            expect(attempt, "the mark is gone", attempt.ssh("test ! -e /var/lib/vmsitter/making-pool").returncode == 0)
        else:
            note = "/run/vmsitter/attention/first-setup"
            while "did not finish" not in (text := attempt.ssh(f"cat {note}").stdout):
                expect_quietly(attempt, "setup says that it stops", time.time() < end)
                time.sleep(3)
            say(f"{attempt.name}: {text}")
            after = attempt.ssh(f"{{ {lvm}; }} 2>&1").stdout
            say(after)
            # The number of the volume is the same: nothing was made anew.
            numbers = re.findall(r"\S{6}-\S{4}-\S{4}-\S{4}-\S{4}-\S{4}-\S{6}", done.stdout)
            expect(attempt, "without the mark nothing is cleared", numbers and all(n in after for n in numbers))
            time.sleep(6)
        attempt.moment(f"after-the-cut-{number + 1}")
        attempt.close()


def cut_unattended(attempt):
    """Without a keyboard, after a cut on an empty disk: a clear message, no loop."""
    target = attempt.empty()
    stick = attempt.stick(f'unattended = true\ndisk = "{t.by_id(t.ROCKET)}"\n')
    disks = [(t.ROCKET, target)]
    machine = attempt.start("bios", stick, disks)
    machine.wait_serial("3/5", 600)
    attempt.close()
    refused(attempt, "bios", stick, disks, "did not finish", "refused-unfinished-without-erase")


TRIES = {
    "walk-bios": walk_bios,
    "refusals": refusals,
    "refusal-host": refusal_host,
    "changed-disk": changed_disk,
    "older-vm": older_vm,
    "cut": cut,
    "cut-unattended": cut_unattended,
    "cut-setup": cut_setup,
    "desktop-uefi": desktop_uefi,
    "desktop-bios": desktop_bios,
}


def run(name):
    shutil_rmtree(WORK / name)
    attempt = Try(name)
    try:
        TRIES[name](attempt)
        say(f"ok    {name} in {int(time.time() - attempt.started)}s")
        return True
    except Exception as error:
        say(f"FAIL  {name}: {error}")
        if attempt.machine:
            try:
                attempt.moment("failed")
            except Exception:
                pass
        return False
    finally:
        attempt.close()


def shutil_rmtree(path):
    subprocess.run(["rm", "-rf", str(path)], check=True)


def main():
    names = sys.argv[1:] or list(TRIES)
    # The names become folders that are deleted.
    if unknown := [name for name in names if name not in TRIES]:
        sys.exit(f"no try {', '.join(unknown)}. There are: {', '.join(TRIES)}")
    t.check_test_host()
    WORK.mkdir(parents=True, exist_ok=True)
    (t.TEST).mkdir(parents=True, exist_ok=True)
    # One after the other: only one test machine at a time.
    results = [run(name) for name in names]
    say(f"Pictures: {RUN}")
    sys.exit(0 if all(results) else 1)


version = next(
    line.split('"')[1] for line in (t.ROOT / "Cargo.toml").read_text().splitlines() if line.startswith("version = ")
)
ISO = t.ROOT / "dist" / f"vmsitter-{version}.iso"

if __name__ == "__main__":
    main()
