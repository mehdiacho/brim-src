#!/usr/bin/env bash
# Ask Mehdi's Windows PC to build Brim, run its tests, run a live test, or do anything else that
# needs the PC, from any session that can reach GitHub: cloud sessions and other accounts included.
# Each request is an issue on mehdiacho/brim-src with the pc-request label; the gateway on the PC
# picks it up within a few minutes and answers on the issue. docs/PC-GATEWAY.md has the details.
#
#   tools/pc.sh build   <branch> [commit]                  cargo build + cargo test (--release) on Windows
#   tools/pc.sh test    <branch> [commit] [filter]         cargo test --release [filter], e.g. companion::
#                       [--repo brim-android]              or brim-android's gradlew testDebugUnitTest (no filter)
#   tools/pc.sh live    <branch> <script> [args] [--where vm|pc|either]
#                       [--needs none|music|phone|desktop-clear|emulator] [--apk ci:<brim-android branch>]
#                       [--abi arm64-v8a|x86_64] [--check "what should be true"] [--commit sha]
#                                                          build, then run bench/live/<script> (VM by default)
#   tools/pc.sh ask     <branch> "<task>" [--commit sha]   a headless Claude on the PC does the task
#   Any of them also takes --reply N (the result is posted on brim-src issue #N too) and --needs
#   secrets (never run by the gateway; it waits for the coordinator). build, test and live also take
#   --check "text" (free text for the issue); an ask's task is its free text.
#   tools/pc.sh status  <n>                                where request #n stands
#   tools/pc.sh wait    <n> [--timeout 3600]               wait for the result and print it
#                                                          (exit 0 pass, 1 fail, 2 error or timeout;
#                                                          a GitHub hiccup while waiting is retried)
#   tools/pc.sh results <n>                                fetch its files into ./pc-results/<n>/
#                                                          (kept out of commits via .git/info/exclude)
#   Cancel a request that hasn't started: close the issue.
#   docs/PC-GATEWAY.md has the command line for each of docs/TEST-REQUESTS.md's requests.
#
# The commit defaults to the branch's tip on GitHub, so push first. Who you are comes from
# $BRIM_AGENT, as for tools/claim.sh. Needs gh, logged in; results also needs git and tar.
set -euo pipefail

REPO="${BRIM_REPO:-mehdiacho/brim-src}"
ANDROID_REPO="mehdiacho/brim-android"

die() { echo "pc: $*" >&2; exit 2; }
me() {
  [ -n "${BRIM_AGENT:-}" ] || die 'set BRIM_AGENT to your session id and kind first, e.g. BRIM_AGENT="cloud-7f3a (Claude Code, cloud)"'
  [[ "$BRIM_AGENT" =~ ^[A-Za-z0-9\ ._,:()/#+-]{1,120}$ ]] || die 'BRIM_AGENT may only hold letters, digits, spaces and ._,:()/#+- (no @)'
  echo "$BRIM_AGENT"
}

# The same checks the gateway makes, so a bad request fails here and not an hour later.
check_branch() {
  local b=$1
  [[ "$b" =~ ^[A-Za-z0-9][A-Za-z0-9._/-]{0,99}$ ]] || die "branch '$b' has characters the gateway refuses"
  case "$b" in *..*|*//*|*/|*.|*.lock|*/.*|*.lock/*) die "branch '$b' is not a valid branch name" ;; esac
}
check_sha() { [[ "$1" =~ ^[0-9a-f]{40}$ ]] || die "commit must be a full 40-character sha, got '$1'"; }

# The branch's tip on GitHub, or the given commit after checking it's on the branch there.
# A third argument names another repo (brim-android); the issue is always filed on brim-src.
resolve_commit() {
  local branch=$1 commit=${2:-} repo=${3:-$REPO} tip st
  tip=$(gh api "repos/$repo/git/ref/heads/$branch" --jq .object.sha 2>/dev/null) || die "branch '$branch' is not on $repo; push it first"
  [ -n "$commit" ] || { echo "$tip"; return; }
  [[ "$commit" =~ ^[0-9a-f]{7,40}$ ]] || die "commit '$commit' is not a sha"
  if [ ${#commit} -lt 40 ]; then
    commit=$(gh api "repos/$repo/commits/$commit" --jq .sha 2>/dev/null) || die "commit not found on $repo"
  fi
  st=$(gh api "repos/$repo/compare/$commit...$tip" --jq .status 2>/dev/null) || die "commit $commit is not on $repo"
  [ "$st" = ahead ] || [ "$st" = identical ] || die "commit $commit is not on origin/$branch (push it first)"
  echo "$commit"
}

check_reply() { [[ "$1" =~ ^[0-9]{1,6}$ ]] || die "--reply takes an issue number, got '$1'"; }
check_needs_any() { [ "$1" = none ] || [ "$1" = secrets ] || die "--needs for this kind is none or secrets (anything else is for live)"; }

# The tail of every block: needs (when not none), from, reply.
block_tail() {
  local needs=$1 who=$2 reply=$3 t=""
  [ "$needs" = none ] || t="needs: $needs
"
  t="${t}from: $who"
  [ -z "$reply" ] || t="$t
reply: $reply"
  printf '%s' "$t"
}

# Creates the issue and prints its number.
file_request() {
  local title=$1 block=$2 text=$3 tmp url
  case "$text" in *'```'*) die 'the free text may not contain ``` fences' ;; esac
  tmp=$(mktemp)
  {
    printf '```pc-request\n%s\n```\n\n' "$block"
    [ -n "$text" ] && printf '%s\n\n' "$text"
    printf '_Filed with tools/pc.sh. The PC gateway answers here (docs/PC-GATEWAY.md)._\n'
  } > "$tmp"
  url=$(gh issue create --repo "$REPO" --title "$title" --label pc-request --body-file "$tmp")
  rm -f "$tmp"
  echo "${url##*/}"
}

# The newest pc-result comment on #n, or nothing. Fails (non-zero) when GitHub can't be read, so the
# caller can tell "no result yet" from "couldn't look".
last_result() {
  local raw
  raw=$(gh api "repos/$REPO/issues/$1/comments?per_page=100" --paginate \
    --jq '.[] | select(.body | startswith("<!-- pc-result v1")) | .body | @base64') || return 1
  raw=$(printf '%s\n' "$raw" | tail -n 1)
  [ -z "$raw" ] || printf '%s' "$raw" | base64 -d
}

check_issue() { [[ "$1" =~ ^[0-9]{1,7}$ ]] || die "issue number must be digits, got '$1'"; }

# Keeps ./pc-results/ out of commits in this checkout, without touching .gitignore.
exclude_results() {
  local ex
  ex=$(git rev-parse --git-path info/exclude 2>/dev/null) || return 0
  mkdir -p "$(dirname "$ex")"
  grep -qxF '/pc-results/' "$ex" 2>/dev/null || printf '/pc-results/\n' >> "$ex"
}

cmd="${1:-}"; shift || true
case "$cmd" in
  build|test)
    kind=$cmd; branch="${1:?branch}"; shift
    check_branch "$branch"; who=$(me)
    pos=() repo=brim-src needs=none reply="" check=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --repo) repo="${2:?}"; shift 2 ;;
        --needs) needs="${2:?}"; shift 2 ;;
        --reply) reply="${2:?}"; shift 2 ;;
        --check) check="${2:?}"; shift 2 ;;
        --*) die "unknown option '$1'" ;;
        *) pos+=("$1"); shift ;;
      esac
    done
    [ ${#pos[@]} -le 2 ] || die "too many arguments: $kind <branch> [commit]$([ "$kind" = test ] && echo ' [filter]')"
    commit="${pos[0]:-}"; filter="${pos[1]:-}"
    [ "$kind" = test ] || [ -z "$filter" ] || die 'build takes no filter'
    check_needs_any "$needs"; [ -z "$reply" ] || check_reply "$reply"
    case "$repo" in
      brim-src) slug=$REPO ;;
      brim-android) slug=$ANDROID_REPO
        [ "$kind" = test ] || die 'brim-android only takes test (the gateway runs gradlew testDebugUnitTest)'
        [ -z "$filter" ] || die 'brim-android takes no filter: the gateway always runs gradlew testDebugUnitTest' ;;
      *) die 'repo is brim-src or brim-android' ;;
    esac
    [ -z "$filter" ] || [[ "$filter" =~ ^[A-Za-z0-9_:]{1,100}$ ]] || die 'the test filter is one token: letters, digits, _ and ::'
    commit=$(resolve_commit "$branch" "$commit" "$slug")
    block="kind: $kind
branch: $branch
commit: $commit"
    [ "$repo" = brim-src ] || block="$block
repo: $repo"
    [ -n "$filter" ] && block="$block
args: $filter"
    rtag=""; [ "$repo" = brim-src ] || rtag="$repo "
    file_request "PC: $kind $rtag$branch @${commit:0:7}${filter:+ ($filter)}" "$block
$(block_tail "$needs" "$who" "$reply")" "${check:+Check: $check}"
    ;;
  live)
    branch="${1:?branch}"; script="${2:?script, e.g. tabs-test.ps1}"; shift 2
    check_branch "$branch"; who=$(me)
    args="" where="vm" needs="none" check="" commit="" apk="" abi="" reply=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --where) where="${2:?}"; shift 2 ;;
        --needs) needs="${2:?}"; shift 2 ;;
        --check) check="${2:?}"; shift 2 ;;
        --commit) commit="${2:?}"; shift 2 ;;
        --apk) apk="${2:?}"; shift 2 ;;
        --abi) abi="${2:?}"; shift 2 ;;
        --reply) reply="${2:?}"; shift 2 ;;
        --*) die "unknown option '$1'" ;;
        *) [ -z "$args" ] || die "unexpected '$1' (pass the test's args as one quoted string)"; args="$1"; shift ;;
      esac
    done
    case "$script" in bench/live/*) ;; *) script="bench/live/$script" ;; esac
    [[ "$script" =~ ^bench/live/[A-Za-z0-9._-]+\.ps1$ ]] && [[ "$script" != *..* ]] || die "script must be bench/live/<name>.ps1"
    [[ "$args" =~ ^[A-Za-z0-9\ ,.:=_+-]{0,200}$ ]] || die 'args may only hold letters, digits, spaces and ,.:=_+- (no quotes, $, ;, slashes)'
    # Values only by name: a bare value would bind by position, maybe to -Adb, -Apk or -Serial.
    [ -z "$args" ] || [[ "$args" =~ ^-[A-Za-z] ]] || die 'args must start with a -Name: values are only passed by name, never by position'
    # Parameters the gateway passes itself, and the prefixes PowerShell binds to them, in any case:
    # -Exe (-E, -Ex), -Apk (-A, -Ap), -Adb (-Ad), -Serial (-S ... -Seria). The gateway refuses the same.
    if [[ "$args" =~ (^|[[:space:]])-([Ee]([Xx][Ee]?)?|[Aa]([Pp][Kk]?|[Dd][Bb]?)?|[Ss]([Ee]([Rr]([Ii]([Aa][Ll]?)?)?)?)?)([^A-Za-z0-9_]|$) ]]; then
      die 'leave -Exe, -Apk, -Adb and -Serial (and -E, -Ex, -A, -Ap, -Ad, -S ...) out; the gateway passes those itself'
    fi
    [[ "$where" =~ ^(vm|pc|either)$ ]] || die 'where is vm, pc or either'
    [[ "$needs" =~ ^(none|music|phone|desktop-clear|emulator|secrets)$ ]] || die 'needs is none, music, phone, desktop-clear, emulator or secrets'
    # Anything the VM can't give runs from the PC; say so in the block too.
    case "$needs" in music|phone|desktop-clear|emulator) where=pc ;; esac
    [ -z "$reply" ] || check_reply "$reply"
    if [ -n "$apk" ]; then
      case "$apk" in ci:*) ;; *) apk="ci:$apk" ;; esac
      check_branch "${apk#ci:}"
      [ "$needs" = phone ] || [ "$needs" = emulator ] || die '--apk is installed over adb: add --needs phone or --needs emulator'
      [ -n "$abi" ] || { if [ "$needs" = emulator ]; then abi=x86_64; else abi=arm64-v8a; fi; }
      [[ "$abi" =~ ^(arm64-v8a|x86_64)$ ]] || die 'abi is arm64-v8a or x86_64'
      run=$(gh run list --repo "$ANDROID_REPO" --workflow ci.yml --branch "${apk#ci:}" --status success --limit 1 --json databaseId --jq '.[0].databaseId // empty' 2>/dev/null)         || die "couldn't read brim-android's CI runs from GitHub; try again"
      [ -n "$run" ] || die "brim-android has no successful CI run on ${apk#ci:}, so there is no APK to install"
    else
      [ -z "$abi" ] || die '--abi goes with --apk'
    fi
    commit=$(resolve_commit "$branch" "$commit")
    block="kind: live
branch: $branch
commit: $commit
script: $script"
    [ -n "$args" ] && block="$block
args: $args"
    block="$block
where: $where"
    [ -z "$apk" ] || block="$block
apk: $apk
abi: $abi"
    # Live blocks always spell needs out, none included.
    [ "$needs" != none ] || block="$block
needs: none"
    file_request "PC: live ${script#bench/live/} on $branch @${commit:0:7}${apk:+ with $apk}" "$block
$(block_tail "$needs" "$who" "$reply")" "${check:+Check: $check}"
    ;;
  ask)
    branch="${1:?branch}"; task="${2:?the task, in words}"; shift 2
    commit="" needs=none reply=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --commit) commit="${2:?}"; shift 2 ;;
        --needs) needs="${2:?}"; shift 2 ;;
        --reply) reply="${2:?}"; shift 2 ;;
        *) die "unexpected '$1' (pass the task as one quoted string)" ;;
      esac
    done
    check_branch "$branch"; who=$(me)
    check_needs_any "$needs"; [ -z "$reply" ] || check_reply "$reply"
    commit=$(resolve_commit "$branch" "$commit")
    file_request "PC: ask on $branch: $(printf '%s' "$task" | head -n 1 | cut -c1-60)" "kind: ask
branch: $branch
commit: $commit
$(block_tail "$needs" "$who" "$reply")" "$task"
    ;;
  status)
    n="${1:?issue number}"; check_issue "$n"
    line=$(gh issue view "$n" --repo "$REPO" --json state,title,labels \
      --jq '"\(.state) [\([.labels[].name | select(startswith("pc-"))] | join(", "))] \(.title)"') \
      || die "couldn't read #$n from GitHub (network, login or a wrong number); try again"
    printf '#%s %s\n' "$n" "$line"
    r=$(last_result "$n") || die "couldn't read the comments on #$n from GitHub; try again"
    [ -z "$r" ] || printf '%s\n' "$r" | head -n 3
    ;;
  wait)
    n="${1:?issue number}"; check_issue "$n"; timeout=3600
    [ "${2:-}" = --timeout ] && timeout="${3:?}"
    [[ "$timeout" =~ ^[0-9]+$ ]] || die '--timeout is a number of seconds'
    start=$(date +%s); seen=""
    while :; do
      # A GitHub hiccup is not a result: report it and keep waiting (exit 1 means the job failed).
      if ! r=$(last_result "$n"); then
        echo "pc: couldn't read #$n from GitHub; retrying ($(date -u +%H:%M:%SZ))" >&2
        r=""
      fi
      if [ -n "$r" ]; then
        printf '%s\n' "$r"
        case "$(printf '%s' "$r" | head -n 1)" in
          *status=pass*) exit 0 ;;
          *status=fail*) exit 1 ;;
          *) exit 2 ;;
        esac
      fi
      labels=$(gh issue view "$n" --repo "$REPO" --json labels --jq '[.labels[].name | select(startswith("pc-") and . != "pc-request")] | join(",")' 2>/dev/null || true)
      [ "$labels" != "$seen" ] && { echo "pc: #$n ${labels:-waiting for the gateway to pick it up} ($(date -u +%H:%M:%SZ))" >&2; seen=$labels; }
      [ $(( $(date +%s) - start )) -lt "$timeout" ] || { echo "pc: no result on #$n after ${timeout}s" >&2; exit 2; }
      sleep 60
    done
    ;;
  results)
    n="${1:?issue number}"; check_issue "$n"
    git fetch --quiet origin "+refs/heads/pc-results:refs/remotes/origin/pc-results" || die "couldn't fetch the pc-results branch"
    git cat-file -e "refs/remotes/origin/pc-results:$n" 2>/dev/null || die "no files for #$n on pc-results"
    # Screenshots can show Mehdi's desktop: never let them ride along in a later `git add -A`.
    exclude_results
    mkdir -p pc-results
    git archive refs/remotes/origin/pc-results "$n" | tar -x -C pc-results
    echo "pc-results/$n/"
    find "pc-results/$n" -type f | sort
    ;;
  *)
    sed -n '2,27p' "$0"; exit 2
    ;;
esac
