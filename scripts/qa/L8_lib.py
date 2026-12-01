"""L8 (ffuf JSON import, Import scan prompt) QA helpers. Fake tools only, 127.0.0.1 only."""
import os, json, gzip, sqlite3, glob
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s5lib.py")).read())

CANARIES = ["CANARY_BEARER_aa11", "CANARY_PROXYAUTH_bb22", "CANARY_XSESS_cc33", "CANARY_PRIVTOK_dd44",
            "CANARY_QUOTEDHDR_ee55", "CANARY_COOKIE_ff66", "CANARY_PASS_gg77", "CANARY_QKEY_hh88", "CANARY_URLPW_ii99",
            "CANARY_XAPI_jj00", "CANARY_LONGH_kk11"]


def hit(url, status=200, length=10):
    return {"input": {"FUZZ": "YQ=="}, "position": 1, "status": status, "length": length, "words": 2, "lines": 1,
            "content-type": "text/html", "redirectlocation": "", "scraper": {}, "duration": 1000, "resultfile": "", "url": url, "host": url.split("/")[2]}


def ffuf_json(path, cmd, urls, extra=None):
    d = {"commandline": cmd, "time": "2026-11-09T10:00:00Z", "results": [hit(u) for u in urls],
         "config": {"headers": {"X-Leak": "CANARY_CONFIG_zz"}}}
    d.update(extra or {})
    open(path, "w").write(json.dumps(d))


def l8boot(rows=24, cols=80, scope='[[include]]\nhost = "127.0.0.1"\n', cfg_extra="", env=None):
    return s5boot(rows, cols, scope=scope, cfg_extra=cfg_extra, env=env)


def prompt_import(h, text, t=1.5):
    h.send(b"i", .5); h.paste(text.encode(), .3); h.send(ENTER, t)


def scan_db_bytes():
    """All bytes of every file under J/data (db, WAL, blobs)."""
    out = b""
    for f in glob.glob(J + "/data/**/*", recursive=True):
        if os.path.isfile(f):
            try: out += open(f, "rb").read()
            except Exception: pass
    return out
