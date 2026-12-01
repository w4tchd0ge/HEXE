exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L9_lib.py")).read())
rows = int(os.environ.get("ROWS", "60")); cols = int(os.environ.get("COLS", "200"))
SC = ('[[include]]\nhost = "127.0.0.1"\n\n[[include]]\nhost = "192.0.2.0/24"\n\n[[include]]\nhost = "*.corp.test"\n\n'
      '[[include]]\nhost = "198.51.100.0/30"\n\n[[exclude]]\nhost = "198.51.100.2"\n\n[[include]]\nhost = "app.test"\n\n'
      '[[exclude]]\nhost = "app.test"\nport = "80"\n')
h = l9boot(rows, cols, scope=SC)
to_services(h)
show(h, 1, rows, "empty")
h.send(b"n", .8)
show(h, 1, rows, "form open (full screen)")
print("alive", h.alive())
h.quit()
