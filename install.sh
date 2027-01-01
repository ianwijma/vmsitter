#!/bin/sh
# Puts vmsitter and the short name "vms" in /usr/local/bin. Nothing more. As root:
#
#   wget -qO- https://github.com/ianwijma/vmsitter/releases/latest/download/install.sh | sh
#
# VMSITTER_DOWNLOAD: another place to download from, instead of the newest release.

set -eu

die() {
	echo "vmsitter install: $*" >&2
	exit 1
}

# Everything happens in a function, so half a downloaded script does nothing.
main() {
	from=${VMSITTER_DOWNLOAD:-https://github.com/ianwijma/vmsitter/releases/latest/download}
	from=${from%/}
	dir=/usr/local/bin
	file=vmsitter-x86_64-linux

	[ "$(uname -s) $(uname -m)" = "Linux x86_64" ] || die "only for Linux on 64-bit Intel or AMD"
	[ "$(id -u)" = 0 ] || die "run it as root"

	mkdir -p "$dir"
	tmp=$(mktemp "$dir/vmsitter.XXXXXX")
	trap 'rm -f "$tmp"' EXIT

	sums=$(wget -q -T 30 -O - "$from/SHA256SUMS") || die "cannot download $from/SHA256SUMS"
	want=$(printf '%s\n' "$sums" | awk -v file="$file" '$2 == file || $2 == "*" file { print $1; exit }')
	[ -n "$want" ] || die "$from/SHA256SUMS has no checksum for $file"
	wget -q -T 30 -O "$tmp" "$from/$file" || die "cannot download $from/$file"
	got=$(sha256sum "$tmp" | cut -d ' ' -f 1)
	[ "$got" = "$want" ] || die "the download is damaged (wrong checksum). Nothing changed"

	chmod 755 "$tmp"
	mv -f "$tmp" "$dir/vmsitter"
	ln -sf vmsitter "$dir/vms"
	echo "Installed $("$dir/vmsitter" --version) in $dir."
}

main
