import subprocess, sys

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
    "-luserenv",
    "-ldbghelp",
    "-luser32",
}

args = sys.argv[1:]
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

cmd = ["zig", "cc", "-target", "x86-windows-gnu", "-lunwind", "-lapi-ms-win-core-synch-l1-2-0"] + fixed
sys.exit(subprocess.call(cmd))
