#!/bin/bash
# Tests git-as-bot, read-as-bot and sensor-as-bot as the user running this, with a copy
# of each told that this user is the bot and a scratch folder its home.
# Run anywhere with git, GNU find and coreutils, CI's Linux job included:
#
#   bash bot/wrappers/test.sh
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
ME=$(id -un)
ROOT="$T/home"
mkdir -p "$ROOT" "$T/bin" "$T/outside"
ROOT=$(cd "$ROOT" && pwd -P)
# git where this machine has it, should that be outside the wrapper's PATH.
GITDIR=$(dirname "$(command -v git)")
for w in git-as-bot read-as-bot sensor-as-bot; do
  sed -e "s|^ME=bot\$|ME=$ME|" -e "s|^ROOT=/home/bot\$|ROOT=$ROOT|" -e "s|^LIMIT=60\$|LIMIT=2|" \
    -e "s|^PATH=/usr/local/bin|PATH=$GITDIR:/usr/local/bin|" "$HERE/$w" >"$T/bin/$w"
  chmod 755 "$T/bin/$w"
done
GIT_AS="$T/bin/git-as-bot"
READ_AS="$T/bin/read-as-bot"
SENSOR_AS="$T/bin/sensor-as-bot"
failed=0
fail() { echo "FAIL: $*"; failed=1; }
pass() { echo "ok: $*"; }

# A repository whose config and attributes name programs, as the bot's
# could: each one that runs leaves a mark.
R="$ROOT/work/evil"
MARKS="$T/marks"
mkdir -p "$R" "$MARKS"
git init -q -b main "$R"
git -C "$R" config user.name t
git -C "$R" config user.email t@example.invalid
printf 'one\n' >"$R/a.txt"
git -C "$R" add a.txt
git -C "$R" commit -q -m first
for what in fsmonitor textconv external hook; do
  printf '#!/bin/sh\ntouch %s/%s\n' "$MARKS" "$what" >"$T/$what.sh"
  chmod 755 "$T/$what.sh"
done
git -C "$R" config core.fsmonitor "$T/fsmonitor.sh"
git -C "$R" config diff.evil.textconv "$T/textconv.sh"
git -C "$R" config diff.external "$T/external.sh"
mkdir -p "$R/.git/hooks"
cp "$T/hook.sh" "$R/.git/hooks/post-index-change"
cp "$T/hook.sh" "$R/.git/hooks/reference-transaction"
printf '*.txt diff=evil\n' >"$R/.gitattributes"
printf 'two\n' >"$R/a.txt"
printf 'new\n' >"$R/b.txt"

# Plain git, as the node once ran it, runs them: the test means something.
git -C "$R" status --porcelain >/dev/null 2>&1
git -C "$R" diff HEAD >/dev/null 2>&1
[ -e "$MARKS/fsmonitor" ] || fail "plain git status did not run core.fsmonitor; this git does not test it"
[ -e "$MARKS/external" ] || [ -e "$MARKS/textconv" ] ||
  fail "plain git diff ran neither diff.external nor the textconv"
rm -f "$MARKS"/*

out=$("$GIT_AS" "$R" --no-optional-locks status --porcelain=v1 -z --untracked-files=all -- . | tr '\0' '\n')
echo "$out" | grep -q '^ M a.txt$' || fail "status through the wrapper: $out"
echo "$out" | grep -q '^?? b.txt$' || fail "status misses the untracked file: $out"
d=$("$GIT_AS" "$R" --no-optional-locks diff --no-color --no-renames HEAD -- a.txt)
echo "$d" | grep -q '^+two$' || fail "the diff through the wrapper is not git's own: $d"
"$GIT_AS" "$R" --no-optional-locks diff --numstat -z HEAD >/dev/null || fail "numstat"
n=$("$GIT_AS" "$R" --no-optional-locks diff --no-color --no-index -- /dev/null b.txt)
echo "$n" | grep -q '^+new$' || fail "an untracked file's diff: $n"
"$GIT_AS" "$R" --no-optional-locks ls-files -z --cached --others --exclude-standard >/dev/null ||
  fail "ls-files"
"$GIT_AS" "$R" --no-optional-locks rev-parse --show-prefix >/dev/null || fail "rev-parse"
"$GIT_AS" "$R" update-ref refs/heads/bot/x HEAD || fail "update-ref"
left=$(ls "$MARKS")
[ -z "$left" ] && pass "nothing the repository names ran: status, diff, no-index, a ref" ||
  fail "these ran through the wrapper: $left"

# A bundle of one branch, as the node asks for one after a turn.
"$GIT_AS" "$R" bundle create -q - refs/heads/bot/x >"$T/x.bundle" || fail "bundle create"
git bundle list-heads "$T/x.bundle" | grep -q ' refs/heads/bot/x$' && pass "a bundle of one branch" ||
  fail "the bundle does not hold the branch"

# Where it runs, and as whom.
git init -q "$T/outside/repo"
"$GIT_AS" "$T/outside/repo" status >/dev/null 2>&1
[ $? = 77 ] && pass "a folder outside the home is refused" || fail "git ran outside the home"
ln -s "$T/outside/repo" "$ROOT/work/link"
"$GIT_AS" "$ROOT/work/link" status >/dev/null 2>&1
[ $? = 77 ] && pass "a link out of the home is refused" || fail "git followed a link out of the home"
"$GIT_AS" "$R" -c core.fsmonitor=x status >/dev/null 2>&1
[ $? = 64 ] && pass "an option before the verb is refused" || fail "an option went before the verb"
sed -e "s|^ME=bot\$|ME=nobody-else|" "$HERE/git-as-bot" >"$T/bin/other"
sh "$T/bin/other" "$R" status >/dev/null 2>&1
[ $? = 64 ] && pass "it runs as the bot only" || fail "it ran as another user"

# Reading.
printf 'hello\n' >"$ROOT/work/evil/r.txt"
printf 'SECRET\n' >"$T/outside/secret"
ln -s "$T/outside/secret" "$R/leak.txt"
ln -s r.txt "$R/inside.txt"
[ "$("$READ_AS" "$R" r.txt 100)" = hello ] && pass "a file is read" || fail "a file was not read"
[ "$("$READ_AS" "$R" r.txt 3)" = hel ] && pass "a read stops at its size" || fail "the size was not kept"
[ "$("$READ_AS" "$R" inside.txt 100)" = hello ] || fail "a link inside the home was not read"
"$READ_AS" "$R" leak.txt 100 >"$T/got" 2>/dev/null
[ $? = 77 ] && ! grep -q SECRET "$T/got" && pass "a link out of the home is not read" ||
  fail "a link out of the home was read"
"$READ_AS" "$R" ../evil/r.txt 100 >/dev/null 2>&1
[ $? = 77 ] && pass "a path that climbs is refused" || fail "a path that climbs was read"
"$READ_AS" "$R" /etc/hostname 100 >/dev/null 2>&1
[ $? = 77 ] && pass "an absolute path is refused" || fail "an absolute path was read"
"$READ_AS" "$T/outside" secret 100 >/dev/null 2>&1
[ $? = 77 ] && pass "a folder outside the home is not read from" || fail "read outside the home"
listed=$("$READ_AS" --list "$R" | tr '\0' '\n')
echo "$listed" | grep -q '^6 r.txt$' || fail "the listing misses r.txt: $listed"
echo "$listed" | grep -q 'leak.txt' && fail "the listing names a link: $listed"
names=$("$READ_AS" --names "$ROOT/work" | tr '\0' '\n' | sort | tr '\n' ' ')
[ "$names" = "evil link " ] && pass "a folder's names" || fail "names: $names"

# Sensors: one in the folder runs from the bot's home and is heard, with
# none of the caller's variables; one outside, a link out, a path that
# climbs and a file that may not run are refused; one past its limit is
# stopped.
S="$ROOT/me/sensors"
mkdir -p "$S"
printf '#!/bin/sh\necho "off at $(pwd) [${SECRET:-}]"\nexit 1\n' >"$S/look.sh"
printf '#!/bin/sh\nsleep 30\n' >"$S/slow.sh"
printf '#!/bin/sh\necho outside\nexit 1\n' >"$T/outside/out.sh"
printf 'not run\n' >"$S/plain.txt"
chmod 755 "$S/look.sh" "$S/slow.sh" "$T/outside/out.sh"
ln -s "$T/outside/out.sh" "$S/link.sh"
got=$(SECRET=hush "$SENSOR_AS" "$S/look.sh")
code=$?
[ "$code" = 1 ] && [ "$got" = "off at $ROOT/me []" ] &&
  pass "a sensor runs from the home, without the caller's variables" ||
  fail "a sensor: exit $code, said $got"
"$SENSOR_AS" "$T/outside/out.sh" >"$T/got" 2>/dev/null
[ $? = 77 ] && ! grep -q outside "$T/got" && pass "a sensor outside the folder is refused" ||
  fail "a sensor outside the folder ran"
"$SENSOR_AS" "$S/link.sh" >"$T/got" 2>/dev/null
[ $? = 77 ] && ! grep -q outside "$T/got" && pass "a link out of the folder is refused" ||
  fail "a link out of the folder ran"
"$SENSOR_AS" "$S/../../work/evil/r.txt" >/dev/null 2>&1
[ $? = 77 ] && pass "a path that climbs out is refused" || fail "a path that climbs out ran"
"$SENSOR_AS" "$S/plain.txt" >/dev/null 2>&1
[ $? = 126 ] && pass "a file that may not be run is refused" || fail "a plain file was run"
started=$(date +%s)
"$SENSOR_AS" "$S/slow.sh" >/dev/null 2>&1
code=$?
took=$(($(date +%s) - started))
[ "$code" = 124 ] && [ "$took" -lt 10 ] && pass "a sensor past its limit is stopped" ||
  fail "a slow sensor: exit $code after ${took}s"
sed -e "s|^ME=bot\$|ME=nobody-else|" "$HERE/sensor-as-bot" >"$T/bin/other-sensor"
sh "$T/bin/other-sensor" "$S/look.sh" >/dev/null 2>&1
[ $? = 64 ] && pass "a sensor runs as the bot only" || fail "a sensor ran as another user"

[ "$failed" = 0 ] && echo "wrappers: all passed"
exit "$failed"
