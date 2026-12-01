#!/usr/bin/env python3
"""S7 abuse: missing tool, non-zero exit, hang+cancel, huge output, binary
output, malformed lines, heavy ANSI, scope-excluded host."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s7lib.py")).read())
import sys

scenario = sys.argv[1] if len(sys.argv) > 1 else "missing"

if scenario == "missing":
    h = s5boot()  # no fake nxc at all
    smb_scan_xml(J + "/scan.xml")
    to_services(h); import_file(h, J + "/scan.xml")
    sel(h, 445)
    h.send(b"\x1bm", .7); h.send(ENTER, .6)
    show(h, 1, 24, "run submenu, nxc missing from PATH")
    h.quit()

elif scenario == "nonzero":
    h = s7boot()
    open(J + "/nonzero", "w").write("1")
    smb_scan_xml(J + "/scan.xml")
    to_services(h); import_file(h, J + "/scan.xml")
    sel(h, 445)
    h.send(b"\x1bm", .7); h.send(ENTER, .6); h.send(ENTER, 1.2); h.send(ENTER, 2.0)
    show(h, 1, 40, "after run with nonzero exit")
    h.send(b"\x1bJ", 1.2)
    show(h, 1, 40, "jobs panel, nonzero exit")
    h.quit()

elif scenario == "hang":
    h = s7boot()
    open(J + "/hang", "w").write("1")
    smb_scan_xml(J + "/scan.xml")
    to_services(h); import_file(h, J + "/scan.xml")
    sel(h, 445)
    h.send(b"\x1bm", .7); h.send(ENTER, .6); h.send(ENTER, 1.2); h.send(ENTER, 1.5)
    show(h, 1, 40, "run started, should be hanging")
    h.send(b"\x1bJ", 1.2)
    show(h, 1, 40, "jobs panel while hanging")
    # select the running row, then jobs.cancel = Delete key
    for x, y in h.find(r"running"):
        h.click(x, y, t=.5); break
    h.send(b"\x1b[3~", 1.2)  # Delete
    show(h, 1, 40, "after Delete (jobs.cancel) - confirm dialog")
    h.send(b"y", 1.2)  # hint says "Del or Y cancels"
    show(h, 1, 40, "after confirming cancel with y")
    time.sleep(0.5)
    ps = subprocess.run(["pgrep", "-af", "nxc"], capture_output=True, text=True).stdout
    print("nxc still running after confirmed cancel:", repr(ps))
    h.quit()
    time.sleep(0.3)
    ps2 = subprocess.run(["pgrep", "-af", "nxc"], capture_output=True, text=True).stdout
    print("nxc still running after app quit:", repr(ps2))

elif scenario == "huge":
    h = s7boot(rows=40, cols=130)
    open(J + "/huge", "w").write("1")
    smb_scan_xml(J + "/scan.xml")
    to_services(h); import_file(h, J + "/scan.xml")
    sel(h, 445)
    h.send(b"\x1bm", .7); h.send(ENTER, .6); h.send(ENTER, 1.2); h.send(ENTER, 1.5)
    t0 = time.time()
    # Poll for completion up to 60s
    done = False
    for _ in range(300):
        txt = "\n".join(h.lines())
        if "SMB ·" in txt or "job #" in txt.lower():
            done = True
            break
        h.pump(.2)
    print("huge output finished:", done, "elapsed", time.time() - t0)
    show(h, 1, 40, "after huge output run")
    h.send(b"\x1bJ", 1.2)
    show(h, 1, 40, "jobs panel, huge output")
    h.quit()

elif scenario == "binary":
    h = s7boot()
    open(J + "/binary", "w").write("1")
    smb_scan_xml(J + "/scan.xml")
    to_services(h); import_file(h, J + "/scan.xml")
    sel(h, 445)
    h.send(b"\x1bm", .7); h.send(ENTER, .6); h.send(ENTER, 1.2); h.send(ENTER, 2.0)
    show(h, 1, 40, "after run with binary bytes mixed in")
    h.send(b"\x1bJ", 1.2)
    show(h, 1, 40, "jobs panel, binary output")
    h.quit()

elif scenario == "malformed":
    h = s7boot()
    open(J + "/malformed", "w").write("1")
    smb_scan_xml(J + "/scan.xml")
    to_services(h); import_file(h, J + "/scan.xml")
    sel(h, 445)
    h.send(b"\x1bm", .7); h.send(ENTER, .6); h.send(ENTER, 1.2); h.send(ENTER, 2.0)
    show(h, 1, 40, "after run with malformed/garbage lines")
    h.send(b"\x1bJ", 1.2)
    show(h, 1, 40, "jobs panel, malformed output")
    h.quit()

elif scenario == "ansi":
    h = s7boot()
    open(J + "/ansi", "w").write("1")
    smb_scan_xml(J + "/scan.xml")
    to_services(h); import_file(h, J + "/scan.xml")
    sel(h, 445)
    h.send(b"\x1bm", .7); h.send(ENTER, .6); h.send(ENTER, 1.2); h.send(ENTER, 2.0)
    show(h, 1, 40, "after run with heavy ANSI in banner")
    h.quit()

elif scenario == "scope":
    h = s7boot(scope='[[include]]\nhost = "10.99.99.99"\n')  # 127.0.0.1 NOT in scope
    smb_scan_xml(J + "/scan.xml")
    to_services(h); import_file(h, J + "/scan.xml")
    sel(h, 445)
    h.send(b"\x1bm", .7); h.send(ENTER, .6)
    show(h, 1, 40, "run submenu, host out of scope")
    for x, y in h.find("host info"):
        h.click(x + 1, y, t=1.0); break
    show(h, 1, 40, "after clicking host info, out of scope")
    h.send(b"\t", .4); h.send(ENTER, 1.2)  # Tab to "Run anyway", Enter
    show(h, 1, 40, "after confirming Run anyway (out of scope)")
    h.send(b"\x1bJ", 1.0)
    show(h, 1, 20, "jobs panel after scope override run")
    h.quit()

else:
    print("unknown scenario", scenario)
