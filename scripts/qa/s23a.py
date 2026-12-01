import os
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "s23lib.py")).read())
s = boot(40, 120)
to_services(s)
sh(s, "services empty")
import_file(s, Q + "/hostile.xml")
sh(s, "after import")
