#!/usr/bin/env python3
"""Sum Claude Code token usage per git branch from local session transcripts.

usage: python3 -I docs/harness/item_tokens.py BRANCH [BRANCH ...]

Reads every ~/.claude/projects/*HEXE*/**/*.jsonl (main sessions and their
subagents), keeps assistant messages whose `gitBranch` is one of BRANCH,
counts each API request once (`requestId`), and prints per branch: requests,
fresh input, cache writes, cache reads, output, subagent share, first and
last timestamp. Read-only; transcripts never leave the machine.
"""
import glob, json, os, sys

def main(branches):
    want = set(branches)
    seen = set()
    tot = {b: dict(req=0, inp=0, cw=0, cr=0, out=0, sub=0, first=None, last=None) for b in want}
    root = os.path.expanduser("~/.claude/projects")
    for f in glob.glob(os.path.join(root, "*HEXE*", "**", "*.jsonl"), recursive=True):
        try:
            fh = open(f, encoding="utf-8", errors="replace")
        except OSError:
            continue
        with fh:
            for line in fh:
                try:
                    o = json.loads(line)
                except ValueError:
                    continue
                b = o.get("gitBranch")
                m = o.get("message")
                if b not in want or not isinstance(m, dict) or not m.get("usage"):
                    continue
                rid = o.get("requestId") or o.get("uuid")
                if rid in seen:
                    continue
                seen.add(rid)
                u, t = m["usage"], tot[b]
                out = u.get("output_tokens") or 0
                t["req"] += 1
                t["inp"] += u.get("input_tokens") or 0
                t["cw"] += u.get("cache_creation_input_tokens") or 0
                t["cr"] += u.get("cache_read_input_tokens") or 0
                t["out"] += out
                if o.get("isSidechain") or "/subagents/" in f:
                    t["sub"] += out
                ts = o.get("timestamp")
                if ts:
                    t["first"] = min(t["first"] or ts, ts)
                    t["last"] = max(t["last"] or ts, ts)
    print("branch\trequests\tinput\tcache_write\tcache_read\toutput\tsubagent_output\tfirst\tlast")
    for b in branches:
        t = tot[b]
        print("\t".join(str(x) for x in (b, t["req"], t["inp"], t["cw"], t["cr"], t["out"], t["sub"], t["first"], t["last"])))

if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    main(sys.argv[1:])
