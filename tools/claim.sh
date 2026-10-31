#!/usr/bin/env bash
# Claim, update and release issues on mehdiacho/brim-src, so several sessions, agents or accounts
# never work on the same issue at once. The rules are in docs/CLAIMS.md; this script follows them.
#
#   tools/claim.sh list                         open issues and who holds each claim
#   tools/claim.sh check   <n>                  is <n> free? (exit 0 free, 1 claimed, 2 error)
#   tools/claim.sh claim   <n> "<plan>"         take <n> (refused if someone holds a live claim)
#   tools/claim.sh note    <n> "<progress>"     post progress; also renews your 24 h lease
#   tools/claim.sh release <n> "<summary>" [ready|review|backlog]
#                                               stop working on <n>, partly done; status default ready
#   tools/claim.sh done    <n> "<summary>"      finished and on phase3: close <n> as completed
#
# Who you are comes from $BRIM_AGENT, for example "cloud-7f3a (Claude Code, cloud)" or
# "ba220b5d (Claude Code desktop)". Set it once per session. Needs gh, logged in, and python3 or python.
set -euo pipefail

REPO="${BRIM_REPO:-mehdiacho/brim-src}"
PROJECT_OWNER=mehdiacho
PROJECT_NUMBER=4
PROJECT_ID=PVT_kwHOBYG77M4BpHI7
STATUS_FIELD=PVTSSF_lAHOBYG77M4BpHI7zhnkMk0
declare -A STATUS=([backlog]=f75ad846 [ready]=61e4505c [progress]=47fc9ee4 [review]=df73e18b [done]=98236657)
LEASE_HOURS=24
PY=$(command -v python || command -v python3)

die() { echo "claim: $*" >&2; exit 2; }
me() { [ -n "${BRIM_AGENT:-}" ] || die 'set BRIM_AGENT to your session id and kind first, e.g. BRIM_AGENT="cloud-7f3a (Claude Code, cloud)"'; echo "$BRIM_AGENT"; }
now() { date -u +%Y-%m-%dT%H:%M:%SZ; }

# The live claim on an issue, from its comments: prints "holder<TAB>last-activity" or nothing.
# A claim is live until a release/done marker follows it or its lease runs out with no note.
holder() {
  gh api "repos/$REPO/issues/$1/comments?per_page=100" --paginate \
    | "$PY" -c '
import json, sys, re, datetime
raw = re.sub(r"\]\s*\[", ",", sys.stdin.read())
comments = json.loads(raw or "[]")
lease = datetime.timedelta(hours=int(sys.argv[1]))
holder, last = None, None
for c in comments:
    body = c.get("body") or ""
    m = re.search(r"<!-- brim-(claim|note|release|done) by=(.+?) -->", body)
    if not m:
        continue
    kind, who = m.group(1), m.group(2)
    at = datetime.datetime.fromisoformat(c["created_at"].replace("Z", "+00:00"))
    if kind == "claim" and (holder is None or holder == who or at - last > lease):
        holder, last = who, at
    elif kind == "note" and who == holder:
        last = at
    elif kind in ("release", "done") and who == holder:
        holder, last = None, None
if holder and datetime.datetime.now(datetime.timezone.utc) - last <= lease:
    print(f"{holder}\t{last.isoformat()}")
' "$LEASE_HOURS"
}

item_id() {
  gh project item-list "$PROJECT_NUMBER" --owner "$PROJECT_OWNER" --format json --limit 500 \
    | "$PY" -c 'import json,sys; n=int(sys.argv[1]); print(next((i["id"] for i in json.load(sys.stdin)["items"] if (i.get("content") or {}).get("number")==n and (i.get("content") or {}).get("repository","").endswith("/"+sys.argv[2].split("/")[-1])), ""))' "$1" "$REPO"
}

set_status() { # <n> <backlog|ready|progress|review|done>
  local item; item=$(item_id "$1")
  if [ -z "$item" ]; then
    item=$(gh project item-add "$PROJECT_NUMBER" --owner "$PROJECT_OWNER" --url "https://github.com/$REPO/issues/$1" --format json --jq .id)
  fi
  gh project item-edit --project-id "$PROJECT_ID" --id "$item" --field-id "$STATUS_FIELD" --single-select-option-id "${STATUS[$2]}" >/dev/null
}

comment() { gh issue comment "$1" --repo "$REPO" --body "$2" >/dev/null; }

cmd="${1:-}"; shift || true
case "$cmd" in
  list)
    gh issue list --repo "$REPO" --state open --limit 200 --json number,title,labels \
      --jq '.[] | "#\(.number)\t\(if any(.labels[]; .name=="claimed") then "CLAIMED" else "free" end)\t\(.title)"'
    ;;
  check)
    n="${1:?issue number}"
    h=$(holder "$n")
    if [ -n "$h" ]; then echo "#$n is claimed by ${h%%$'\t'*} (last activity ${h#*$'\t'})"; exit 1; fi
    echo "#$n is free"
    ;;
  claim)
    n="${1:?issue number}"; plan="${2:?what you plan to do}"; who=$(me)
    h=$(holder "$n")
    if [ -n "$h" ] && [ "${h%%$'\t'*}" != "$who" ]; then
      echo "#$n is claimed by ${h%%$'\t'*} (last activity ${h#*$'\t'}). Pick another issue." >&2; exit 1
    fi
    comment "$n" "<!-- brim-claim by=$who -->
**Claimed** by \`$who\` at $(now). Lease: $LEASE_HOURS h, renewed by each progress note.

$plan"
    # Two sessions can claim in the same second: the earliest live claim wins, the other backs off.
    sleep 3
    h=$(holder "$n")
    if [ "${h%%$'\t'*}" != "$who" ]; then
      comment "$n" "<!-- brim-release by=$who -->
**Withdrawn**: \`${h%%$'\t'*}\` claimed this first."
      echo "#$n was claimed first by ${h%%$'\t'*}. Pick another issue." >&2; exit 1
    fi
    gh issue edit "$n" --repo "$REPO" --add-label claimed >/dev/null
    set_status "$n" progress
    echo "claimed #$n as $who"
    ;;
  note)
    n="${1:?issue number}"; text="${2:?progress}"; who=$(me)
    h=$(holder "$n"); [ "${h%%$'\t'*}" = "$who" ] || die "you don't hold #$n"
    comment "$n" "<!-- brim-note by=$who -->
**Progress** from \`$who\` at $(now):

$text"
    echo "noted on #$n"
    ;;
  release)
    n="${1:?issue number}"; text="${2:?what was done and what is left}"; to="${3:-ready}"; who=$(me)
    [ -n "${STATUS[$to]:-}" ] || die "status must be ready, review or backlog"
    h=$(holder "$n"); [ "${h%%$'\t'*}" = "$who" ] || die "you don't hold #$n"
    comment "$n" "<!-- brim-release by=$who -->
**Released** by \`$who\` at $(now). Anyone may pick this up now.

$text"
    gh issue edit "$n" --repo "$REPO" --remove-label claimed >/dev/null
    set_status "$n" "$to"
    echo "released #$n (status: $to)"
    ;;
  done)
    n="${1:?issue number}"; text="${2:?what was done, with commits}"; who=$(me)
    h=$(holder "$n"); [ "${h%%$'\t'*}" = "$who" ] || die "you don't hold #$n"
    comment "$n" "<!-- brim-done by=$who -->
**Done** by \`$who\` at $(now).

$text"
    gh issue edit "$n" --repo "$REPO" --remove-label claimed >/dev/null
    set_status "$n" done
    gh issue close "$n" --repo "$REPO" --reason completed >/dev/null
    echo "closed #$n"
    ;;
  *)
    sed -n '2,15p' "$0"; exit 2
    ;;
esac
