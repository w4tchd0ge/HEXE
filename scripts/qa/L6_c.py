exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L6_lib.py")).read())
f("api/x")
def menu(item):
    h.click(20, 7, b=2, t=.5)
    for x, y in h.find(item):
        if x > 19: h.click(x + 1, y, t=.8); return True
    print("NO ITEM", item); return False
menu("Sort by"); show(h, 1, rows, "sort submenu")
h.send(b"\x1b", .3); h.send(b"\x1b", .3)
menu("Copy URL"); print("COPY:", h.lines()[rows-1])
menu("Create finding"); print("FIND:", h.lines()[rows-1])
menu("Show in Site map"); show(h, 1, rows, "sitemap")
