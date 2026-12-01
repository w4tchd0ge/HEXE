#!/usr/bin/env python3
"""EG5 Apprentice: call get_entity with old- and new-style node refs over the loopback MCP server.
usage: eg5_mcp.py [port] -> prints each result's size, isError, a short head, and whether a planted
note marker (SECRETNOTE) or raw bytes leak."""
import json, os, socket, sys

port = int(sys.argv[1]) if len(sys.argv) > 1 else 8072
s = socket.create_connection(("127.0.0.1", port), timeout=15)
f = s.makefile("rwb")
n = [0]


def call(method, params=None, notify=False):
    msg = {"jsonrpc": "2.0", "method": method}
    if params is not None:
        msg["params"] = params
    if not notify:
        n[0] += 1
        msg["id"] = n[0]
    f.write((json.dumps(msg) + "\n").encode()); f.flush()
    if notify:
        return None
    return json.loads(f.readline())


print(call("initialize", {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "qa", "version": "0"}})["result"].get("serverInfo"))
call("notifications/initialized", notify=True)
tools = call("tools/list")["result"]["tools"]
print("tools:", [t["name"] for t in tools])
refs = sys.argv[2:] or [
    "host:localhost", "host:127.0.0.1", "service:localhost:18901", "service:127.0.0.1:18901", "service:localhost:22",
    "endpoint:http://localhost:18901/other", "endpoint:http://localhost:18901/api/v1/users/42",
    "endpoint:GET http://localhost:18901/other", "endpoint:get http://localhost:18901/x",
    "endpoint:DELETE http://localhost:18901/api/v1/users/42", "param:id", "param:q",
    "finding:F-1", "request:1", "cookie:sid", "host:nosuch.invalid", "endpoint:GET nonsense", "",
    "host:" + "a" * 5000, "endpoint:‮GET http://x/\x1b[2J",
]
leak = False
for r in refs:
    res = call("tools/call", {"name": "get_entity", "arguments": {"node": r}})
    if "error" in res:
        print("%-55s RPC-ERROR %s" % (r[:55], res["error"].get("message", "")[:80]))
        continue
    body = res["result"]
    text = "".join(c.get("text", "") for c in body.get("content", []))
    full = json.dumps(body, ensure_ascii=False)
    if "SECRETNOTE" in full:
        leak = True
    head = text.replace("\n", " ")[:150]
    print("%-55s err=%s len=%d/%d %s" % (r[:55], body.get("isError"), len(text), len(full), head))
    if os.environ.get("FULL") and r in os.environ["FULL"].split("|"):
        print(json.dumps(body, indent=1, ensure_ascii=False)[:6000])
q = call("tools/call", {"name": "query_history", "arguments": {}})
qt = json.dumps(q["result"], ensure_ascii=False)
leak = leak or "SECRETNOTE" in qt
print("query_history len", len(qt))
print("NOTE LEAK:", leak)
