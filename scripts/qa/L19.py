exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "s5lib.py")).read())
cols = int(os.environ.get("COLS", "80")); rows = int(os.environ.get("ROWS", "24"))
PORT = freeport(); srv = serve(PORT)
mode = sys.argv[1]
fresh(); os.makedirs(J + "/data/projects/default", exist_ok=True)
open(J + "/data/projects/default/scope.toml", "w").write('[[include]]\nhost = "127.0.0.1"\n[[include]]\nhost = "localhost"\n')
p = freeport()
cfg = '[proxy]\nlisten = "127.0.0.1:%d"\n' % p
if mode == "missingfile": cfg += '[wordlists]\ncommon = "%s/nope.txt"\n' % J
if mode == "dir": cfg += '[wordlists]\ncommon = "%s"\n' % J
if mode == "tilde": cfg += '[wordlists]\ncommon = "~/wl.txt"\n'; open(J+"/home/wl.txt","w").write("a\n")
write_cfg(cfg)
h = H(rows, cols); 
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml"); sel(h, PORT)
h.send(b"\x1bm", .8); h.send(ENTER, .8); show(h, 4, 12, "submenu")
h.send(ENTER, .8); show(h, 4, 22, "enter"); print(h.lines()[rows-1])
h.send(ENTER, .8); show(h, 4, 22, "enter2"); print(h.lines()[rows-1])
h.pump(2); print(h.lines()[rows-1])
h.quit()
