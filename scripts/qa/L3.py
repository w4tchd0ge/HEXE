exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
FX = ROOT + "/target/qa/fx/"
h = s5boot(24, 80)
to_services(h)
import_file(h, FX + "real.xml")
h.send(b"i", .5); show(h,1,24,"prompt"); h.paste((FX+"real.xml").encode(), .3); show(h,1,24,"typed")
h.send(ENTER, .3); show(h,20,24,"t+0.3");
h.pump(1); show(h,20,24,"t+1.3"); 
h.send(b"\x1b[C",.3); h.send(DOWN,.3);
show(h,1,24,"detail")
h.quit()
