#!/bin/sh
# Installs a Horadric node on Linux, for this user, with no admin rights:
#
#   curl -fsSL https://horadric.dev/install.sh | sh
#
# Puts `horadric` in ~/.local/bin and runs `horadric node install`: a
# systemd user service, kept running logged out, and the Claude Code
# hooks. Then, with a terminal to answer in, `horadric node signin`: a
# code to confirm in any browser, and a brother of yours that lets this
# node in, so it joins the brotherhood as a PC does. Without one, run
# that later yourself. A Windows Horadric can also reach the node over
# ssh.
set -eu

releases="https://github.com/Mopra/horadric.dev/releases/latest/download"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

linux() {
	case "$(uname -m)" in
	x86_64 | amd64) ;;
	*)
		echo "The Horadric node is built for x86_64 Linux only so far."
		exit 1
		;;
	esac
	url="${HORADRIC_DOWNLOAD:-$releases/Horadric-linux-x86_64.tar.gz}"
	echo "Downloading the Horadric node..."
	curl -fsSL "$url" -o "$tmp/horadric.tar.gz"
	tar -xzf "$tmp/horadric.tar.gz" -C "$tmp"
	bin="$HOME/.local/bin"
	mkdir -p "$bin"
	# Moved into place rather than written over, so a node running the
	# old binary keeps running until the service restarts it.
	install -m 755 "$tmp/horadric" "$bin/horadric.new"
	mv -f "$bin/horadric.new" "$bin/horadric"
	"$bin/horadric" node install
	systemctl --user restart horadric.service || true
	case ":$PATH:" in
	*":$bin:"*) ;;
	*) echo "$bin is not on your PATH yet. Add it, so \`ssh <this host> horadric node --stdio\` finds it." ;;
	esac
	# Piped into sh, stdin is the script: the questions go to the
	# terminal itself, when there is one.
	if [ -z "${HORADRIC_NO_SIGNIN:-}" ] && (: </dev/tty) 2>/dev/null; then
		"$bin/horadric" node signin </dev/tty || echo "Not signed in yet: run \`horadric node signin\` when you are ready."
	else
		echo "To join your brotherhood, run \`horadric node signin\` in a terminal."
	fi
}

case "$(uname -s)" in
Linux) linux ;;
*)
	echo "Horadric is for Windows (https://horadric.dev), with this Linux node for linked machines. There is no build for this system."
	exit 1
	;;
esac
