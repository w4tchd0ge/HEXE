exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L10_lib.py")).read())
P = 41000
h = boot([P, P+1, P+2, P+3], oos_ports=[P+5])
show(h, 1, rows, "services")
palette(h, "Run action on matching"); show(h, 1, rows, "palette")
h.send(ENTER, 1.0); show(h, 1, rows, "pick")
h.quit()
