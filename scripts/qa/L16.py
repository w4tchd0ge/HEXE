exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
FX = ROOT + "/target/qa/fx/"
A = ROOT + "/crates/hexe-core/tests/fixtures/assets/"
h = s5boot(rows, cols)
to_services(h)
for f in (FX+"real.xml", FX+"real_v6.xml", A+"scan1.xml", A+"scan2.xml"):
    import_file(h, f)
show(h,1,rows,"all imported")
h.clickt(r"\bclosed\b", ymin=3, t=.6); show(h,1,rows,"click closed chip"); 
h.clickt(r"\bclosed\b", ymin=3, t=.6)
h.clickt(r"\bopen\b", ymin=3, t=.6); show(h,1,rows,"click open chip")
h.clickt(r"\bopen\b", ymin=3, t=.6)
h.clickt(r"\bscope\b", ymin=3, t=.6); show(h,1,rows,"click scope chip")
h.clickt(r"\bscope\b", ymin=3, t=.6)
h.send(b"/", .4); h.paste(b"zzzznomatch", .4); h.send(ENTER,.4); show(h,1,rows,"filter no match")
h.send(b"\x1b",.3)
h.send(b"/", .4); h.paste(b"nginx", .4); h.send(ENTER,.4); show(h,1,rows,"filter nginx")
h.send(b"/", .4); h.send(b"\x15",.2); h.paste(b"2001", .4); h.send(ENTER,.4); show(h,1,rows,"filter 2001")
h.quit()
