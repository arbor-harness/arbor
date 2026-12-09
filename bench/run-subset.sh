#!/bin/sh
# Runs the first comparison on a Claude subscription: plain Claude Code, Arbor driving one
# bare agent, and Arbor with its team, on the same ten tasks with the same model.
#
#   export CLAUDE_CODE_OAUTH_TOKEN=...   # from `claude setup-token`, in your own terminal
#   bench/run-subset.sh
#
# It checks that everything is in place, builds `arbor-server` for the containers if that is
# needed, does one task with Arbor to see that it works, and only then runs the three rows.
# It ends with the table `compare.py` prints. Run it again after it was stopped, or after a
# usage limit, and it carries on: trials that finished are kept, trials that failed to run
# are run again.
#
# Nothing here bills per token. It refuses to start with ANTHROPIC_API_KEY set, and it never
# prints, reads into a file or passes on the command line the token it is given: Harbor and
# the containers take it from the environment.
#
# What can be set, each as VARIABLE=value in front of the command:
#   MODEL           the model for every row          (anthropic/claude-sonnet-5-5)
#   CLAUDE_VERSION  the Claude Code release, pinned for every row       (2.1.322)
#   DATASET         the tasks                        (terminal-bench-sample@2.0)
#   ROWS            which rows, in order             ("claude-code arbor-bare arbor")
#   ATTEMPTS        attempts for each task                                    (2)
#   AT_ONCE         tasks worked on at the same time                          (2)
#   JOBS            where the results are kept                (bench/jobs/subset)
#   HARBOR          the command that runs Harbor     ("uvx --python 3.12 harbor@0.28.0")
#
#   bench/run-subset.sh --dry-run    says what it would run, and runs none of it
set -eu

MODEL="${MODEL:-anthropic/claude-sonnet-5-5}"
CLAUDE_VERSION="${CLAUDE_VERSION:-2.1.322}"
DATASET="${DATASET:-terminal-bench-sample@2.0}"
ROWS="${ROWS:-claude-code arbor-bare arbor}"
ATTEMPTS="${ATTEMPTS:-2}"
AT_ONCE="${AT_ONCE:-2}"
HARBOR="${HARBOR:-uvx --python 3.12 harbor@0.28.0}"

bench="$(cd "$(dirname "$0")" && pwd)"
root="$(dirname "$bench")"
JOBS="${JOBS:-$bench/jobs/subset}"

dry=no
case "${1:-}" in
  "") ;;
  --dry-run) dry=yes ;;
  *) echo "run-subset.sh: the only option is --dry-run" >&2; exit 2 ;;
esac

say() { printf '%s\n' "$*"; }
stop() { printf '\nrun-subset.sh: %s\n' "$*" >&2; exit 1; }

# The agent Harbor is asked for, and the option that pins Claude Code for it.
agent_of() {
  case "$1" in
    claude-code) say "claude-code" ;;
    arbor-bare) say "arbor_agent:ArborBare" ;;
    arbor) say "arbor_agent:Arbor" ;;
    *) stop "there is no row called \"$1\": the rows are claude-code, arbor-bare and arbor." ;;
  esac
}
pin_of() {
  case "$1" in
    claude-code) say "version=$CLAUDE_VERSION" ;;
    *) say "cli_version=$CLAUDE_VERSION" ;;
  esac
}
for row in $ROWS; do agent_of "$row" >/dev/null; done

# --- What has to be in place -----------------------------------------------------------

if [ -n "${ANTHROPIC_API_KEY:-}" ] || [ -n "${ANTHROPIC_AUTH_TOKEN:-}" ]; then
  stop "ANTHROPIC_API_KEY or ANTHROPIC_AUTH_TOKEN is set, and with it this run would be
billed per token. Unset it in this terminal (unset ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN)
and start again."
fi
if [ -z "${CLAUDE_CODE_OAUTH_TOKEN:-}" ]; then
  stop "CLAUDE_CODE_OAUTH_TOKEN is not set. Run \`claude setup-token\` in a terminal of your
own, then \`export CLAUDE_CODE_OAUTH_TOKEN=\` with what it gives you, in the terminal you
start this from. Keep it out of files and out of chats."
fi
# Exported, so that Harbor and through it the containers have it. Its value is used nowhere
# else in this script.
export CLAUDE_CODE_OAUTH_TOKEN

command -v uv >/dev/null 2>&1 || stop "uv is not installed: see https://docs.astral.sh/uv/"
command -v python3 >/dev/null 2>&1 || stop "python3 is not installed."
if ! command -v docker >/dev/null 2>&1; then
  stop "Docker is not installed. Harbor runs each task in a container."
fi
if ! docker info >/dev/null 2>&1; then
  stop "Docker is installed but this user cannot use it. On Linux that is usually fixed
with \`sudo usermod -aG docker \$USER\`, then logging out and in again. Check with
\`docker run --rm hello-world\`."
fi

case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) stop "no build of arbor-server is made for $(uname -m)." ;;
esac
binary="$bench/dist/arbor-server-$arch"

say "Model:        $MODEL"
say "Claude Code:  $CLAUDE_VERSION, the same for every row"
say "Tasks:        $DATASET, $ATTEMPTS attempts each, $AT_ONCE at a time"
say "Rows:         $ROWS"
say "Results:      $JOBS"
say "Paid by:      your Claude subscription. No API key is in use."
say ""

# --- The build that goes into the containers -------------------------------------------

stale() {
  [ ! -f "$binary" ] && return 0
  [ -n "$(find "$root/crates" "$root/Cargo.toml" "$root/Cargo.lock" -newer "$binary" \
    -type f -print -quit 2>/dev/null)" ]
}
if stale; then
  if [ "$dry" = yes ]; then
    say "would run: bench/build.sh $arch"
  else
    say "Building arbor-server for the containers. The first time takes a few minutes."
    "$bench/build.sh" "$arch"
  fi
fi

# --- Running a job, or carrying one on -------------------------------------------------

export PYTHONPATH="$bench${PYTHONPATH:+:$PYTHONPATH}"
export ARBOR_BENCH_BINARY="$binary"
mkdir -p "$JOBS"

# run_job NAME ROW ATTEMPTS AT_ONCE [more options for Harbor]
run_job() {
  name="$1"; row="$2"; attempts="$3"; at_once="$4"; shift 4
  if [ -f "$JOBS/$name/config.json" ]; then
    # Carry it on. Harbor keeps the trials that finished. Those that failed to run are
    # taken out first so that they are run again; one that only ran out of its time stays.
    filters="-f CancelledError"
    for kind in $(python3 "$bench/compare.py" --retry "$JOBS/$name"); do
      filters="$filters -f $kind"
    done
    set -- $HARBOR job resume -p "$JOBS/$name" $filters
  else
    set -- $HARBOR run -d "$DATASET" -m "$MODEL" -a "$(agent_of "$row")" \
      --ak "$(pin_of "$row")" -k "$attempts" -n "$at_once" \
      --job-name "$name" -o "$JOBS" "$@"
  fi
  if [ "$dry" = yes ]; then
    say "would run: $*"
    return 0
  fi
  say "+ $*"
  "$@" || say "Harbor stopped with an error. What it finished is kept."
}

# How many trials of a job a usage limit stopped.
limited() {
  [ -d "$JOBS/$1" ] || { say 0; return; }
  python3 "$bench/compare.py" --limited "$JOBS/$1"
}

wait_for_limit() {
  stop "$1 trial(s) of \"$2\" were stopped by a usage limit, so nothing more is started.
Wait until your limit has reset and run bench/run-subset.sh again: it carries on from here."
}

# --- One task first --------------------------------------------------------------------

# Whether the one task was done: "yes", "no" with a reason on the next line, or "none".
smoke_state() {
  python3 - "$JOBS/smoke" <<'EOF'
import json, sys
from pathlib import Path
found = None
for path in sorted(Path(sys.argv[1]).glob("*/result.json")):
    try:
        found = json.loads(path.read_text())
    except (OSError, ValueError):
        continue
if found is None:
    print("none")
elif found.get("exception_info"):
    error = found["exception_info"]
    said = (error.get("exception_message") or "").strip().splitlines()
    print("no")
    print(f"{error.get('exception_type')}: {said[-1][:300] if said else ''}")
else:
    reward = ((found.get("verifier_result") or {}).get("rewards") or {}).get("reward")
    print("yes")
    print(reward)
EOF
}

state="none"
[ -d "$JOBS/smoke" ] && state="$(smoke_state | head -1)"
if [ "$state" != yes ]; then
  say "One task with Arbor first, to see that it works before more of your usage is spent."
  run_job smoke arbor 1 1 -l 1
  if [ "$dry" != yes ]; then
    [ "$(limited smoke)" = 0 ] || wait_for_limit 1 smoke
    state="$(smoke_state | head -1)"
    if [ "$state" != yes ]; then
      stop "the one task did not run properly, so the rest was not started.
$(smoke_state | tail -n +2)
Look in $JOBS/smoke: the trial's folder has exception.txt, and agent/arbor.txt says what
Arbor did. Run this again once it is fixed."
    fi
    if [ "$(smoke_state | tail -1)" = "1.0" ] || [ "$(smoke_state | tail -1)" = "1" ]; then
      say "It worked, and the task's tests passed."
    else
      say "It ran from start to end. The task's own tests did not pass, which is the task's"
      say "verdict on the work and not a fault in the set-up, so the run goes on."
    fi
  fi
  say ""
fi

# --- The rows --------------------------------------------------------------------------

for row in $ROWS; do
  say "Row: $row"
  run_job "$row" "$row" "$ATTEMPTS" "$AT_ONCE"
  if [ "$dry" != yes ]; then
    hit="$(limited "$row")"
    [ "$hit" = 0 ] || wait_for_limit "$hit" "$row"
  fi
  say ""
done
[ "$dry" = yes ] && exit 0

# --- The result ------------------------------------------------------------------------

folders=""
for row in $ROWS; do folders="$folders $JOBS/$row"; done
# shellcheck disable=SC2086
python3 "$bench/compare.py" $folders
say ""
say "The cost column is what these tokens cost at API list prices. It measures how much each"
say "harness used. It is not what you paid: this ran on your subscription."
say "For Pi, the nearest published figure is 81.4% passed at \$0.62 for each solved task, on"
say "Claude Opus 5.5 over 52 other tasks (g-harness-evals). That is another model and another"
say "run, so set it beside these rows with care, not against them."
say "A trial counted under Errors that is not under Hit a limit ran out of its time or broke"
say "some other way: run bench/run-subset.sh again to retry the ones that broke."
