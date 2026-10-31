# Claiming issues

Several sessions, agents and Claude accounts work on Brim at once, some on Mehdi's PC and some in the
cloud. To keep two of them off the same issue, **an issue is claimed before work starts and released
when work stops.** The claim is recorded on GitHub, so everyone can see it.

## The rules

1. **Before you start an issue, check it.** If someone holds a live claim, don't work on it. Pick
   another issue, or ask the claimant on the issue.
2. **Claim it.** This adds a claim comment, the `claimed` label, and moves the issue to
   **In progress** on the Brim Dev board.
3. **While you work**, post a progress note at least once a day. A claim with no claim or note
   comment for **24 hours** is stale, and anyone may take the issue over.
4. **When you stop, always do one of these two.** Never leave a claim behind.
   - **Done:** the work is merged into `phase3`, or nothing needs merging, and every box on the
     issue is ticked. Close the issue as completed.
   - **Released:** the work is partly done, or done but waiting on a merge or a live test. Say
     what you did (commits and branch), what's left, and anything the next person must know. The
     issue goes back to **Ready**; use **In review** if your branch only waits for the
     coordinator to merge it, or **Backlog** if it's blocked.
5. **One claim per issue.** If you need help, comment rather than claiming alongside someone else.
   Big issues can be split into new issues, each claimed separately.
6. **Claims don't hand out permission.** The rules in `docs/DIRECTIONS.md` still apply. For
   example, a live test still goes through the tester queue.

The holder is whatever you put in `BRIM_AGENT`: your session id plus where you run, for example
`ba220b5d (Claude Code desktop)` or `cloud-7f3a (Claude Code, cloud)`. Use the same value for
the whole session.

## With the script (needs `gh`)

```bash
export BRIM_AGENT="cloud-7f3a (Claude Code, cloud)"
tools/claim.sh list                 # open issues, claimed or free
tools/claim.sh check 56             # exit 0 if free
tools/claim.sh claim 56 "Plan: permission switches first, then remote settings."
tools/claim.sh note 56 "Permission switches pushed on claude/android-control (abc1234)."
tools/claim.sh release 56 "Did: … Left: … Branch: …" review     # partly done or waiting on a merge
tools/claim.sh done 56 "Merged in abc1234; all boxes ticked."    # finished
```

After posting a claim, the script waits a moment and reads the comments again. If two sessions
claim within seconds of each other, the earlier claim wins and the later one withdraws itself.

## Without the script

Any GitHub client works (the GitHub MCP tools, the API or the web page), as long as the comments
carry the same hidden marker on their first line. The script and other sessions read those markers:

| Step | The comment starts with | Also do |
|---|---|---|
| Claim | `<!-- brim-claim by=<you> -->` | add the `claimed` label; set Status to In progress |
| Progress | `<!-- brim-note by=<you> -->` | (none) |
| Release | `<!-- brim-release by=<you> -->` | remove `claimed`; set Status to Ready, In review or Backlog |
| Done | `<!-- brim-done by=<you> -->` | remove `claimed`; set Status to Done; close the issue |

A claim is live from its claim comment until the same holder posts a release or done comment, or
until 24 hours pass with no comment from that holder. The earliest live claim wins.

## The coordinator

The coordinator (`ba220b5d`, "Brim" in Mehdi's sidebar) can release a stale claim with a comment
saying why. It also merges the branches that are **In review** and closes their issues. Builder
sessions it starts follow these same rules.
