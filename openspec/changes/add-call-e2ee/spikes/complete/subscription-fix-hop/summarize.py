#!/usr/bin/env python3
"""Summarize results/*.jsonl of the relay-hop check as counts. No rates."""
import glob, json, os, sys

d = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "results")
TRACKS = ["catalog.json", "video", "audio", "bridge.tracks"]
for path in sorted(glob.glob(os.path.join(d, "*.jsonl"))):
    rows = [json.loads(l) for l in open(path) if l.strip()]
    label = os.path.basename(path)[:-6]
    ok = [r for r in rows if "error" not in r]
    print(f"\n## {label}: {len(rows)} joins, {len(rows) - len(ok)} errored, browser {sorted({r.get('browserVersion') for r in ok})}")
    print("| # | reader sent | relay received | relay opened | publisher received | catalog | video | audio | manifest | group callback before start() callback (fixed build only) | oldest group delivered c/v/a | hold |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    walked = 0
    for r in rows:
        if "error" in r:
            print(f"| {r['i']} | ERROR {r['error'].splitlines()[0][:120]} |")
            continue
        t = r["perTrack"]
        f = lambda n: t.get(n, {}).get("fetches", 0)
        pub = sum(r["publisherReceived"].values())
        raced = [g["track"] for g in r.get("gated", []) if g.get("groupFirst")]
        oldest = "/".join("yes" if any(x.split(":")[0] in ("300", "300000") and x.endswith(":1") for x in r["delivered"].get(n, [])) else "no" for n in TRACKS[:3])
        walked += r["readerSent"] > 0
        extra = f" after resume: {json.dumps(r['afterResume'])}" if "afterResume" in r else ""
        print(f"| {r['i']} | {r['readerSent']} | {r['relay']['received']} | {r['relay']['opened']} | {pub} | {f('catalog.json')} | {f('video')} | {f('audio')} | {f('bridge.tracks')} | {', '.join(raced) if r['variant'] == 'after' else 'n/a'} | {oldest} | {r['holdReceipt']}{extra} |")
    sent = [r["readerSent"] for r in ok]
    print(f"joins with at least one FETCH: {walked} of {len(ok)}; total FETCH sent by the reader: {sum(sent)}; relay received {sum(r['relay']['received'] for r in ok)}, opened {sum(r['relay']['opened'] for r in ok)}; publisher received {sum(sum(r['publisherReceived'].values()) for r in ok)}")
    if ok and ok[0]["variant"] == "after":
        n = sum(1 for r in ok if any(g.get("groupFirst") for g in r.get("gated", [])))
        print(f"joins where, on at least one subscription, runGroup was entered for the first group before the start() promise resolved (observed callback order, whole ms, equal times count as no): {n} of {len(ok)}")
    errs = [e for r in ok for e in r.get("errors", [])]
    refused = {}
    for r in ok:
        for e in r.get("refused", []):
            k = f"{e['kind']}:{e.get('result', e.get('cause', e.get('error', '')))}"
            refused[k] = refused.get(k, 0) + 1
    print(f"page errors: {len(errs)} {errs[:3]}; bridge refusals: {refused}")
