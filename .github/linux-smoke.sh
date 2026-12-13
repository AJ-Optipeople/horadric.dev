#!/bin/bash
# A Linux node run for real: `horadric node` with a shell in place of the
# agent, a fake session posted to its port, a shell session started
# through `horadric new`, both read over `horadric node --stdio`. Then the
# node is killed and started again, to see the session's host outlive it
# and the new node attach to it. Logs are left in $OUT.
set -u
BIN="${BIN:-target/debug/horadric}"
OUT="${OUT:-$PWD/linux-smoke}"
PORT=43118
export HORADRIC_DEV=1
export HORADRIC_AGENT=/bin/bash
rm -rf "$OUT" "$HOME/.local/state/Horadric-dev"
mkdir -p "$OUT"
failed=0
fail() { echo "FAIL: $*"; failed=1; }

up() {
  for _ in $(seq 1 100); do
    if (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null; then return 0; fi
    sleep 0.2
  done
  return 1
}

start_node() {
  "$BIN" node >"$OUT/node-$1.log" 2>&1 &
  NODE=$!
  up || fail "the node did not listen on $PORT ($1)"
}

stop_all() {
  kill "$NODE" 2>/dev/null
  pkill -f "$BIN host" 2>/dev/null
}
trap stop_all EXIT

post() { # id event cwd [extra json]
  curl -s -m 3 -o /dev/null -X POST "http://127.0.0.1:$PORT/horadric/hook" \
    -H "X-Horadric-Session: $1" -H 'Content-Type: application/json' \
    -d "{\"session_id\":\"\",\"hook_event_name\":\"$2\",\"cwd\":\"$3\",\"name\":\"$1\"$4}"
}

start_node first
post fake HoradricRegister /tmp ''
post fake UserPromptSubmit /tmp ',"prompt":"fix the build"'
"$BIN" new --name shell --cwd "$PWD" -- --norc --noprofile -i \
  >"$OUT/new.log" 2>&1 || fail "horadric new: $(cat "$OUT/new.log")"

python3 .github/linux-smoke.py "$BIN" first >"$OUT/stdio-first.log" 2>&1 ||
  fail "over --stdio: $(tail -5 "$OUT/stdio-first.log")"

kill "$NODE"
wait "$NODE" 2>/dev/null
pgrep -f "$BIN host" >/dev/null || fail "the session's host did not outlive the node"
start_node again
# The fake session posts again; a node keeps no state across a restart.
post fake HoradricRegister /tmp ''
python3 .github/linux-smoke.py "$BIN" again >"$OUT/stdio-again.log" 2>&1 ||
  fail "over --stdio after a restart: $(tail -5 "$OUT/stdio-again.log")"

# The bot: a node told to be one takes a task, and the same press sent
# twice is one task with one session. The task is sent as a controller
# sends it, by `horadric node bot task` over the viewers' socket, and
# works in a repository in the home folder, which the node offers.
kill "$NODE"
wait "$NODE" 2>/dev/null
STATE="$HOME/.local/state/Horadric-dev"
REPO="$HOME/horadric-bot-smoke"
rm -rf "$REPO" "$REPO".bot-*
git init -q -b main "$REPO" &&
  git -C "$REPO" -c user.name=Smoke -c user.email=smoke@example.invalid \
    commit -q --allow-empty -m first || fail "could not make a repository for the bot"
"$BIN" node bot on --home "$OUT/me" >"$OUT/bot-on.log" 2>&1 ||
  fail "node bot on: $(cat "$OUT/bot-on.log")"
start_node bot
hosts_before=$(pgrep -f "$BIN host" | wc -l)
for n in 1 2; do
  "$BIN" node bot task --project "$REPO" --intent smoke-1 Fix the build \
    >"$OUT/task-$n.log" 2>&1 || fail "node bot task ($n): $(cat "$OUT/task-$n.log")"
  [ "$(grep -c '"t":"tasked"' "$OUT/task-$n.log")" = 1 ] ||
    fail "task $n was not answered tasked once: $(cat "$OUT/task-$n.log")"
  grep -q '"branch":"bot/fix-the-build"' "$OUT/task-$n.log" ||
    fail "task $n is not on bot/fix-the-build: $(cat "$OUT/task-$n.log")"
done
for _ in $(seq 1 150); do
  grep -q '"state": "working"' "$STATE/bot.json" 2>/dev/null && break
  sleep 0.2
done
cp "$STATE/bot.json" "$STATE/bot-audit.jsonl" "$OUT/" 2>/dev/null
grep -q '"state": "working"' "$STATE/bot.json" ||
  fail "the task did not get a session: $(cat "$STATE/bot.json")"
[ "$(grep -c '"intent"' "$STATE/bot.json")" = 1 ] ||
  fail "one intent became more than one task: $(cat "$STATE/bot.json")"
[ "$(grep -c '"outcome":"taken"' "$STATE/bot-audit.jsonl")" = 1 ] ||
  fail "the task was not taken exactly once: $(cat "$STATE/bot-audit.jsonl")"
hosts_after=$(pgrep -f "$BIN host" | wc -l)
[ "$hosts_after" = "$((hosts_before + 1))" ] ||
  fail "the task has $((hosts_after - hosts_before)) sessions, not one"
[ -d "$REPO.bot-fix-the-build" ] || fail "the task has no worktree"
[ "$(git -C "$REPO.bot-fix-the-build" branch --show-current)" = bot/fix-the-build ] ||
  fail "the task's worktree is not on its branch"
# A bot's port holds every request to a token. A hook for the task's
# session without the token the node gave that session is refused, and
# so is one with another session's; with its own it is taken.
SESSION=$(sed -n 's/.*"session": "\([^"]*\)".*/\1/p' "$STATE/bot.json" | head -1)
[ -n "$SESSION" ] || fail "the task's session is not in the ledger"
status() { # path headers... (prints the HTTP status)
  local path=$1
  shift
  curl -s -m 3 -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$PORT$path" \
    -H 'Content-Type: application/json' "$@" \
    -d '{"session_id":"c","hook_event_name":"Stop","cwd":"/tmp"}'
}
token_of() { # message
  printf '%s' "$1" | openssl dgst -sha256 -mac HMAC -macopt "hexkey:$(cat "$STATE/hook-secret")" |
    awk '{print $NF}'
}
[ "$(stat -c %a "$STATE/hook-secret")" = 600 ] || fail "the hook secret is readable by others"
got=$(status /horadric/hook -H "X-Horadric-Session: $SESSION")
[ "$got" = 403 ] || fail "a hook without its token was answered $got, not 403"
got=$(status /horadric/hook -H "X-Horadric-Session: $SESSION" \
  -H "X-Horadric-Token: $(token_of "session:other-1")")
[ "$got" = 403 ] || fail "a hook with another session's token was answered $got, not 403"
got=$(status /horadric/hook -H "X-Horadric-Session: $SESSION" \
  -H "X-Horadric-Token: $(token_of "session:$SESSION")")
[ "$got" = 200 ] || fail "a hook with its own token was answered $got, not 200"
# A new session asked for without the node's token is refused, and the
# node's own `horadric new`, which reads it, is taken.
got=$(status /horadric/new -H 'X-Horadric-Command: new' -H "X-Horadric-State: $STATE")
[ "$got" = 403 ] || fail "a new session without the node's token was answered $got, not 403"
"$BIN" new --name own --cwd "$PWD" -- --norc --noprofile -i >"$OUT/new-bot.log" 2>&1 ||
  fail "the node's own horadric new was refused: $(cat "$OUT/new-bot.log")"
# A task that names a folder the node does not offer is refused.
"$BIN" node bot task --project /etc --intent smoke-2 Read the passwords \
  >"$OUT/task-etc.log" 2>&1 && fail "a task in /etc was taken"
grep -q "not one this node offers" "$OUT/task-etc.log" ||
  fail "a task in /etc was not refused as it should: $(cat "$OUT/task-etc.log")"

# Cowork: a task from a branch of the remote starts there, and a push
# refused because the human pushed to the task's branch meanwhile leaves
# the task done and behind, with the human's commit kept on the remote.
GH_REMOTE="$OUT/remote.git"
HUMAN="$OUT/human"
as_human() { git -C "$HUMAN" -c user.name=Human -c user.email=human@example.invalid "$@"; }
git init -q --bare "$GH_REMOTE"
git -C "$REPO" remote add origin "$GH_REMOTE"
git -C "$REPO" push -q origin main
git clone -q "$GH_REMOTE" "$HUMAN"
as_human checkout -q -b feature/export
echo csv >"$HUMAN/export.txt"
as_human add export.txt
as_human commit -q -m csv
as_human push -q origin feature/export
FEATURE=$(as_human rev-parse HEAD)
"$BIN" node bot task --project "$REPO" --intent smoke-4 --base feature/export \
  --context "Goal: export to CSV" Finish the export >"$OUT/task-base.log" 2>&1 ||
  fail "a task from a base: $(cat "$OUT/task-base.log")"
TREE="$REPO.bot-finish-the-export"
for _ in $(seq 1 150); do [ -d "$TREE" ] && break; sleep 0.2; done
[ "$(git -C "$TREE" rev-parse HEAD 2>/dev/null)" = "$FEATURE" ] ||
  fail "the task from a base did not start at its head"
task_field() { # intent field
  python3 -c 'import json,sys
for t in json.load(open(sys.argv[1]))["tasks"]:
    if t["intent"] == sys.argv[2]: print(t.get(sys.argv[3], ""))' "$STATE/bot.json" "$1" "$2"
}
for _ in $(seq 1 150); do [ "$(task_field smoke-4 state)" = working ] && break; sleep 0.2; done
COWORK=$(task_field smoke-4 session)
[ -n "$COWORK" ] || fail "the task from a base has no session: $(cat "$STATE/bot.json")"
as_human checkout -q -b bot/finish-the-export
echo human >"$HUMAN/human.txt"
as_human add human.txt
as_human commit -q -m human
as_human push -q origin bot/finish-the-export
THEIRS=$(as_human rev-parse HEAD)
echo pdf >"$TREE/pdf.txt"
git -C "$TREE" add pdf.txt
git -C "$TREE" -c user.name=Bot -c user.email=bot@example.invalid commit -q -m pdf
curl -s -m 3 -o /dev/null -X POST "http://127.0.0.1:$PORT/horadric/hook" \
  -H "X-Horadric-Session: $COWORK" -H "X-Horadric-Token: $(token_of "session:$COWORK")" \
  -H 'Content-Type: application/json' \
  -d "{\"session_id\":\"c\",\"hook_event_name\":\"Stop\",\"cwd\":\"$TREE\"}"
for _ in $(seq 1 150); do [ "$(task_field smoke-4 state)" = done ] && break; sleep 0.2; done
cp "$STATE/bot.json" "$OUT/bot-cowork.json" 2>/dev/null
[ "$(task_field smoke-4 behind)" = True ] ||
  fail "a push the human got ahead of did not leave the task behind: $(cat "$STATE/bot.json")"
[ "$(git --git-dir "$GH_REMOTE" rev-parse refs/heads/bot/finish-the-export)" = "$THEIRS" ] ||
  fail "the human's commit is not what the remote's branch holds"
grep -q '"outcome":"behind"' "$STATE/bot-audit.jsonl" || fail "the audit does not say behind"

# A task's session asks its node for a follow on task by itself, with the
# token the node gave it, and nothing else may: not without that token,
# and not a session of no task.
request() { # session words... (as that session runs it)
  HORADRIC_SESSION=$1 HORADRIC_HOOK_TOKEN=$(token_of "session:$1") HORADRIC_OWNER_PORT=$PORT \
    "$BIN" bot request "${@:2}"
}
got=$(curl -s -m 3 -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/horadric/bot/request" \
  -H 'X-Horadric-Command: bot-request' -H "X-Horadric-Session: $SESSION" \
  -H 'Content-Type: application/json' -d '{"kind":"task","prompt":"Tidy up"}')
[ "$got" = 403 ] || fail "a request without its session's token was answered $got, not 403"
request other-1 task Tidy up >"$OUT/request-other.log" 2>&1 &&
  fail "a session of no task queued a task: $(cat "$OUT/request-other.log")"
request "$SESSION" task Tidy the notes >"$OUT/request-task.log" 2>&1 ||
  fail "a task's session could not queue a task: $(cat "$OUT/request-task.log")"
grep -q '"by": "bot:smoke-1"' "$STATE/bot.json" ||
  fail "the queued task is not by the task that asked: $(cat "$STATE/bot.json")"
grep -q '"outcome":"requested task"' "$STATE/bot-audit.jsonl" || fail "the audit does not say requested task"
grep -q '"outcome":"request refused"' "$STATE/bot-audit.jsonl" || fail "the audit does not say request refused"

# The clock: a schedule made from the node's terminal runs once now as a
# task of its own and never twice at once, and a task's session schedules
# work by itself within the bot's limits and may turn one off.
"$BIN" node bot schedule add --name Check --every hours --hours 3 --tz Europe/Copenhagen   Check the notes >"$OUT/schedule-add.log" 2>&1 || fail "node bot schedule add: $(cat "$OUT/schedule-add.log")"
SCHED=$(awk -F'	' '$3 == "Check" {print $1}' "$OUT/schedule-add.log")
[ -n "$SCHED" ] || fail "the schedule is not listed: $(cat "$OUT/schedule-add.log")"
grep -q "	on	Check	every 3 hours	Europe/Copenhagen	next " "$OUT/schedule-add.log" ||
  fail "the schedule is not listed as made: $(cat "$OUT/schedule-add.log")"
"$BIN" node bot schedule run "$SCHED" >"$OUT/schedule-run.log" 2>&1 ||
  fail "node bot schedule run: $(cat "$OUT/schedule-run.log")"
grep -q "\"by\": \"schedule:$SCHED\"" "$STATE/bot.json" ||
  fail "the run is no task by its schedule: $(cat "$STATE/bot.json")"
"$BIN" node bot schedule run "$SCHED" >"$OUT/schedule-again.log" 2>&1 &&
  fail "a schedule ran twice at once"
grep -q "still at work" "$OUT/schedule-again.log" ||
  fail "a second run was not refused as it should: $(cat "$OUT/schedule-again.log")"
grep -q '"outcome":"schedule run"' "$STATE/bot-audit.jsonl" || fail "the audit does not say schedule run"
request "$SESSION" schedule --name Hourly --every hours --hours 1 Look around   >"$OUT/request-hourly.log" 2>&1 && fail "the bot scheduled work every hour"
request "$SESSION" schedule --name Brief --every weekdays --at 07:30 Write the brief   >"$OUT/request-schedule.log" 2>&1 || fail "a task's session could not schedule: $(cat "$OUT/request-schedule.log")"
BRIEF=$("$BIN" node bot schedule list | awk -F'	' '$3 == "Brief" {print $1}')
[ -n "$BRIEF" ] || fail "the bot's schedule is not listed: $("$BIN" node bot schedule list)"
request "$SESSION" schedule off "$BRIEF" >"$OUT/request-schedule-off.log" 2>&1 ||
  fail "a task's session could not turn a schedule off: $(cat "$OUT/request-schedule-off.log")"
"$BIN" node bot schedule list | grep -q "^$BRIEF	off	Brief	on weekdays at 07:30	" ||
  fail "the bot's schedule is not off: $("$BIN" node bot schedule list)"
"$BIN" node bot schedule remove "$SCHED" >"$OUT/schedule-remove.log" 2>&1 ||
  fail "node bot schedule remove: $(cat "$OUT/schedule-remove.log")"
"$BIN" node bot schedule list | grep -q "	Check	" && fail "a removed schedule is still listed"

# Sensors: a task's session adds a check of its own, which the node runs
# with no model. One that exits 1 starts one task by the sensor, with what
# it printed; run again inside its cooldown it starts none.
SENSORS="$OUT/me/sensors"
mkdir -p "$SENSORS"
printf '#!/bin/sh\necho "the smoke is off"\nexit 1\n' >"$SENSORS/smoke.sh"
chmod 755 "$SENSORS/smoke.sh"
request "$SESSION" sensor add --name Smoke --every 5 --cooldown 60 "$SENSORS/smoke.sh" \
  Look at the smoke >"$OUT/request-sensor.log" 2>&1 ||
  fail "a task's session could not add a sensor: $(cat "$OUT/request-sensor.log")"
request "$SESSION" sensor add --name Out --every 5 /bin/true Go >"$OUT/request-sensor-out.log" 2>&1 &&
  fail "a sensor outside the sensors folder was added"
SENSOR=$("$BIN" node bot sensor list | awk -F'	' '$3 == "Smoke" {print $1}')
[ -n "$SENSOR" ] || fail "the sensor is not listed: $("$BIN" node bot sensor list 2>&1)"
sensor_run() { # id log: once now, waiting while the clock runs it itself
  for _ in $(seq 1 90); do
    "$BIN" node bot sensor run "$1" >"$2" 2>&1 && return 0
    grep -q "running now" "$2" || return 1
    sleep 1
  done
  return 1
}
by_sensor() { grep -c "\"by\": \"sensor:$SENSOR\"" "$STATE/bot.json"; }
sensor_run "$SENSOR" "$OUT/sensor-run.log" || fail "node bot sensor run: $(cat "$OUT/sensor-run.log")"
grep -q "	Smoke	.*last fired at " "$OUT/sensor-run.log" ||
  fail "the sensor's run is not listed as fired: $(cat "$OUT/sensor-run.log")"
[ "$(by_sensor)" = 1 ] || fail "the sensor did not start one task: $(cat "$STATE/bot.json")"
grep -q "the smoke is off" "$STATE/bot.json" || fail "the sensor's task was not given what it printed"
sensor_run "$SENSOR" "$OUT/sensor-again.log" || fail "node bot sensor run again: $(cat "$OUT/sensor-again.log")"
[ "$(by_sensor)" = 1 ] || fail "a second fire inside the cooldown started a task: $(cat "$STATE/bot.json")"
grep -q '"outcome":"sensor fired"' "$STATE/bot-audit.jsonl" || fail "the audit does not say sensor fired"
grep -q '"outcome":"sensor skipped"' "$STATE/bot-audit.jsonl" || fail "the audit does not say sensor skipped"
request "$SESSION" sensor off "$SENSOR" >"$OUT/request-sensor-off.log" 2>&1 ||
  fail "a task's session could not switch a sensor off: $(cat "$OUT/request-sensor-off.log")"
"$BIN" node bot sensor list | grep -q "^$SENSOR	off	Smoke	" ||
  fail "the sensor is not off: $("$BIN" node bot sensor list)"
"$BIN" node bot sensor remove "$SENSOR" >"$OUT/sensor-remove.log" 2>&1 ||
  fail "node bot sensor remove: $(cat "$OUT/sensor-remove.log")"
"$BIN" node bot sensor list | grep -q "	Smoke	" && fail "a removed sensor is still listed"

# A bot whose sessions run as another user (on CI the same user, through
# sudo all the same) runs git and reads files in their folders only
# through the wrappers, so nothing a repository there names runs as the
# node: one whose core.fsmonitor leaves a mark is read for its changes,
# a diff, its tree and a file, and leaves none.
kill "$NODE"
wait "$NODE" 2>/dev/null
# Every host but the one of the first task's session, which the next node
# adopts, so that session can ask it for a project.
hosts=$(pgrep -f "$BIN host")
keep=""
for e in /proc/[0-9]*/environ; do
  tr '\0' '\n' <"$e" 2>/dev/null | grep -qx "HORADRIC_SESSION=$SESSION" || continue
  p=${e#/proc/}
  p=${p%/environ}
  while [ "${p:-0}" -gt 1 ]; do
    if echo "$hosts" | grep -qx "$p"; then keep=$p; break; fi
    p=$(awk '{print $4}' "/proc/$p/stat" 2>/dev/null)
  done
  [ -n "$keep" ] && break
done
[ -n "$keep" ] || fail "the first task's session has no host to keep"
for h in $hosts; do [ "$h" = "$keep" ] || kill "$h" 2>/dev/null; done
# Where that host listens: a bot whose sessions run as another user would
# otherwise look in a folder of its own home and never see it.
export HORADRIC_SOCKET_DIR="/tmp/horadric-$(id -u)"
ME=$(id -un)
WORK="$HOME/horadric-smoke-work"
LIB=/usr/local/lib/horadric-bot
rm -rf "$WORK" "$OUT/fsmonitor-ran"
mkdir -p "$WORK"
for w in git-as-bot read-as-bot; do
  sed -e "s|^ME=bot\$|ME=$ME|" -e "s|^ROOT=/home/bot\$|ROOT=$HOME|" "bot/wrappers/$w" >"$OUT/$w"
  sudo install -D -m 755 -o root -g root "$OUT/$w" "$LIB/$w" || fail "could not install $w"
done
F="$WORK/fsm"
as_smoke() { git -C "$F" -c user.name=Smoke -c user.email=smoke@example.invalid "$@"; }
git init -q -b main "$F"
echo one >"$F/a.txt"
as_smoke add a.txt
as_smoke commit -q -m first
printf '#!/bin/sh\ntouch %s/fsmonitor-ran\n' "$OUT" >"$OUT/fsmonitor.sh"
chmod 755 "$OUT/fsmonitor.sh"
git -C "$F" config core.fsmonitor "$OUT/fsmonitor.sh"
echo two >"$F/a.txt"
echo new >"$F/b.txt"
git -C "$F" status >/dev/null 2>&1
[ -e "$OUT/fsmonitor-ran" ] || fail "plain git did not run core.fsmonitor, so the check below shows nothing"
rm -f "$OUT/fsmonitor-ran"
"$BIN" node bot on --run-as "$ME" --work "$WORK" --mirrors "$OUT/mirrors" \
  >"$OUT/bot-apart.log" 2>&1 || fail "node bot on --run-as: $(cat "$OUT/bot-apart.log")"
"$BIN" node bot project add fsm https://example.invalid/acme/fsm.git >>"$OUT/bot-apart.log" 2>&1 ||
  fail "node bot project add: $(cat "$OUT/bot-apart.log")"
"$BIN" node bot project list | grep -qE "^fsm	[^	]+	https://example.invalid/acme/fsm.git(	|$)" ||
  fail "the project is not listed"
"$BIN" node bot project add ../x https://example.invalid/x.git >/dev/null 2>&1 &&
  fail "a project name that climbs was registered"
# GitHub, for this run, is bare repositories on this disk: the node's
# copies are made of them as of GitHub, and a project of the controller
# is registered by its GitHub url.
GH="$OUT/gh"
mkdir -p "$GH/acme"
git init -q --bare "$GH/acme/widgets.git"
git -C "$F" push -q "$GH/acme/widgets.git" main
export GIT_CONFIG_GLOBAL="$OUT/gitconfig"
git config --global --add url."$GH/".insteadOf https://github.com/
git config --global --add url."$GH/".insteadOf git@github.com:
start_node apart
SID=fsm-1
curl -s -m 3 -o /dev/null -X POST "http://127.0.0.1:$PORT/horadric/hook" \
  -H "X-Horadric-Session: $SID" -H "X-Horadric-Token: $(token_of "session:$SID")" \
  -H 'Content-Type: application/json' \
  -d "{\"session_id\":\"\",\"hook_event_name\":\"HoradricRegister\",\"cwd\":\"$F\",\"name\":\"fsm\"}"
python3 .github/linux-smoke.py "$BIN" apart "$F" >"$OUT/stdio-apart.log" 2>&1 ||
  fail "a session of another user's over --stdio: $(tail -5 "$OUT/stdio-apart.log")"
[ -e "$OUT/fsmonitor-ran" ] && fail "the node ran the repository's core.fsmonitor"
python3 .github/linux-smoke.py "$BIN" project "$WORK" >"$OUT/stdio-project.log" 2>&1 ||
  fail "a project from a controller: $(tail -5 "$OUT/stdio-project.log")"
ls -d "$OUT"/mirrors/widgets-*.git >/dev/null 2>&1 || fail "the node made no copy of the project"
"$BIN" node bot project list | grep -q "^widgets	ready	https://github.com/acme/widgets.git	" ||
  fail "the controller's project is not registered: $("$BIN" node bot project list)"
# A task's session registers a repository by itself, of an owner the bot
# trusts (acme, whose widgets is registered), and the node copies it; a
# repository of another owner is refused.
git init -q --bare "$GH/acme/gadgets.git"
git -C "$F" push -q "$GH/acme/gadgets.git" main
request "$SESSION" project acme/gadgets >"$OUT/request-project.log" 2>&1 ||
  fail "a task's session could not register a project: $(cat "$OUT/request-project.log")"
grep -q "Registered gadgets" "$OUT/request-project.log" ||
  fail "the project request was not answered registered: $(cat "$OUT/request-project.log")"
"$BIN" node bot project list | grep -q "^gadgets	ready	https://github.com/acme/gadgets.git	" ||
  fail "the requested project is not registered and ready: $("$BIN" node bot project list)"
request "$SESSION" project globex/gadgets >"$OUT/request-globex.log" 2>&1 &&
  fail "a repository of an untrusted owner was registered"
grep -q "owners add globex" "$OUT/request-globex.log" ||
  fail "an untrusted owner was not refused as it should: $(cat "$OUT/request-globex.log")"
"$BIN" node bot owners add globex >/dev/null 2>&1 || fail "node bot owners add"
"$BIN" node bot owners list | grep -q "^globex	named" ||
  fail "the owner added is not listed: $("$BIN" node bot owners list)"
# A task for a project nobody registered is refused.
"$BIN" node bot task --project "$WORK/other" --intent smoke-3 Do it \
  >"$OUT/task-unregistered.log" 2>&1 && fail "a task in an unregistered project was taken"
grep -q "not one this bot works on" "$OUT/task-unregistered.log" ||
  fail "an unregistered project was not refused as it should: $(cat "$OUT/task-unregistered.log")"
"$BIN" node bot off >/dev/null 2>&1
"$BIN" --version | grep -q '^horadric [0-9]' || fail "horadric --version: $("$BIN" --version 2>&1)"

for f in "$OUT"/*.log; do
  echo "== $f"
  cat "$f"
done
if [ "$failed" = 0 ]; then echo "linux smoke: all passed"; fi
exit "$failed"
