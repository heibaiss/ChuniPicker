import os, subprocess, sys, tempfile

DROP_FLAGS = {
    "-Wl,--large-address-aware",
    "-Wl,--disable-auto-image-base",
    "-Wl,-Bdynamic",
    "-Wl,-Bstatic",
    "-nodefaultlibs",
    "-lgcc_eh",
    "-l:libpthread.a",
    "-lmingwex",
    "-lmingw32",
    "-lgcc",
    "-lmsvcrt",
    "-lsynchronization",
}


def unquote_rsp_line(line):
    s = line.strip()
    if len(s) >= 2 and s[0] == '"' and s[-1] == '"':
        return s[1:-1].replace('\\"', '"').replace("\\\\", "\\")
    return s


def expand_args(argv):
    out = []
    for a in argv:
        if a.startswith("@") and len(a) > 1 and os.path.isfile(a[1:]):
            with open(a[1:], "r", encoding="utf-8", errors="ignore") as f:
                for line in f:
                    item = unquote_rsp_line(line)
                    if item:
                        out.append(item)
        else:
            out.append(a)
    return out


args = expand_args(sys.argv[1:])
fixed = []
for a in args:
    if a in DROP_FLAGS:
        continue
    if a.endswith("\\rsbegin.o") or a.endswith("\\rsend.o") or a.endswith("/rsbegin.o") or a.endswith("/rsend.o"):
        continue
    if a.startswith("-Wl,") and a.lower().endswith(".def"):
        p = a[4:]
        try:
            txt = open(p, "r", encoding="utf-8", errors="ignore").read()
            if "EXPORTS" in txt and len([l for l in txt.splitlines() if l.strip() and l.strip() != "EXPORTS"]) > 0:
                fixed.append(p)
        except OSError:
            pass
    else:
        fixed.append(a)

base = ["zig", "cc", "-target", "x86-windows-gnu", "-lunwind", "-lapi-ms-win-core-synch-l1-2-0"]
if sum(len(x) + 3 for x in fixed) > 24000:
    fd, rsp = tempfile.mkstemp(prefix="zig-cc-", suffix=".rsp")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            for item in fixed:
                escaped = item.replace("\\", "\\\\").replace('"', '\\"')
                f.write(f'"{escaped}"\n')
        sys.exit(subprocess.call(base + [f"@{rsp}"]))
    finally:
        try:
            os.remove(rsp)
        except OSError:
            pass
else:
    sys.exit(subprocess.call(base + fixed))
