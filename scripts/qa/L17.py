exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
FX = ROOT + "/target/qa/fx/"
A = ROOT + "/crates/hexe-core/tests/fixtures/assets/"
h = s5boot(rows, cols)
to_services(h)
for f in (FX+"real.xml", A+"scan1.xml"):
    import_file(h, f)
h.send(b"/", .4); h.paste(b"nginx", .4); h.send(ENTER,.4); show(h,1,10,"filter nginx")
h.send(b"x", .4)
sel(h, 443); show(h,1,rows,"443 selected")
h.send(b"\x1b[D",.3); h.send(b"\x1b[A",.3); h.send(b"\x1b[A",.3)
show(h,1,rows,"host selected")
h.quit()
