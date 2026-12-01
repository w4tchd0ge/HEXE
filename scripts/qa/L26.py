exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
FX = ROOT + "/target/qa/fx/"
h = s5boot(24, 80)
to_services(h); import_file(h, FX+"scan.gnmap"); show(h,1,24,"gnmap")
h.send(DOWN,.3); h.send(DOWN,.3); show(h,3,24,"svc")
h.quit()
