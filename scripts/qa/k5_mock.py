#!/usr/bin/env python3
"""Standalone mock interactsh server for the K5 harness (loopback only).
usage: k5_mock.py PORT [TOKEN]
Protocol: POST /register, GET /poll, POST /deregister (RSA-OAEP-SHA256 wrapped
AES-256 key, AES-256-CTR entries, base64(iv||ct)).
Control (QA only): POST /_hit {"id":"<payload id, >=20 chars>","interaction":{...}}
  -> queue a hit for the client whose correlation id is id[:20]
GET /_stats -> {"clients":n,"registrations":n,"deregistrations":n,"polls":n}
POST /_restart forgets all clients; POST /_down?on=1 answers 503 to everything."""
import sys, json, base64, os, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs
from cryptography.hazmat.primitives import serialization, hashes
from cryptography.hazmat.primitives.asymmetric import padding
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
L = threading.Lock(); CL = {}; ST = {"requests": 0, "registrations": 0, "deregistrations": 0, "polls": 0}; DOWN = [False]; TOKEN = sys.argv[2] if len(sys.argv) > 2 else None
def enc(key, plain):
    iv = os.urandom(16); c = Cipher(algorithms.AES(key), modes.CTR(iv)).encryptor()
    return base64.b64encode(iv + c.update(plain) + c.finalize()).decode()
class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"
    def log_message(s, *a): pass
    def out(s, code, obj):
        b = json.dumps(obj).encode(); s.send_response(code); s.send_header("Content-Type", "application/json"); s.send_header("Content-Length", str(len(b))); s.end_headers(); s.wfile.write(b)
    def body(s):
        n = int(s.headers.get("Content-Length") or 0); return s.rfile.read(n) if n else b""
    def go(s):
        u = urlparse(s.path); q = parse_qs(u.query); b = s.body(); p = u.path
        if p == "/_stats":
            with L: return s.out(200, dict(ST, clients=len(CL)))
        if p == "/_restart":
            with L: CL.clear()
            return s.out(200, {})
        if p == "/_down":
            DOWN[0] = q.get("on", ["1"])[0] == "1"; return s.out(200, {})
        if p == "/_hit":
            r = json.loads(b); i = r["id"]
            with L:
                c = CL.get(i[:20])
                if not c: return s.out(404, {"error": "no client"})
                it = dict(r["interaction"]); it["unique-id"] = i[:33]; it["full-id"] = r.get("full", i)
                c["pending"].append(it)
            return s.out(200, {})
        with L: ST["requests"] += 1
        if DOWN[0]: return s.out(503, {"error": "down"})
        if TOKEN and s.headers.get("Authorization") != TOKEN: return s.out(401, {"error": "unauthorized"})
        if p == "/register" and s.command == "POST":
            r = json.loads(b); corr = r["correlation-id"]
            with L:
                if corr in CL: return s.out(400, {"error": "correlation-id provided already exists"})
                pub = serialization.load_der_public_key(serialization.load_pem_public_key(base64.b64decode(r["public-key"])).public_bytes(serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo)) if False else serialization.load_pem_public_key(base64.b64decode(r["public-key"]))
                aes = os.urandom(32)
                w = base64.b64encode(pub.encrypt(aes, padding.OAEP(mgf=padding.MGF1(hashes.SHA256()), algorithm=hashes.SHA256(), label=None))).decode()
                CL[corr] = dict(secret=r["secret-key"], aes=aes, wrapped=w, pending=[]); ST["registrations"] += 1
            return s.out(200, {"message": "registration successful"})
        if p == "/poll":
            with L:
                ST["polls"] += 1; c = CL.get(q.get("id", [""])[0])
                if not c: return s.out(400, {"error": "could not get interactions: could not get correlation-id from cache"})
                if c["secret"] != q.get("secret", [""])[0]: return s.out(400, {"error": "invalid secret key passed for user"})
                data = [enc(c["aes"], json.dumps(x).encode()) for x in c["pending"]]; c["pending"].clear()
                return s.out(200, {"data": data, "extra": None, "aes_key": c["wrapped"], "tld_data": None})
        if p == "/deregister":
            r = json.loads(b)
            with L:
                c = CL.get(r.get("correlation-id"))
                if c and c["secret"] == r.get("secret-key"): del CL[r["correlation-id"]]; ST["deregistrations"] += 1; return s.out(200, {"message": "ok"})
            return s.out(400, {"error": "could not deregister"})
        s.out(404, {"error": "not found"})
    do_GET = do_POST = go
ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
