# The bot's machine

What an always-on Horadric needs on a Linux machine before the node is
installed: a user for the node, a user for its sessions fenced in from
the node and the rest of the box, Claude Code and a browser.
The plan is in [docs/plan/bot.md](../docs/plan/bot.md).

`setup.sh` does all of it on Ubuntu 24.04. Copy this folder to the
machine and run it as root:

```sh
scp -r bot <user>@<host>:/tmp/horadric-bot
ssh <user>@<host> sudo bash /tmp/horadric-bot/setup.sh
```

It is safe to run again: each step looks before it acts, and it ends
with checks that must all pass. It assumes the machine may be running
other things in production, so it never upgrades or removes a package
(it stops if apt would), never restarts a service it did not create, and
never touches a firewall table but its own.

## What it sets up

- **Two users.** `botnode` runs the Horadric node and its session hosts
  and holds what the node keeps: the relay keys, the ledger, the push keys
  and subscriptions, the audit. `bot` runs the Claude sessions and the
  browser. Both are system users with a home of mode 0700, a locked
  password and no group but their own, so what a session runs can never
  read the node's keys, reach its control socket or type into its hosts.
  Linger is on for `botnode` and off for `bot`: the bot runs nothing of
  its own between sessions.
- **The sudo rules.** `/etc/sudoers.d/horadric-bot`, from `sudoers/`:
  `botnode` may run four wrappers in `/usr/local/lib/horadric-bot/` as
  `bot`, and nothing else. All are owned by root. `git-as-bot` and
  `read-as-bot` (from `wrappers/`, tested by `wrappers/test.sh`) are how
  the node runs git in the bot's folders and reads its files.
  `sensor-as-bot` runs one of the bot's sensors, a check it wrote under
  `/home/bot/me/sensors/`, as `bot`, for at most 60 seconds, refusing
  any path outside that folder or a link that leads out of it.
  `claude-as-bot` starts the bot's Claude Code. The node starts a
  session with

  ```sh
  sudo -n -u bot [VAR=value ...] /usr/local/lib/horadric-bot/claude-as-bot DIR [claude args]
  ```

  `DIR` is where the session works and must be a folder `bot` can enter.
  The wrapper sets `HOME` and `PATH`, and marks `DIR` trusted in
  `~bot/.claude.json` when it is under `/home/bot`, since Claude Code
  trusts exact paths only and its dialog, unanswered, exits the session.
  Other variables are passed as
  `VAR=value` before the command. sudo keeps `botnode` as its real user,
  so the node stops a session by signalling that sudo, which hands the
  signal on. The session stays in the node's cgroup. Anything on a
  session's command line can be read by every local user, so no secret
  goes there.
- **Limits.** The sessions start through sudo, which opens no login, so
  they count against `botnode`'s slice: 2.5 GB of memory (pressure from
  2.25 GB), one and a half CPU, 768 tasks. The browser and its view sit in
  `horadric-bot.slice`: 3 GB (pressure from 2.75 GB), one CPU, 512 tasks.
  Together 5.5 GB of a 7.9 GB machine without swap, which leaves room for
  production, the kernel and the page cache. At 2 GB a logged in browser
  with Gmail and a few more tabs sat at its cap and the view froze; see
  its pressure with
  `cat /sys/fs/cgroup/horadric.slice/horadric-bot.slice/memory.pressure`
  (a `some` above 10 means it is waiting on memory). `bot`'s
  own user slice gets 1 GB, though nothing should run there.
- **The wall.** `horadric-bot-wall.service` loads the nftables table
  `inet horadric_bot` from `/etc/horadric-bot/wall.nft` (and the viewer's
  name from `wall-viewer.nft` beside it). See the ports below. From `bot`,
  a packet to loopback or to any address of the machine is refused unless
  it goes to a port of the range it is let into, or to DNS, so the bot
  cannot call the admin or control port of another service on the box.
  It may reach TCP 80 and 443 at the machine's public (non loopback)
  addresses, which serve the world anyway, so it can open public sites
  hosted on the same box by name; loopback 80 and 443 stay shut.
  Stopping the unit deletes that one table. It is not `nftables.service`
  and must never be replaced by it.
- **Tools.** git, curl, tmux, jq, unzip, TigerVNC's X server, noVNC and fonts.
  The system Node is used as it is and never changed.
- **Claude Code**, from the native installer, in the bot's home. Not
  logged in.
- **A browser.** Playwright's Chromium, fetched as root into
  `/opt/horadric-bot/chromium`, with its sandbox on. The AppArmor profile
  in `apparmor/` is what lets the sandbox use user namespaces, and it
  attaches to that folder only: on a path the bot could write it would
  give user namespaces to any program the bot put there. Never start it
  with the sandbox off. The bot's Playwright MCP attaches to it over CDP
  and needs no browser of its own.
- **Three system services** from `units/`, owned by root and run as `bot`,
  so the bot cannot change the debug address or a flag: `bot-vnc`
  (Xtigervnc, an X server with VNC built in: display `:99`, 1280 by 800,
  VNC on 43120), `bot-browser` (profile in
  `/home/bot/.local/share/bot-browser`) and `bot-novnc`. Each
  has `NoNewPrivileges`, `ProtectSystem=strict`, `ProtectHome=read-only`
  (the browser may write its profile, `~/.cache` and its NSS database),
  `PrivateTmp`, and the kernel module, log and cgroup protections. The
  display is reached by its abstract socket, since each has its own /tmp.
  `bot-browser` restarts always, also after a clean exit (its last window
  closed, or `Browser.close` over CDP). `setup.sh` never restarts a running
  browser: a new unit or build waits for its next start, so the human's
  tabs stay open. The Playwright MCP is given `--cdp-endpoint`, so with
  the browser down it fails; it never launches a Chromium of its own.
- **The VNC password** is root's, in `/etc/horadric-bot/vnc-password`
  (0600). The vnc unit writes it as root, in TigerVNC's form
  (`vncpasswd -f`), into its private /tmp, whose folder only root may
  enter, so the server reads it and the bot cannot.
- **No jobs of the bot's own.** `/etc/cron.allow` (and `/etc/at.allow`
  when `at` is installed) names root and every user who already had a
  crontab, never `bot`, so a session cannot leave a job that runs
  outside its scope. With linger off, `bot` has no user manager either,
  so `systemd-run --user` fails for it.
- **TIOCSTI off.** `/etc/sysctl.d/60-horadric-bot.conf` keeps
  `dev.tty.legacy_tiocsti` at 0, so no process can push keys into a
  terminal. Kernels without that key (before 6.2) allow TIOCSTI; the
  script then only says so.
- **Git** `user.name` is "Horadric bot". No email, no credential.
- **The folders the node and the bot share.** `/home/bot` is 0710 with
  group `botnode`, so the node can enter it and nobody else. `~bot/me`
  (the bot's home for tasks) and `~bot/work` (its projects) are the
  bot's, read by `botnode`; `/srv/horadric-bot/mirror` (the node's copies
  of their remotes) is the node's, read by `bot`. All are 2750. Git
  trusts every folder for `bot`, which reads the node's mirrors, and
  none of another user's for `botnode`, which runs git in the bot's
  folders only through `git-as-bot`.

A machine set up by the first version of this script (the four services
as the bot's own user units, the build in the bot's cache, the password
in its home) is moved to this one: the user units are stopped and
deleted, the old build is removed, and a new VNC password is made.

## The ports

Everything on the bot's side listens on 127.0.0.1, in 43100 to 43199.
On loopback and on this machine's own addresses, a new connection into
that range gets through only as below. Every other local user is
refused the whole range: the debug port is full control of a logged in
browser and has no password.

| Port          | What                                   | Who may connect            |
|---------------|----------------------------------------|----------------------------|
| 43100 to 43109| the node's hook and serving ports      | root, `bot`, `botnode`     |
| 43110 to 43119| the browser's debug port (CDP), 43110  | root, `bot`                |
| 43120         | the VNC server (Xtigervnc)             | root, `bot` (noVNC), viewer|
| 43121 to 43129| noVNC, the view in a web page, 43121   | root, viewer               |
| 43130 to 43199| spare, the bot's own                   | root, `bot`                |

The viewer is the admin user you ssh in as. `setup.sh` takes it from
`sudo` (`SUDO_USER`), or from `HORADRIC_BOT_VIEWER=<user>`, and keeps it.
Nothing listens on a public address and no firewall port is opened.

To prove the wall by hand, give each port a listener (43109 and 43199
have none, so hold one open as root first) and try it as each user. A
connection that opens prints `open`:

```sh
sudo python3 -c 'import socket,time;l=[socket.create_server(("127.0.0.1",p)) for p in (43109,43199)];time.sleep(60)' &
for p in 43109 43110 43120 43121 43199; do
  for u in root bot botnode <viewer> nobody; do
    sudo -u $u timeout 3 bash -c "exec 3<>/dev/tcp/127.0.0.1/$p" 2>/dev/null && r=open || r=shut
    echo "$p $u $r"
  done
done
```

What must come out: 43109 open to root, bot, botnode; 43110 to root and
bot; 43120 to root, bot and the viewer; 43121 to root and the viewer;
43199 to root and bot. All else shut. And the bot is shut out of every
other service on the box, for example:

```sh
sudo -u bot curl -sS -m 3 http://127.0.0.1:2019/   # refused
sudo -u bot getent hosts example.com               # works
```

`setup.sh` runs the same tests at its end.

## Watching the browser

From your own machine, as the viewer, with a tunnel:

```sh
ssh -L 43121:127.0.0.1:43121 <viewer>@<host>
```

Then open this, which connects at once with settings for a slow link
(Tight with JPEG at quality 6, light compression, scaled to the window,
a dot for the cursor, reconnect after a drop):

```
http://localhost:43121/vnc.html?autoconnect=1&resize=scale&quality=6&compression=2&show_dot=1&reconnect=1
```

If text looks blurry, raise `quality` (9 is near lossless); if it lags on
a thin line, lower it. The password was made at install and is never
printed. Read it with:

```sh
ssh <viewer>@<host> sudo cat /etc/horadric-bot/vnc-password
```

If 43121 is taken on your machine, put another number first:
`ssh -L 6080:127.0.0.1:43121 ...` and open port 6080.

A machine set up before the view moved to TigerVNC (Xvfb in `bot-xvfb`,
x11vnc in `bot-vnc`) is moved over by running `setup.sh` again: `bot-xvfb`
is removed and the browser starts once on the new display, with its
profile and logins as they were. The password stays the same.

## GitHub token

The node clones its mirrors and pushes the bot's `bot/*` branches with
one GitHub token per owner (an account or an organisation). They are in
`/home/botnode/.config/horadric-bot/tokens` (0600, botnode's, out of the
bot's reach), one line per owner:

```
<owner> <token>
```

botnode's git asks only `git-credential-horadric-bot` for them (setup.sh
installs it and sets `credential.useHttpPath`), which hands each
repository the token of the owner in its path. git's store helper cannot
do this, as it matches the whole path. Give the node a token from your
own terminal, never through a chat:

```sh
ssh -t <user>@<host> sudo horadric-bot-token
```

It asks for the owner and the token, without showing the token, saves it
in place of that owner's earlier one, and offers to test it on a
repository of that owner (Enter skips). Run it again to replace a token.

To add an owner, make a token for it and run the above, then let the
node register its projects:

```sh
cd /tmp && sudo -u botnode env XDG_RUNTIME_DIR=/run/user/$(id -u botnode)   HORADRIC_PORT=43100 horadric node bot owners add <owner>
```

Make each token fine grained, with that owner as its resource owner, for
the repositories the bot works on, with **Contents: read and write** and,
if the bot should open pull requests, **Pull requests: read and write**.
An organisation may need an owner to approve the token (its settings,
Personal access tokens, Pending requests). Protect the default branch of
each of those repositories, so the token can push `bot/*` branches but
never the branch everyone builds on.

## Looking after it

```sh
# the browser and its view
systemctl status 'bot-*'
# what they use of their limits, and the node with its sessions
systemctl status horadric-bot.slice user-$(id -u botnode).slice
# the wall
sudo nft list table inet horadric_bot
# what botnode may run
sudo -l -U botnode
```

## Updates

The node updates itself: it reads the signed `latest.json` at its start
and every six hours, takes a release whose manifest signs its Linux
archive, and restarts once no session or task is mid work. A build that
does not come up is put back by itself. Details in
[docs/plan/bot.md](../docs/plan/bot.md), "Keeping itself up to date".
It replaces the binary its unit runs, so that binary must be in a
folder `botnode` can write (`~botnode/.local/bin`, where `install.sh`
puts it). A node at 0.48.1 or older has no updater: install it once
more as `botnode` and it keeps itself current from then on.

```sh
# where it stands, and turning it off or on
cd /tmp && sudo -u botnode env XDG_RUNTIME_DIR=/run/user/$(id -u botnode) HORADRIC_PORT=43100 horadric node update
cd /tmp && sudo -u botnode env XDG_RUNTIME_DIR=/run/user/$(id -u botnode) HORADRIC_PORT=43100 horadric node update off
# what it did
sudo journalctl _UID=$(id -u botnode) | grep 'update'
```

## Left by hand

- Log `claude` in: `sudo -u bot -i claude`, then `/login`.
- The Horadric node (as `botnode`, on 43100 to 43109), Claude's settings
  and hooks and the git email come later and are not part of
  this script. `home/` and
  `policy/` in this folder are theirs.
