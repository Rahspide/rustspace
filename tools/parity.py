#!/usr/bin/env python3
"""Parity harness: compare MCP search results against an explicitly captured baseline.

  capture --endpoint URL --out FILE [--queries FILE] [--limit 10]
      Write a baseline: per query the top-N skill names, scores and latency.

  compare --baseline FILE --endpoint URL --report FILE [--history-dir DIR]
          [--keep 30]
      Replay the baseline queries, score top-1/top-3/top-10 agreement and
      latency, write FILE (.md) plus FILE.json. With --history-dir also write
      reports/parity-<ts>.md and prune to the newest --keep pairs.

Exit codes (compare): 0 = compared and within thresholds, 1 = regression
(overall top-3 or top-10 below 0.40), 2 = inconclusive (endpoint down or fewer
than half the queries answered — not a parity verdict). capture: 0 = complete,
2 = some queries failed (still written, with an "error" per failed query).

Stdlib only.
"""
import argparse
import json
import statistics
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_QUERIES = HERE.parent / "fixtures" / "demo-queries.txt"
HEADERS = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
PROTOCOL = "2024-11-05"
TOP3_MIN, TOP10_MIN = 0.40, 0.40


# ---------------------------------------------------------------------------
# MCP client
# ---------------------------------------------------------------------------


class McpError(Exception):
    pass


class Mcp:
    """Minimal streamable-HTTP MCP client: initialize + search_skills."""

    def __init__(self, endpoint, timeout=90, retries=3, backoff=3.0):
        self.endpoint = endpoint
        self.timeout = timeout
        self.retries = retries
        self.backoff = backoff
        self.sid = None
        self._id = 0

    def _post(self, body, sid=None):
        headers = dict(HEADERS)
        if sid:
            headers["Mcp-Session-Id"] = sid
        req = urllib.request.Request(
            self.endpoint, data=json.dumps(body).encode(), headers=headers, method="POST"
        )
        return urllib.request.urlopen(req, timeout=self.timeout)

    @staticmethod
    def _messages(raw, want_id):
        """JSON body or SSE stream -> the JSON-RPC message(s) it carries."""
        text = raw.decode("utf-8", "replace").strip()
        if not text:
            return []
        if not text.startswith(("event:", "data:", ":")):
            try:
                return [json.loads(text)]
            except json.JSONDecodeError:
                pass
        out = []
        for line in text.splitlines():
            line = line.strip()
            if not line.startswith("data:"):
                continue
            payload = line[5:].strip()
            if not payload or payload == "[DONE]":
                continue
            try:
                out.append(json.loads(payload))
            except json.JSONDecodeError:
                continue
        if not out and want_id is None:
            raise McpError(f"unparseable response: {text[:200]!r}")
        return out

    def _rpc(self, body, sid=None):
        want = body.get("id")
        resp = self._post(body, sid)
        new_sid = resp.headers.get("mcp-session-id")
        raw = resp.read()
        for msg in self._messages(raw, want):
            if want is None or msg.get("id") == want:
                if "error" in msg:
                    raise McpError(f"jsonrpc error: {msg['error']}")
                return msg, new_sid
        raise McpError(f"no reply for id={want}: {raw[:200]!r}")

    def _new_id(self):
        self._id += 1
        return self._id

    def session(self):
        msg, sid = self._rpc(
            {
                "jsonrpc": "2.0",
                "id": self._new_id(),
                "method": "initialize",
                "params": {
                    "protocolVersion": PROTOCOL,
                    "capabilities": {},
                    "clientInfo": {"name": "parity", "version": "1"},
                },
            }
        )
        server = (msg.get("result") or {}).get("serverInfo", {})
        self.sid = sid or self.sid
        try:
            self._post({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}, self.sid)
        except Exception:
            pass  # some servers answer 202 with no body; SSE servers may hold it open
        return server

    def _call(self, query, limit):
        if not self.sid:
            self.session()
        started = time.time()
        msg, _ = self._rpc(
            {
                "jsonrpc": "2.0",
                "id": self._new_id(),
                "method": "tools/call",
                "params": {"name": "search_skills", "arguments": {"query": query, "limit": limit}},
            },
            self.sid,
        )
        latency = round((time.time() - started) * 1000)
        content = (msg.get("result") or {}).get("content") or []
        if not content:
            raise McpError("empty result content")
        payload = json.loads(content[0]["text"])
        results = [
            {"name": str(r.get("name", "")), "score": round(float(r.get("score") or 0), 4)}
            for r in payload.get("results", [])
        ]
        return results, latency

    def search(self, query, limit=10):
        """Search with retries; a restarting server gets a fresh session."""
        last = None
        for attempt in range(self.retries):
            try:
                return self._call(query, limit)
            except Exception as exc:  # transport, 5xx, session expiry, restart
                last = exc
                self.sid = None
                if attempt + 1 < self.retries:
                    time.sleep(self.backoff * (attempt + 1))
        raise McpError(f"{type(last).__name__}: {last}")


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def load_queries(path):
    lines = [ln.strip() for ln in Path(path).read_text(encoding="utf-8").splitlines()]
    return [ln for ln in lines if ln and not ln.startswith("#")]


def names_of(entry, limit):
    out = []
    for item in (entry.get("results") or [])[:limit]:
        if isinstance(item, dict):
            out.append(item.get("name", ""))
        elif isinstance(item, (list, tuple)) and item:
            out.append(item[0])
    return out


def p90(values):
    if not values:
        return 0
    ordered = sorted(values)
    idx = min(len(ordered) - 1, int(round(0.9 * (len(ordered) - 1))))
    return ordered[idx]


def overlap(base, live):
    base = [n for n in base if n]
    if not base:
        return 1.0  # nothing expected, nothing to lose
    return len({n for n in base} & {n for n in live if n}) / len(set(base))


def utc_stamp():
    return datetime.now().strftime("%Y%m%dT%H%M%S")


# ---------------------------------------------------------------------------
# capture
# ---------------------------------------------------------------------------


def cmd_capture(args):
    queries = load_queries(args.queries)
    if not queries:
        print(f"no queries in {args.queries}", file=sys.stderr)
        return 2
    mcp = Mcp(args.endpoint)
    server = mcp.session()
    print(f"endpoint {args.endpoint}  server {server.get('name')} {server.get('version')}")
    rows = []
    for query in queries:
        try:
            results, latency = mcp.search(query, args.limit)
            rows.append({"query": query, "latency_ms": latency, "results": results})
            top = results[0]["name"] if results else "-"
            print(f"{query!r:52} {latency:6d} ms  n={len(results):2d}  top={top}")
        except McpError as exc:
            rows.append({"query": query, "error": str(exc)})
            print(f"{query!r:52} ERROR {exc}")
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(
        json.dumps(
            {
                "captured_at": datetime.now().astimezone().isoformat(timespec="seconds"),
                "endpoint": args.endpoint,
                "limit": args.limit,
                "queries": rows,
            },
            ensure_ascii=False,
            indent=1,
        ),
        encoding="utf-8",
    )
    ok = [r for r in rows if "results" in r]
    lat = [r["latency_ms"] for r in ok]
    print(
        f"\nwrote {out}: {len(ok)}/{len(rows)} queries, "
        f"median {statistics.median(lat) if lat else 0:.0f} ms, p90 {p90(lat)} ms"
    )
    return 0 if len(ok) == len(rows) else 2


# ---------------------------------------------------------------------------
# compare
# ---------------------------------------------------------------------------


def cmd_compare(args):
    baseline = json.loads(Path(args.baseline).read_text(encoding="utf-8"))
    queries = baseline.get("queries", [])
    if not queries:
        print(f"baseline {args.baseline} has no queries", file=sys.stderr)
        return 2

    mcp = Mcp(args.endpoint)
    rows, errors, latencies = [], [], []
    for entry in queries:
        query = entry["query"]
        row = {"query": query, "base_ms": entry.get("latency_ms")}
        try:
            results, latency = mcp.search(query, baseline.get("limit", 10))
            row.update(
                ok=True,
                latency_ms=latency,
                top1=1.0 if names_of(entry, 1) == names_of({"results": results}, 1) else 0.0,
                top3=overlap(names_of(entry, 3), names_of({"results": results}, 3)),
                top10=overlap(names_of(entry, 10), names_of({"results": results}, 10)),
                top=results[0]["name"] if results else None,
                base_top=(names_of(entry, 1) or [None])[0],
                n=len(results),
            )
            latencies.append(latency)
        except McpError as exc:
            row.update(ok=False, error=str(exc), top1=0.0, top3=0.0, top10=0.0)
            errors.append((query, str(exc)))
        rows.append(row)

    answered = [r for r in rows if r.get("ok")]
    overall = {
        "queries": len(rows),
        "answered": len(answered),
        "top1": sum(r["top1"] for r in rows) / len(rows),
        "top3": sum(r["top3"] for r in rows) / len(rows),
        "top10": sum(r["top10"] for r in rows) / len(rows),
        "median_ms": statistics.median(latencies) if latencies else 0,
        "p90_ms": p90(latencies),
    }
    if not answered:
        verdict, code = "inconclusive: endpoint answered nothing", 2
    elif len(answered) < len(rows) / 2:
        verdict, code = f"inconclusive: only {len(answered)}/{len(rows)} answered", 2
    elif overall["top3"] < TOP3_MIN or overall["top10"] < TOP10_MIN:
        low = [
            f"{label} {overall[key]:.1%}"
            for label, key, floor in (("top-3", "top3", TOP3_MIN), ("top-10", "top10", TOP10_MIN))
            if overall[key] < floor
        ]
        verdict, code = f"REGRESSION: {', '.join(low)} below {TOP3_MIN:.0%}", 1
    else:
        verdict, code = "pass: within thresholds", 0

    stamp = datetime.now().astimezone().isoformat(timespec="seconds")
    report = render_report(args, baseline, rows, overall, verdict, stamp)
    payload = {
        "when": stamp,
        "endpoint": args.endpoint,
        "baseline": args.baseline,
        "baseline_captured_at": baseline.get("captured_at"),
        "limit": baseline.get("limit", 10),
        "verdict": verdict,
        "overall": overall,
        "queries": rows,
    }
    write_report(Path(args.report), report, payload)
    if args.history_dir:
        hist = Path(args.history_dir)
        hist.mkdir(parents=True, exist_ok=True)
        write_report(hist / f"parity-{utc_stamp()}.md", report, payload)
        prune(hist, args.keep)
    print(
        f"top-1 {overall['top1']:.1%}  top-3 {overall['top3']:.1%}  "
        f"top-10 {overall['top10']:.1%}  median {overall['median_ms']:.0f} ms  "
        f"p90 {overall['p90_ms']} ms  n={overall['answered']}/{overall['queries']}"
    )
    print(verdict)
    return code


def render_report(args, baseline, rows, overall, verdict, stamp):
    lines = [
        "# Skill search parity",
        "",
        f"- when: {stamp}",
        f"- endpoint: `{args.endpoint}`",
        f"- baseline: `{args.baseline}` (captured {baseline.get('captured_at', '?')}",
        f"  from `{baseline.get('endpoint', '?')}`)",
        f"- verdict: **{verdict}**",
        f"- overall: top-1 {overall['top1']:.1%}, top-3 {overall['top3']:.1%}, "
        f"top-10 {overall['top10']:.1%}; latency median {overall['median_ms']:.0f} ms, "
        f"p90 {overall['p90_ms']} ms; answered {overall['answered']}/{overall['queries']}",
        "",
        "| query | top-1 | top-3 | top-10 | base ms | live ms | top result |",
        "|---|---:|---:|---:|---:|---:|---|",
    ]
    for row in rows:
        if not row.get("ok"):
            lines.append(f"| {row['query']} | err | err | err | {row.get('base_ms') or '-'} | - | {row['error'][:60]} |")
            continue
        flag = "" if row["top1"] and row["top3"] >= 0.66 else " !"
        lines.append(
            f"| {row['query']} | {row['top1']:.0%}{flag} | {row['top3']:.0%} | {row['top10']:.0%} "
            f"| {row.get('base_ms') or '-'} | {row['latency_ms']} | {row.get('top') or '-'} |"
        )
    lines.append("")
    if any(not r.get("ok") for r in rows):
        lines.append("Failed queries: " + ", ".join(r["query"] for r in rows if not r.get("ok")))
        lines.append("")
    lines.append(
        f"Thresholds: overall top-3 ≥ {TOP3_MIN:.0%} and top-10 ≥ {TOP10_MIN:.0%}. "
        "`!` marks a query whose top hit changed."
    )
    return "\n".join(lines) + "\n"


def write_report(path, text, payload):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    path.with_suffix(".json").write_text(
        json.dumps(payload, indent=1, ensure_ascii=False), encoding="utf-8"
    )


def prune(hist, keep):
    reports = sorted(hist.glob("parity-*.md"))
    for old in reports[:-keep] if keep > 0 else []:
        old.unlink(missing_ok=True)
        old.with_suffix(".json").unlink(missing_ok=True)


# ---------------------------------------------------------------------------
# judged
# ---------------------------------------------------------------------------

def cmd_judged(args):
    golden = json.loads(Path(args.golden).read_text(encoding="utf-8"))
    entries = golden.get("queries", [])
    if not entries or not any(not e.get("no_relevant") for e in entries):
        print(f"golden {args.golden} has no scored queries", file=sys.stderr)
        return 2
    mcp = Mcp(args.endpoint)
    rows, excluded, latencies = [], [], []
    for entry in entries:
        query = entry["query"]
        row = {"query": query, "ok": False, "hits": 0, "unjudged": [],
               "top": None, "latency_ms": None, "truth": []}
        try:
            results, latency = mcp.search(query, 10)
            ids = [r["name"] for r in results[:10]]
            truth = {c["skill_id"]: c["relevant"] for c in entry["candidates"]}
            row.update(ok=True, latency_ms=latency, top=ids[0] if ids else None,
                       truth=[bool(truth.get(name, False)) for name in ids],
                       unjudged=[name for name in ids if name not in truth])
            row["hits"] = sum(row["truth"])
        except McpError as exc:
            row["error"] = str(exc)
        if entry.get("no_relevant"):
            excluded.append(row)
        else:
            rows.append(row)
            if row["ok"]:
                latencies.append(row["latency_ms"])

    n = len(rows)
    overall = {"scored": n, "excluded": len(excluded),
               "answered": sum(r["ok"] for r in rows),
               "median_ms": statistics.median(latencies) if latencies else 0,
               "p90_ms": p90(latencies)}
    for k in (1, 3, 10):
        overall[f"p{k}"] = 100 * sum(sum(r["truth"][:k]) / k for r in rows) / n
        overall[f"h{k}"] = 100 * sum(any(r["truth"][:k]) for r in rows) / n
    unjudged = [name for row in rows for name in row["unjudged"]]
    thresholds = {"p1": args.min_p1, "p3": args.min_p3,
                  "p10": args.min_p10, "h10": args.min_h10}
    low = [f"{key.upper()} {overall[key]:.2f} < {floor:g}"
           for key, floor in thresholds.items() if overall[key] < floor]
    if overall["answered"] < n / 2:
        verdict, code = f"inconclusive: only {overall['answered']}/{n} answered", 2
    elif unjudged:
        verdict, code = f"inconclusive: {len(unjudged)} unjudged candidate(s), extend the pool", 2
    elif low:
        verdict, code = "REGRESSION: " + ", ".join(low), 1
    else:
        verdict, code = "pass", 0
    stamp = datetime.now().astimezone().isoformat(timespec="seconds")
    rows.sort(key=lambda r: (r["ok"], r["hits"], -len(r["unjudged"]), r["query"]))
    metrics = "  ".join(f"{key.upper()} {overall[key]:.2f}%" for key in ("p1", "p3", "p10", "h1", "h3", "h10"))
    def cell(value):
        return str(value).replace("|", "\\|").replace("\n", " ")
    lines = ["# Judged skill search parity", "", f"- when: {stamp}",
             f"- endpoint: `{args.endpoint}`", f"- baseline: `{args.golden}` (captured {golden.get('captured_at', '?')})",
             f"- scored: {n}; answered: {overall['answered']}; excluded no_relevant: {len(excluded)}",
             "- no_relevant queries: " + (", ".join(cell(r["query"]) for r in excluded) or "none"),
             "- unjudged IDs: " + (", ".join(cell(x) for x in sorted(set(unjudged))) or "none"),
             f"- metrics: {metrics}",
             f"- latency: median {overall['median_ms']:.0f} ms; p90 {overall['p90_ms']} ms",
             "- thresholds: " + ", ".join(f"{key.upper()} ≥ {value:g}%" for key, value in thresholds.items()),
             f"- verdict: **{verdict}**", "", "| query | hits in top-10 | unjudged | latency ms | top result |",
             "|---|---:|---|---:|---|"]
    for r in rows:
        lines.append(f"| {cell(r['query'])} | {r['hits'] if r['ok'] else 'error'} | {cell(', '.join(r['unjudged'])) or '-'} | {r['latency_ms'] if r['ok'] else '-'} | {cell(r.get('top') or r.get('error') or '-')} |")
    payload = {"when": stamp, "endpoint": args.endpoint, "baseline": args.golden,
               "baseline_captured_at": golden.get("captured_at"), "verdict": verdict,
               "thresholds": thresholds, "overall": overall, "unjudged_ids": sorted(set(unjudged)),
               "unjudged_count": len(unjudged), "queries": rows, "excluded": excluded}
    report = "\n".join(lines) + "\n"
    write_report(Path(args.report), report, payload)
    if args.history_dir:
        hist = Path(args.history_dir)
        hist.mkdir(parents=True, exist_ok=True)
        write_report(hist / f"parity-{utc_stamp()}.md", report, payload)
        prune(hist, args.keep)
    print(f"{metrics}  median {overall['median_ms']:.0f} ms  p90 {overall['p90_ms']} ms  n={overall['answered']}/{n}  unjudged={len(unjudged)}")
    print(verdict)
    return code

# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def main(argv=None):
    ap = argparse.ArgumentParser(description="Parity harness for the SkillRouter.")
    sub = ap.add_subparsers(dest="cmd", required=True)

    cap = sub.add_parser("capture", help="write a baseline from an endpoint")
    cap.add_argument("--endpoint", required=True)
    cap.add_argument("--out", required=True)
    cap.add_argument("--queries", default=str(DEFAULT_QUERIES))
    cap.add_argument("--limit", type=int, default=10)
    cap.set_defaults(func=cmd_capture)

    cmp_ = sub.add_parser("compare", help="replay a baseline against an endpoint")
    cmp_.add_argument("--baseline", required=True)
    cmp_.add_argument("--endpoint", required=True)
    cmp_.add_argument("--report", required=True, help="markdown report; .json is written beside it")
    cmp_.add_argument("--history-dir", help="also write parity-<ts>.md here and prune")
    cmp_.add_argument("--keep", type=int, default=30)
    cmp_.set_defaults(func=cmd_compare)

    judged = sub.add_parser("judged", help="score results against the judged golden pool")
    judged.add_argument("--golden", required=True)
    judged.add_argument("--endpoint", required=True)
    judged.add_argument("--report", required=True)
    judged.add_argument("--history-dir")
    judged.add_argument("--keep", type=int, default=30)
    for metric, default in (("p1", 74), ("p3", 56), ("p10", 31), ("h10", 98)):
        judged.add_argument(f"--min-{metric}", type=float, default=default)
    judged.set_defaults(func=cmd_judged)

    args = ap.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
