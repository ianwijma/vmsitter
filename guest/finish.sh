#!/bin/sh
# Runs in the new Ubuntu, at the end of its install, in a chroot: services are
# switched on here, not started. Setup puts this on a small DVD, together with
# `host_key` (the host's public key) and `owner_keys`.
set -eux
user=agent
home=/home/$user
seed=/var/tmp

# sudo without a password, in a terminal and in windows.
echo "$user ALL=(ALL) NOPASSWD:ALL" >/etc/sudoers.d/90-vmsitter
chmod 440 /etc/sudoers.d/90-vmsitter
mkdir -p /etc/polkit-1/rules.d
cat >/etc/polkit-1/rules.d/49-vmsitter.rules <<'EOF'
polkit.addRule(function (action, subject) {
  if (subject.isInGroup("sudo")) return polkit.Result.YES;
});
EOF

# Nobody has a password: SSH with keys is the only way in from outside.
passwd -l $user
passwd -l root
mkdir -p /etc/ssh/sshd_config.d
printf 'PasswordAuthentication no\nKbdInteractiveAuthentication no\nPermitRootLogin prohibit-password\n' \
    >/etc/ssh/sshd_config.d/10-vmsitter.conf
systemctl enable ssh

# The host logs in as root, for example to put `vms` in here, and as the user.
# The owner's keys go to the user only.
mkdir -p /root/.ssh $home/.ssh
cp $seed/host_key /root/.ssh/authorized_keys
cat $seed/owner_keys $seed/host_key >$home/.ssh/authorized_keys
chmod 700 /root/.ssh $home/.ssh
chmod 600 /root/.ssh/authorized_keys $home/.ssh/authorized_keys

# The direct line to the host: load it at the start, so SSH listens on it too.
echo vmw_vsock_virtio_transport >/etc/modules-load.d/vmsitter.conf

# The console goes to the host, which keeps it as evidence when the VM dies.
cat >/etc/default/grub.d/99-vmsitter.cfg <<'EOF'
GRUB_CMDLINE_LINUX="$GRUB_CMDLINE_LINUX console=tty1 console=ttyS0 plymouth.ignore-serial-consoles"
EOF
update-grub

# The guest agent logs every command, and the stats send one every 5 seconds: keep
# those lines out of the log.
mkdir -p /etc/systemd/system/qemu-guest-agent.service.d
printf '[Service]\nLogLevelMax=notice\n' \
    >/etc/systemd/system/qemu-guest-agent.service.d/vmsitter.conf

# TRIM: deleted files give their space back to the host.
systemctl enable fstrim.timer

# Straight to the desktop, with Ubuntu's own login manager.
cat >/etc/gdm3/custom.conf <<EOF
[daemon]
AutomaticLoginEnable=true
AutomaticLogin=$user
EOF

# No lock, no sleep, no pop-ups.
mkdir -p /etc/dconf/profile /etc/dconf/db/local.d
printf 'user-db:user\nsystem-db:local\n' >/etc/dconf/profile/user
cat >/etc/dconf/db/local.d/00-vmsitter <<'EOF'
[org/gnome/desktop/session]
idle-delay=uint32 0

[org/gnome/desktop/screensaver]
lock-enabled=false

[org/gnome/desktop/lockdown]
disable-lock-screen=true

[org/gnome/settings-daemon/plugins/power]
sleep-inactive-ac-type='nothing'

[org/gnome/shell]
welcome-dialog-last-shown-version='999'
EOF
dconf update
systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target

# No welcome tour, and a password store that is never locked.
mkdir -p $home/.config $home/.local/share/keyrings
systemctl --global mask gnome-initial-setup-first-login.service gnome-initial-setup-upgrade-login.service
cat >$home/.local/share/keyrings/Default_keyring.keyring <<'EOF'
[keyring]
display-name=Default keyring
ctime=0
mtime=0
lock-on-idle=false
lock-after=false
EOF
printf 'Default_keyring' >$home/.local/share/keyrings/default
chmod 700 $home/.local/share/keyrings
chmod 600 $home/.local/share/keyrings/*
chown -R $user:$user $home

rm -f $seed/host_key $seed/owner_keys $seed/finish.sh
