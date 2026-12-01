import subprocess, sys
pp, tp, n = sys.argv[1], sys.argv[2], int(sys.argv[3])
cmd = ["curl", "-s", "-m", "20", "-Z", "--parallel-max", "30"]
for i in range(n):
    if i:
        cmd.append("--next")
    cmd += ["-x", "http://127.0.0.1:" + pp, "-H", "Host: f%d.test" % (i % 500), "http://127.0.0.1:%s/f%d" % (tp, i), "-o", "/dev/null"]
subprocess.run(cmd)
