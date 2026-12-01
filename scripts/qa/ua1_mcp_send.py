#!/usr/bin/env python3
"""UA1 QA: loopback MCP client that queues a pending Tier-2 send (POST with a long body).
Usage: ua1_mcp_send.py <port> <shop_port> [hold_seconds]"""
import json, socket, sys, time
port, shop = int(sys.argv[1]), int(sys.argv[2])
hold = float(sys.argv[3]) if len(sys.argv) > 3 else 120
s = socket.create_connection(("127.0.0.1", port))
f = s.makefile("rw", newline="\n")


def rpc(i, m, p=None):
    f.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": m, "params": p or {}}) + "\n")
    f.flush()
    return f.readline()


print(rpc(1, "initialize", {"protocolVersion": "2024-11-05", "capabilities": {},
                            "clientInfo": {"name": "qa", "version": "0"}})[:200])
f.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
f.flush()
print(rpc(2, "tools/list")[:300])
body = "\n".join(f"line{i}=value{i}" for i in range(30))
args = {"method": "POST", "url": f"http://127.0.0.1:{shop}/api/v1/cart",
        "headers": [{"name": k, "value": v} for k, v in
                    [("Content-Type", "text/plain"), ("Cookie", "sid=secret-qa"),
                     ("X-A", "1"), ("X-B", "2"), ("X-C", "3")]],
        "body": body}
print(rpc(3, "tools/call", {"name": "send_request", "arguments": args})[:400], flush=True)
time.sleep(hold)
