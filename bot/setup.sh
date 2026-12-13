#!/usr/bin/env bash
# Sets up the base for the bot on a Linux machine (Ubuntu 24.04): its two
# users, their limits, the wall around their ports, the tools, the Claude
# Code CLI and a browser it can be watched in. See README.md beside this file.
#
# Run as root from a copy of the whole bot/ folder:  sudo bash setup.sh
# Safe to run twice: every step looks before it acts and says what it did.
# It also moves a machine set up by its first version (the browser and its
# view as the bot's own user services) to this one.
#
# The machine may be running other people's production, so this script
# never upgrades or removes a package, never restarts a service it did not
# create, and never touches a firewall table but its own.

set -euo pipefail

BOT=bot
BOT_HOME=/home/bot
NODE=botnode
NODE_HOME=/home/botnode
PORT_DEBUG=43110
PORT_VNC=43120
PORT_NOVNC=43121
# noVNC's own defaults suit a fast LAN. These suit a link with 100 ms or
# more: connect at once, fit the window, JPEG only where it pays, little
# compression work for the server, a dot for the cursor, back after a drop.
VIEW_QUERY="autoconnect=1&resize=scale&quality=6&compression=2&show_dot=1&reconnect=1"
ETC=/etc/horadric-bot
CHROMIUM=/opt/horadric-bot/chromium
WRAPPER=/usr/local/lib/horadric-bot/claude-as-bot
WRAPPERS_DIR=/usr/local/lib/horadric-bot
SUDOERS=/etc/sudoers.d/horadric-bot
TOKEN_TOOL=/usr/local/sbin/horadric-bot-token
CRED_HELPER=/usr/local/bin/git-credential-horadric-bot
TOKENS="$NODE_HOME/.config/horadric-bot/tokens"
UNITS="bot-vnc.service bot-browser.service bot-novnc.service"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

did()  { printf '  did   %s\n' "$*"; }
ok()   { printf '  ok    %s\n' "$*"; }
step() { printf '\n== %s\n' "$*"; }
die()  { printf '\nSTOPPED: %s\n' "$*" >&2; exit 1; }

FAILED=0
pass() { printf '  pass  %s\n' "$*"; }
fail() { printf '  FAIL  %s\n' "$*"; FAILED=1; }

[ "$(id -u)" -eq 0 ] || die "run as root"
for f in units/horadric-bot-wall.nft units/horadric-bot-wall.service units/horadric-bot.slice \
         units/bot-vnc.service units/bot-browser.service units/bot-novnc.service \
         apparmor/horadric-bot-chromium sudoers/horadric-bot sudoers/claude-as-bot \
         wrappers/git-as-bot wrappers/read-as-bot wrappers/sensor-as-bot \
         sbin/horadric-bot-token sbin/git-credential-horadric-bot; do
  [ -f "$HERE/$f" ] || die "missing $HERE/$f, copy the whole bot/ folder"
done
# Commands for the bot run from a folder it can read.
cd /

# Copies a file into place only when it differs. Returns 0 when it wrote.
put() { # src dst mode owner
  if [ -f "$2" ] && cmp -s "$1" "$2"; then
    return 1
  fi
  install -D -m "$3" -o "$4" -g "$4" "$1" "$2"
  return 0
}

# A package is installed only if the plan adds packages and nothing else.
# An upgrade or a removal could restart or break a service that is running,
# and that is the human's call, not this script's.
apt_add() {
  local missing=() p plan
  for p in "$@"; do
    dpkg-query -W -f='${Status}' "$p" 2>/dev/null | grep -q 'install ok installed' || missing+=("$p")
  done
  if [ ${#missing[@]} -eq 0 ]; then
    ok "packages already there"
    return
  fi
  if [ -z "${APT_UPDATED:-}" ]; then
    apt-get update -qq
    APT_UPDATED=1
  fi
  plan="$(apt-get install --dry-run --no-install-recommends "${missing[@]}")"
  if grep -qE '^Remv ' <<<"$plan"; then
    grep -E '^Remv ' <<<"$plan" >&2
    die "apt would remove packages, nothing was installed"
  fi
  if grep -qE '^Inst [^ ]+ \[' <<<"$plan"; then
    grep -E '^Inst [^ ]+ \[' <<<"$plan" >&2
    die "apt would upgrade packages, nothing was installed"
  fi
  DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l NEEDRESTART_SUSPEND=1 \
    apt-get install -y -qq --no-install-recommends -o DPkg::Lock::Timeout=300 "${missing[@]}" >/dev/null
  did "installed: $(grep -E '^Inst ' <<<"$plan" | awk '{print $2}' | tr '\n' ' ')"
}

# -------------------------------------------------------------- 1. users
step "1. The users"
# Two users, so that what the bot runs can never command the node that
# runs it: botnode holds the node, its keys, ledger and audit; bot runs the
# Claude sessions and the browser and cannot read any of that.
make_user() { # name home
  if id "$1" >/dev/null 2>&1; then
    ok "user $1 exists"
  else
    useradd --system --create-home --home-dir "$2" --shell /bin/bash --user-group "$1"
    did "created system user $1"
  fi
  [ "$(getent passwd "$1" | cut -d: -f6)" = "$2" ] || die "$1 has another home than $2"
  # The bot's home is opened to the node's group in step 10, and stays so.
  if [ "$1" = "$BOT" ] && [ "$(stat -c %a:%G "$2")" = "710:$NODE" ]; then
    ok "home of $1 is 0710, entered by $NODE only"
  elif [ "$(stat -c %a "$2")" != 700 ]; then
    chmod 700 "$2"
    did "home of $1 set to 0700"
  fi
  case "$(passwd -S "$1" | awk '{print $2}')" in
    L) ok "password of $1 is locked" ;;
    *) passwd -l "$1" >/dev/null; did "locked the password of $1" ;;
  esac
  [ "$(id -Gn "$1")" = "$1" ] || die "$1 is in other groups than its own: $(id -Gn "$1")"
  ok "$1 is uid $(id -u "$1"), in no group but its own"
}
make_user "$BOT" "$BOT_HOME"
make_user "$NODE" "$NODE_HOME"
BOT_UID="$(id -u "$BOT")"
NODE_UID="$(id -u "$NODE")"

# The viewer is the admin user the human tunnels in as to watch the
# browser. It is the only one besides root let through to the view's ports.
VIEWER_FILE="$ETC/wall-viewer.nft"
VIEWER="${HORADRIC_BOT_VIEWER:-}"
if [ -z "$VIEWER" ] && [ -f "$VIEWER_FILE" ]; then
  VIEWER="$(sed -n 's/^define viewer = \([a-z_][a-z0-9_-]*\)$/\1/p' "$VIEWER_FILE")"
fi
[ -n "$VIEWER" ] || VIEWER="${SUDO_USER:-}"
[ -n "$VIEWER" ] || die "name the admin user who watches the browser: HORADRIC_BOT_VIEWER=<user> bash setup.sh"
id "$VIEWER" >/dev/null 2>&1 || die "the viewer $VIEWER is not a user here"
case "$VIEWER" in root|"$BOT"|"$NODE") die "the viewer must be the admin user, not $VIEWER" ;; esac
ok "the viewer is $VIEWER"

as_bot() {
  runuser -u "$BOT" -- env HOME="$BOT_HOME" USER="$BOT" LOGNAME="$BOT" \
    PATH="$BOT_HOME/.local/bin:/usr/local/bin:/usr/bin:/bin" "$@"
}

# -------------------------------------------------------------- 2. limits
step "2. Limits"
# Claude sessions start through sudo, which opens no login session, so they
# stay in the cgroup of the node that started them. That makes botnode's
# slice the budget of the node and every session; the browser and its view
# have their own slice (3 GB, see units/horadric-bot.slice). Nothing
# should run in bot's own slice any more, so it gets little.
SLICE_CHANGED=0
limits() { # slice max high cpu tasks
  local f
  f="$(mktemp)"
  cat >"$f" <<EOF
# Written by the Horadric bot's setup.sh. The bot shares its machine, so
# whatever it starts can never take the memory or the CPU from the rest.
[Slice]
MemoryMax=$2
MemoryHigh=$3
CPUQuota=$4
TasksMax=$5
EOF
  if put "$f" "/etc/systemd/system/$1.d/limits.conf" 644 root; then
    SLICE_CHANGED=1
    did "wrote /etc/systemd/system/$1.d/limits.conf"
  else
    ok "limits of $1 already there"
  fi
  rm -f "$f"
}
limits "user-$NODE_UID.slice" 2560M 2304M 150% 768
limits "user-$BOT_UID.slice" 1G 896M 100% 256
if put "$HERE/units/horadric-bot.slice" /etc/systemd/system/horadric-bot.slice 644 root; then
  SLICE_CHANGED=1
  did "wrote horadric-bot.slice, the browser's budget"
else
  ok "horadric-bot.slice already there"
fi
[ "$SLICE_CHANGED" = 1 ] && systemctl daemon-reload

if [ -e "/var/lib/systemd/linger/$NODE" ]; then
  ok "linger is on for $NODE"
else
  loginctl enable-linger "$NODE"
  did "linger on for $NODE, so the node runs without a login"
fi

# ---------------------------------------------------------------- 3. wall
step "3. The wall around the bot's ports"
command -v nft >/dev/null || die "nft is not installed"
WALL_CHANGED=0
VF="$(mktemp)"
printf '# Written by setup.sh: the admin user let through to the view of the browser.\ndefine viewer = %s\n' "$VIEWER" >"$VF"
put "$VF" "$VIEWER_FILE" 644 root && WALL_CHANGED=1
rm -f "$VF"
put "$HERE/units/horadric-bot-wall.nft" "$ETC/wall.nft" 644 root && WALL_CHANGED=1
if put "$HERE/units/horadric-bot-wall.service" /etc/systemd/system/horadric-bot-wall.service 644 root; then
  systemctl daemon-reload
  WALL_CHANGED=1
fi
nft -c -f "$ETC/wall.nft" || die "the wall's rules do not load"
systemctl is-enabled -q horadric-bot-wall.service 2>/dev/null || systemctl enable -q horadric-bot-wall.service
if ! systemctl is-active -q horadric-bot-wall.service; then
  systemctl start horadric-bot-wall.service
  did "wall loaded (table inet horadric_bot)"
elif [ "$WALL_CHANGED" = 1 ]; then
  systemctl reload horadric-bot-wall.service
  did "wall reloaded with the new rules"
else
  ok "wall is up"
fi
nft list table inet horadric_bot >/dev/null || die "the wall's table is missing"

# --------------------------------------------------------------- 4. tools
step "4. Tools"
apt_add git curl ca-certificates xauth tigervnc-standalone-server tigervnc-tools novnc websockify tmux jq unzip \
  fonts-liberation fonts-noto-color-emoji
if command -v node >/dev/null; then
  NODE_MAJOR="$(node --version | sed 's/^v\([0-9]*\).*/\1/')"
  [ "$NODE_MAJOR" -ge 20 ] || die "the system Node is $(node --version); the bot needs 20 or newer. Put one under $BOT_HOME/.local/node, never system wide."
  ok "system Node $(node --version) is new enough, left as it is"
else
  die "no Node on this machine. Put one under $BOT_HOME/.local/node for the bot, then run again."
fi

# -------------------------------------------------------------- 5. claude
step "5. Claude Code for $BOT, and the one way $NODE starts it"
if [ -x "$BOT_HOME/.local/bin/claude" ]; then
  ok "claude is installed"
else
  runuser -l "$BOT" -c 'curl -fsSL https://claude.ai/install.sh | bash' >/dev/null 2>&1 \
    || die "the Claude Code installer failed"
  did "installed claude with the native installer (not logged in)"
fi
# sudo matches the path it is given, and the CLI is a link into a versions
# folder the bot writes. A wrapper owned by root is a path the bot cannot
# swap, so the rule names that and nothing else.
if put "$HERE/sudoers/claude-as-bot" "$WRAPPER" 755 root; then
  did "installed $WRAPPER"
else
  ok "$WRAPPER is there"
fi
# The node runs git in the bot's folders and reads its files only through
# these, as bot, so nothing the bot left there runs or opens as botnode.
# Its sensors run through the third, as bot too.
for w in git-as-bot read-as-bot sensor-as-bot; do
  if put "$HERE/wrappers/$w" "$WRAPPERS_DIR/$w" 755 root; then
    did "installed $WRAPPERS_DIR/$w"
  else
    ok "$WRAPPERS_DIR/$w is there"
  fi
done
chmod 755 "$WRAPPERS_DIR"
# The human gives the node its GitHub token with this, never in a chat.
if put "$HERE/sbin/horadric-bot-token" "$TOKEN_TOOL" 755 root; then
  did "installed $TOKEN_TOOL"
else
  ok "$TOKEN_TOOL is there"
fi
# The node's git asks this for a token per GitHub owner. Root's, so the
# node cannot change what it runs.
if put "$HERE/sbin/git-credential-horadric-bot" "$CRED_HELPER" 755 root; then
  did "installed $CRED_HELPER"
else
  ok "$CRED_HELPER is there"
fi
SU_TMP="$(mktemp)"
install -m 440 "$HERE/sudoers/horadric-bot" "$SU_TMP"
visudo -cqf "$SU_TMP" >/dev/null || { rm -f "$SU_TMP"; die "the sudo rule does not parse"; }
if [ -f "$SUDOERS" ] && cmp -s "$SU_TMP" "$SUDOERS"; then
  ok "sudo rule is there"
else
  # A name with a dot is skipped by sudo, so a half written file is never read.
  install -m 440 -o root -g root "$SU_TMP" "/etc/sudoers.d/.horadric-bot.new"
  mv -f /etc/sudoers.d/.horadric-bot.new "$SUDOERS"
  if ! visudo -cq >/dev/null; then
    rm -f "$SUDOERS"
    die "sudo's whole configuration failed its check with the rule, so it was taken out again"
  fi
  did "wrote $SUDOERS: $NODE may run the four wrappers as $BOT, nothing else"
fi
rm -f "$SU_TMP"

# ------------------------------------------------------------- 6. browser
step "6. The browser"
# Playwright's Chromium is fetched as root into a folder owned by root. The
# AppArmor profile that lets its sandbox use user namespaces attaches to
# that path only, so the bot cannot put another program there.
chrome_path() {
  ls -d "$CHROMIUM"/chromium-*/chrome-linux*/chrome 2>/dev/null | sort -V | tail -n 1
}
BROWSER_CHANGED=0
playwright() {
  (umask 022; cd / && HOME=/root PLAYWRIGHT_BROWSERS_PATH="$CHROMIUM" npx -y playwright@latest "$@")
}
if [ -n "$(chrome_path)" ]; then
  ok "Chromium is at $(chrome_path)"
else
  install -d -m 755 -o root -g root /opt/horadric-bot "$CHROMIUM"
  playwright install --no-shell chromium >/dev/null 2>&1 || die "Playwright could not fetch Chromium"
  [ -n "$(chrome_path)" ] || die "Chromium is not where Playwright should have put it"
  BROWSER_CHANGED=1
  did "fetched Chromium to $(chrome_path)"
fi
if [ -n "$(find /opt/horadric-bot \( ! -user root -o ! -group root -o -perm /022 \) -print -quit)" ]; then
  chown -R root:root /opt/horadric-bot
  chmod -R go-w /opt/horadric-bot
  did "made /opt/horadric-bot root's alone"
fi

# Playwright knows which system libraries its Chromium needs. It is asked
# for the list only, and the packages go through the same guard as above.
# It also lists packages that are installed but have an update waiting;
# apt_add skips those, so nothing that is already there is upgraded.
DEPS_OUT="$(playwright install-deps --dry-run chromium 2>&1 || true)"
# It exits with an error when something is missing, so that says nothing.
# Newer Playwright prints one package a line, older ones an apt command.
DEPS="$(grep -E '^  [a-z0-9][a-z0-9+.-]*$' <<<"$DEPS_OUT" | tr -d ' ' | tr '\n' ' ' || true)"
if [ -z "$DEPS" ]; then
  DEPS="$(grep -o 'no-install-recommends [^"]*' <<<"$DEPS_OUT" | head -n 1 | sed 's/^no-install-recommends //' || true)"
fi
if [ -n "$DEPS" ]; then
  # shellcheck disable=SC2086
  apt_add $DEPS
else
  ok "Playwright names no missing library"
fi

if put "$HERE/apparmor/horadric-bot-chromium" /etc/apparmor.d/horadric-bot-chromium 644 root \
   || ! grep -q '^horadric-bot-chromium ' /sys/kernel/security/apparmor/profiles; then
  apparmor_parser -r /etc/apparmor.d/horadric-bot-chromium
  BROWSER_CHANGED=1
  did "loaded the AppArmor profile horadric-bot-chromium"
else
  ok "AppArmor profile is loaded"
fi

# --------------------------------------------------------------- 7. tty
step "7. No typing into another's terminal"
# TIOCSTI pushes keys into a terminal's input. A process the node starts
# must never be able to type into the node's own terminal with it.
if [ -e /proc/sys/dev/tty/legacy_tiocsti ]; then
  TF="$(mktemp)"
  printf '# Written by the Horadric bot setup.sh: no process may push keys into a terminal.\ndev.tty.legacy_tiocsti = 0\n' >"$TF"
  put "$TF" /etc/sysctl.d/60-horadric-bot.conf 644 root && did "wrote /etc/sysctl.d/60-horadric-bot.conf"
  rm -f "$TF"
  if [ "$(cat /proc/sys/dev/tty/legacy_tiocsti)" = 1 ]; then
    sysctl -q -w dev.tty.legacy_tiocsti=0
    did "turned TIOCSTI off"
  else
    ok "TIOCSTI is off"
  fi
else
  ok "this kernel has no dev.tty.legacy_tiocsti; see README.md"
fi

# ------------------------------------------------------------ 8. services
step "8. The browser and its view, as system services run as $BOT"
# The first version ran these as the bot's own user services, which the bot
# could edit: move the debug port off loopback, drop the sandbox. They are
# stopped and removed, and the bot's user manager with them.
OLD="$BOT_HOME/.config/systemd/user"
if ls "$OLD"/bot-*.service >/dev/null 2>&1 || ls "$OLD"/default.target.wants/bot-*.service >/dev/null 2>&1; then
  if [ -S "/run/user/$BOT_UID/bus" ]; then
    # shellcheck disable=SC2086
    as_bot env XDG_RUNTIME_DIR="/run/user/$BOT_UID" DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$BOT_UID/bus" \
      systemctl --user disable --now $UNITS >/dev/null 2>&1 || true
  fi
  rm -f "$OLD"/bot-*.service "$OLD"/default.target.wants/bot-*.service
  did "stopped and removed the old user services of $BOT"
fi
if [ -e "/var/lib/systemd/linger/$BOT" ]; then
  loginctl disable-linger "$BOT"
  did "linger off for $BOT: it runs nothing of its own between sessions"
else
  ok "linger is off for $BOT"
fi
for _ in $(seq 50); do
  pgrep -u "$BOT" -f 'systemd --user' >/dev/null || break
  sleep 0.2
done
# It also kept the build in the bot's cache, where the profile then
# attached. Without the profile that build cannot sandbox, so it goes.
if [ -d "$BOT_HOME/.cache/ms-playwright" ]; then
  rm -rf "$BOT_HOME/.cache/ms-playwright"
  did "removed the old build from $BOT_HOME/.cache/ms-playwright"
fi

VIEW="$BOT_HOME/.config/bot-view"
as_bot mkdir -p "$VIEW" "$BOT_HOME/.local/share/bot-browser" "$BOT_HOME/.cache" "$BOT_HOME/.local/share/pki"
chmod 700 "$VIEW" "$BOT_HOME/.local/share/bot-browser"
install -d -m 755 -o root -g root "$ETC"
VNC_CHANGED=0
if [ -s "$ETC/vnc-password" ]; then
  ok "VNC password exists"
else
  # VNC reads eight characters and no more. A new one is made rather than
  # the old one moved, since the bot could read the old one.
  (umask 077; head -c 64 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 8 >"$ETC/vnc-password")
  VNC_CHANGED=1
  did "made a VNC password (in $ETC/vnc-password, not shown)"
fi
chown root:root "$ETC/vnc-password"
chmod 600 "$ETC/vnc-password"
if [ -e "$VIEW/vnc-password" ]; then
  rm -f "$VIEW/vnc-password"
  did "removed the old VNC password the bot could read"
fi
if [ -s "$VIEW/Xauthority" ]; then
  ok "display cookie exists"
else
  as_bot bash -c "umask 077; echo \"add :99 . \$(mcookie)\" | xauth -q -f '$VIEW/Xauthority' source -" 2>/dev/null
  [ -s "$VIEW/Xauthority" ] || die "could not make the display cookie"
  did "made a display cookie"
fi

# The display was Xvfb with x11vnc beside it, which polled the screen and
# made the view crawl. Xtigervnc in bot-vnc is both now, so bot-xvfb goes.
# Stopping it stops the browser too; it starts again below on the new one.
if [ -f /etc/systemd/system/bot-xvfb.service ]; then
  systemctl disable -q --now bot-xvfb.service 2>/dev/null || true
  rm -f /etc/systemd/system/bot-xvfb.service
  systemctl daemon-reload
  did "removed bot-xvfb.service, the display is in bot-vnc now"
fi

CHANGED_UNITS=""
for u in $UNITS; do
  if put "$HERE/units/$u" "/etc/systemd/system/$u" 644 root; then
    CHANGED_UNITS="$CHANGED_UNITS $u"
  fi
done
if [ -n "$CHANGED_UNITS" ]; then
  systemctl daemon-reload
  did "installed units:$CHANGED_UNITS"
fi
[ "$BROWSER_CHANGED" = 1 ] && CHANGED_UNITS="$CHANGED_UNITS bot-browser.service"
[ "$VNC_CHANGED" = 1 ] && CHANGED_UNITS="$CHANGED_UNITS bot-vnc.service"
for u in $UNITS; do
  systemctl is-enabled -q "$u" 2>/dev/null || systemctl enable -q "$u"
  if ! systemctl is-active -q "$u"; then
    systemctl start "$u"
    did "started $u"
  elif [ "$u" = bot-browser.service ] && [[ " $CHANGED_UNITS " == *" $u "* ]]; then
    # A restart would close the human's tabs and whatever a session is
    # doing in them. Its new unit or build takes over at its next start.
    did "left $u running; its new unit or build takes over at its next start"
  elif [[ " $CHANGED_UNITS " == *" $u "* ]]; then
    systemctl restart "$u"
    did "restarted $u with its new unit"
  else
    ok "$u is running"
  fi
done

# ----------------------------------------------------------------- 9. git
step "9. Git identity"
if [ "$(as_bot git config --global --get user.name || true)" = "Horadric bot" ]; then
  ok "user.name is Horadric bot"
else
  as_bot git config --global user.name "Horadric bot"
  did "set user.name to Horadric bot (email and credentials are left unset)"
fi
# The node clones the mirrors and pushes bot/* branches with a token per
# GitHub owner, kept in its own home, which bot cannot enter. Only the
# helper answers: an empty helper first drops any inherited one, and
# useHttpPath gives it the path the owner is read from.
# horadric-bot-token writes the tokens.
as_node_git() { runuser -u "$NODE" -- env HOME="$NODE_HOME" git config --global "$@"; }
if [ "$(as_node_git --get-all credential.helper | tr '
' ' ' || true)" = " $CRED_HELPER " ]    && [ "$(as_node_git --get credential.useHttpPath || true)" = "true" ]; then
  ok "$NODE asks $CRED_HELPER for its GitHub tokens"
else
  as_node_git --unset-all credential.helper || true
  as_node_git --add credential.helper ""
  as_node_git --add credential.helper "$CRED_HELPER"
  as_node_git credential.useHttpPath true
  did "$NODE asks $CRED_HELPER for its GitHub tokens, one per owner in $TOKENS"
fi
runuser -u "$NODE" -- sh -c 'umask 077; mkdir -p "$(dirname "$1")"' sh "$TOKENS"
chmod 700 "$(dirname "$TOKENS")"
if [ -f "$TOKENS" ]; then
  chown "$NODE:$NODE" "$TOKENS"
  chmod 600 "$TOKENS"
fi
if [ -f "$NODE_HOME/.git-credentials" ]; then
  # The first version kept one token in git's store file. It is no longer
  # read; move it with horadric-bot-token and delete the file.
  chmod 600 "$NODE_HOME/.git-credentials"
  printf '  note  %s is no longer read: move its token with horadric-bot-token, then delete it
' "$NODE_HOME/.git-credentials"
fi

# ------------------------------------------------------- 10. node's folders
step "10. The folders the node and the bot share"
# The node reads the bot's projects and its home to report on tasks, and
# keeps copies of their remotes that the bot reads. Each side reads the
# other's folder through its group and writes only its own.
if [ "$(stat -c %a:%G "$BOT_HOME")" = "710:$NODE" ]; then
  ok "$BOT_HOME is 0710, entered by $NODE only"
else
  chgrp "$NODE" "$BOT_HOME"
  chmod 0710 "$BOT_HOME"
  did "$BOT_HOME set to 0710, group $NODE"
fi
shared_dir() { # path owner group
  install -d -o "$2" -g "$3" -m 2750 "$1"
  chown "$2:$3" "$1"
  chmod 2750 "$1"
  ok "$1 is $2's, read by $3"
}
shared_dir "$BOT_HOME/me" "$BOT" "$NODE"
shared_dir "$BOT_HOME/work" "$BOT" "$NODE"
install -d -o root -g root -m 0755 /srv/horadric-bot
shared_dir /srv/horadric-bot/mirror "$NODE" "$BOT"
# The bot reads the node's mirrors, which git refuses by default for a
# folder of another user's. The node never runs git in the bot's folders
# itself (git-as-bot does, as bot), so it trusts none: a repository the
# bot left there must never get git to run its config as botnode.
as_git() { # user git-args
  local u=$1
  shift
  runuser -u "$u" -- env HOME="$(getent passwd "$u" | cut -d: -f6)" git "$@"
}
if as_git "$BOT" config --global --get-all safe.directory 2>/dev/null | grep -qxF '*'; then
  ok "git trusts every folder for $BOT"
else
  as_git "$BOT" config --global --add safe.directory '*'
  did "git trusts every folder for $BOT"
fi
if as_git "$NODE" config --global --get-all safe.directory 2>/dev/null | grep -qxF '*'; then
  as_git "$NODE" config --global --unset-all safe.directory '^\*$'
  did "git no longer trusts every folder for $NODE"
else
  ok "git trusts no other user's folder for $NODE"
fi
# Claude Code runs no hook in a folder it was never told to trust and asks
# in the terminal, where nobody sits, so a task's session waits there in
# silence until the node gives up on it. The node trusts only its own
# user's folders; these are bot's, so they are trusted here, as bot. Trust
# is by exact path, not inherited by the folders below, so claude-as-bot
# trusts each project and worktree a session starts in.
TRUSTED="$(as_bot python3 -I -S - "$BOT_HOME/.claude.json" "$BOT_HOME/me" "$BOT_HOME/work" <<'PY'
import json, os, sys
path, dirs = sys.argv[1], sys.argv[2:]
try:
    with open(path, encoding="utf-8") as f:
        config = json.load(f)
except FileNotFoundError:
    config = {}
projects = config.setdefault("projects", {})
missing = [d for d in dirs if not projects.get(d, {}).get("hasTrustDialogAccepted")]
for d in missing:
    projects.setdefault(d, {})["hasTrustDialogAccepted"] = True
if missing:
    # Claude Code rewrites the file while it runs; a rename never leaves
    # it half written for a session starting meanwhile.
    tmp = path + ".horadric-new"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(config, f, indent=2)
    os.chmod(tmp, 0o600)
    os.replace(tmp, path)
print(" ".join(missing))
PY
)"
if [ -n "$TRUSTED" ]; then
  did "Claude Code trusts $TRUSTED for $BOT"
else
  ok "Claude Code trusts $BOT_HOME/me and $BOT_HOME/work for $BOT"
fi

# ------------------------------------------------------------ 11. cron, at
step "11. No jobs of the bot's own"
# A crontab or an at job of bot's would run outside every session's
# scope, with no task and no policy, for ever. Only users named in an
# allow file may have one: root, and whoever has a crontab already, so no
# job of the machine's own is cut off. The bot is never listed.
allow_file() { # file spool-dir
  local f users u
  users="root"
  if [ -d "$2" ]; then
    for u in $(ls "$2"); do
      [ "$u" = "$BOT" ] && die "$BOT has a job in $2; look at it and remove it by hand"
      id "$u" >/dev/null 2>&1 && users="$users $u"
    done
  fi
  if [ -f "$1" ]; then
    for u in $(grep -vE '^#|^$' "$1"); do
      [ "$u" = "$BOT" ] || users="$users $u"
    done
  fi
  f="$(mktemp)"
  {
    echo "# Written by the Horadric bot's setup.sh: only these users may have jobs."
    echo "# $BOT is left out, so nothing of its own outlives a session."
    tr ' ' '\n' <<<"$users" | sort -u
  } >"$f"
  if put "$f" "$1" 644 root; then
    did "wrote $1: $(grep -vE '^#' "$1" | tr '\n' ' ')"
  else
    ok "$1 leaves $BOT out"
  fi
  rm -f "$f"
}
allow_file /etc/cron.allow /var/spool/cron/crontabs
if command -v at >/dev/null; then
  # at's spool names jobs, not users: who has one is for the human to add.
  allow_file /etc/at.allow ""
else
  ok "at is not installed"
fi

# -------------------------------------------------------------- the proof
step "Checks"
check_slice() { # slice max high cpu-prefix tasks
  local m h c t
  m="$(systemctl show "$1" -p MemoryMax --value)"
  h="$(systemctl show "$1" -p MemoryHigh --value)"
  c="$(systemctl show "$1" -p CPUQuotaPerSecUSec --value)"
  t="$(systemctl show "$1" -p TasksMax --value)"
  if [ "$m" = "$2" ] && [ "$h" = "$3" ] && [[ "$c" == "$4"* ]] && [ "$t" = "$5" ]; then
    pass "limits of $1: memory $m, high $h, cpu $c, tasks $t"
  else
    fail "limits of $1 not in force: memory $m, high $h, cpu $c, tasks $t"
  fi
}
check_slice "user-$NODE_UID.slice" 2684354560 2415919104 1.5 768
check_slice "user-$BOT_UID.slice" 1073741824 939524096 1s 256
check_slice horadric-bot.slice 3221225472 2952790016 1s 512

# Every TCP port something else listens on, on loopback or on all
# addresses, must be shut to the bot and still open to everyone else.
reach() { # user port
  runuser -u "$1" -- timeout 3 bash -c "exec 3<>/dev/tcp/127.0.0.1/$2" 2>/dev/null
}
OTHERS="$(ss -Htln | awk '{print $4}' | grep -E '^(127\.0\.0\.1|0\.0\.0\.0|\*):' | sed 's/.*://' | sort -un \
  | awk '$1 != 53 && ($1 < 43100 || $1 > 43199)')"
for port in $OTHERS; do
  if reach "$BOT" "$port"; then
    fail "the bot reaches 127.0.0.1:$port"
  elif reach root "$port"; then
    pass "127.0.0.1:$port is shut to the bot and open to others"
  else
    fail "127.0.0.1:$port does not answer root either"
  fi
done

# Who gets into the bot's range. The node's ports and the spare range have
# no listener yet, so root holds one open on each while they are tried.
TEST_PORTS="43109 43199"
python3 - $TEST_PORTS <<'EOF' &
import select, socket, sys
socks = []
for p in sys.argv[1:]:
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        s.bind(("127.0.0.1", int(p)))
    except OSError:
        continue
    s.listen(16)
    socks.append(s)
while socks:
    ready, _, _ = select.select(socks, [], [], 30)
    if not ready:
        break
    for s in ready:
        s.accept()[0].close()
EOF
LISTENER=$!
sleep 1
#            port      root bot botnode viewer nobody
while read -r port want; do
  got=""
  for u in root "$BOT" "$NODE" "$VIEWER" nobody; do
    if reach "$u" "$port"; then got="${got}y"; else got="${got}n"; fi
  done
  if [ "$got" = "$want" ]; then
    pass "127.0.0.1:$port for root bot botnode $VIEWER nobody: $got"
  else
    fail "127.0.0.1:$port for root bot botnode $VIEWER nobody: $got, wanted $want"
  fi
done <<EOF
43109 yyynn
$PORT_DEBUG yynnn
$PORT_VNC yynyn
$PORT_NOVNC ynnyn
43199 yynnn
EOF
kill "$LISTENER" 2>/dev/null || true
wait "$LISTENER" 2>/dev/null || true

if as_bot getent hosts example.com >/dev/null; then pass "DNS works for the bot"; else fail "DNS fails for the bot"; fi
if as_bot curl -fsS -m 20 -o /dev/null https://example.com; then
  pass "the bot reaches the outside"
else
  fail "the bot does not reach the outside"
fi

# sudo prints a rule's two tags in either order, so they are put in order.
RULES="$(sudo -l -U "$NODE" | sed -n '/may run the following/,$p' | grep -vE 'may run the following|^$' \
  | awk '{ a = $2; b = $3; if (a > b) { t = a; a = b; b = t } print $1, a, b, $4 }' | sort)"
WANT="$(printf '%s\n' "(bot) NOPASSWD: SETENV: $WRAPPER" "(bot) NOPASSWD: NOSETENV: $WRAPPERS_DIR/git-as-bot" \
  "(bot) NOPASSWD: NOSETENV: $WRAPPERS_DIR/read-as-bot" "(bot) NOPASSWD: NOSETENV: $WRAPPERS_DIR/sensor-as-bot" \
  | sort)"
if [ "$RULES" = "$WANT" ]; then
  pass "$NODE may run claude-as-bot, git-as-bot, read-as-bot and sensor-as-bot as $BOT and nothing else"
else
  fail "the sudo rules of $NODE are: $(tr '\n' ';' <<<"$RULES")"
fi
if sudo -l -U "$BOT" | grep -q 'not allowed to run sudo'; then
  pass "$BOT may not use sudo"
else
  fail "$BOT has sudo rules"
fi
if v="$(runuser -u "$NODE" -- sudo -n -u "$BOT" "$WRAPPER" / --version 2>/dev/null)"; then
  pass "$NODE starts claude as $BOT: $v"
else
  fail "$NODE cannot start claude as $BOT"
fi
if runuser -u "$BOT" -- ls "$NODE_HOME" >/dev/null 2>&1; then
  fail "$BOT can read $NODE_HOME"
else
  pass "$BOT cannot read $NODE_HOME"
fi
# crontab fails either way, and pipefail would take that over grep's word.
CRON_SAYS="$(runuser -u "$BOT" -- crontab -l 2>&1 || true)"
if grep -q 'not allowed' <<<"$CRON_SAYS"; then
  pass "$BOT may not have a crontab"
else
  fail "$BOT may use crontab"
fi
# With linger off it has no user manager, so no unit of its own either.
if runuser -u "$BOT" -- env XDG_RUNTIME_DIR="/run/user/$BOT_UID" timeout 10 systemd-run --user --scope true >/dev/null 2>&1; then
  fail "$BOT can start units of its own with systemd-run --user"
else
  pass "$BOT cannot start units of its own"
fi
if [ -f "$TOKENS" ] && runuser -u "$BOT" -- cat "$TOKENS" >/dev/null 2>&1; then
  fail "$BOT can read the node's GitHub tokens"
else
  pass "$BOT cannot read the node's GitHub tokens"
fi
if runuser -u "$BOT" -- cat "$ETC/vnc-password" >/dev/null 2>&1; then
  fail "$BOT can read the VNC password"
else
  pass "$BOT cannot read the VNC password"
fi
WRITABLE=""
for p in /etc/systemd/system/bot-*.service /etc/systemd/system/horadric-bot.slice "$WRAPPER" "$SUDOERS" \
         "$WRAPPERS_DIR/git-as-bot" "$WRAPPERS_DIR/read-as-bot" "$WRAPPERS_DIR/sensor-as-bot" \
         /etc/apparmor.d/horadric-bot-chromium "$(chrome_path)"; do
  runuser -u "$BOT" -- test -w "$p" && WRITABLE="$WRITABLE $p"
done
if [ -z "$WRITABLE" ] && [ -z "$(ls "$OLD"/bot-*.service 2>/dev/null)" ]; then
  pass "the bot can change none of its units, its browser or its rule"
else
  fail "the bot can write:$WRITABLE $(ls "$OLD"/bot-*.service 2>/dev/null | tr '\n' ' ')"
fi
if [ ! -e /proc/sys/dev/tty/legacy_tiocsti ] || [ "$(cat /proc/sys/dev/tty/legacy_tiocsti)" = 0 ]; then
  pass "TIOCSTI is off"
else
  fail "TIOCSTI is on"
fi

version=""
for _ in $(seq 30); do
  version="$(as_bot curl -fsS -m 3 "http://127.0.0.1:$PORT_DEBUG/json/version" 2>/dev/null || true)"
  [ -n "$version" ] && break
  sleep 1
done
if [ -n "$version" ]; then
  pass "browser answers on 127.0.0.1:$PORT_DEBUG: $(jq -r .Browser <<<"$version" 2>/dev/null || echo '?')"
else
  fail "browser does not answer on 127.0.0.1:$PORT_DEBUG"
fi
CHROME_PID="$(pgrep -u "$BOT" -o -x chrome || true)"
if [ -n "$CHROME_PID" ]; then
  if tr '\0' ' ' <"/proc/$CHROME_PID/cmdline" | grep -q -- '--no-sandbox'; then
    fail "the browser runs without its sandbox"
  elif [ "$(readlink "/proc/$CHROME_PID/exe")" != "$(chrome_path)" ]; then
    fail "the browser runs from $(readlink "/proc/$CHROME_PID/exe"), not $(chrome_path)"
  elif grep -q '^horadric-bot-chromium' "/proc/$CHROME_PID/attr/current" \
       && pgrep -u "$BOT" -f -- '--type=renderer' >/dev/null; then
    pass "the browser runs sandboxed under the AppArmor profile, from $CHROMIUM"
  else
    fail "the browser is not under its AppArmor profile, or has no renderer"
  fi
else
  fail "no chrome process"
fi

LISTEN="$(ss -Htlne | grep -E "uid:$BOT_UID( |$)" | awk '{print $4}' | sort -u | tr '\n' ' ')"
BAD="$(tr ' ' '\n' <<<"$LISTEN" | grep -v '^$' | grep -vE '^127\.0\.0\.1:431[0-9][0-9]$' || true)"
if [ -z "$BAD" ] && grep -q ":$PORT_VNC " <<<"$LISTEN" && grep -q ":$PORT_NOVNC " <<<"$LISTEN" \
   && grep -q ":$PORT_DEBUG " <<<"$LISTEN"; then
  pass "the bot listens on loopback only, inside its range: $LISTEN"
else
  fail "the bot's listeners are wrong: $LISTEN"
fi
mem="$(systemctl show horadric-bot.slice -p MemoryCurrent --value)"
printf '  note  the browser and its view use %s MB of their 3072 MB\n' "$((mem / 1024 / 1024))"

# -------------------------------------------------------------- what is left
step "Left to do by hand"
cat <<EOF
  1. Log claude in:   sudo -u $BOT -i claude   (then /login)
  2. Watch the browser from your own machine, as $VIEWER:
       ssh -L $PORT_NOVNC:127.0.0.1:$PORT_NOVNC $VIEWER@<host>
       open http://localhost:$PORT_NOVNC/vnc.html?$VIEW_QUERY
       the password:  sudo cat $ETC/vnc-password
  3. Give the node a GitHub token per owner:   ssh -t <host> sudo horadric-bot-token
  4. Not done here: the Horadric node (as $NODE, on 43100 to 43109), Claude
     settings and hooks, the git email, any sign in.
EOF

if [ "$FAILED" = 1 ]; then
  printf '\nSome checks FAILED, see above.\n'
  exit 1
fi
printf '\nAll checks passed.\n'
