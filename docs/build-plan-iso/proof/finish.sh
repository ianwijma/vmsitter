#!/bin/sh
# Runs in the new Ubuntu, at the end of the install. Tested by hand on 2027-01-02,
# with Ubuntu Desktop 26.04.1. Thread 23 turns this into code.
set -eux
user=agent
home=/home/$user

# SSH and the guest agent are not on Ubuntu's Desktop ISO. Without internet.
dpkg -i /var/tmp/debs/*.deb

# sudo without a password, in a terminal and in windows.
echo "$user ALL=(ALL) NOPASSWD:ALL" >/etc/sudoers.d/90-vmsitter
chmod 440 /etc/sudoers.d/90-vmsitter
mkdir -p /etc/polkit-1/rules.d
cat >/etc/polkit-1/rules.d/49-vmsitter.rules <<'EOF'
polkit.addRule(function (action, subject) {
  if (subject.isInGroup("sudo")) return polkit.Result.YES;
});
EOF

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

# The owner's keys, no welcome tour, and a password store that is never locked.
mkdir -p $home/.ssh $home/.config $home/.local/share/keyrings
cp /var/tmp/authorized_keys $home/.ssh/authorized_keys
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
chmod 700 $home/.ssh $home/.local/share/keyrings
chmod 600 $home/.ssh/authorized_keys $home/.local/share/keyrings/*
chown -R $user:$user $home

passwd -l $user
rm -rf /var/tmp/debs /var/tmp/authorized_keys
