import os
import re
import resource
import shutil
import subprocess
import sys


def limit(kind, value):
    hard = resource.getrlimit(kind)[1]
    if hard != resource.RLIM_INFINITY:
        value = min(value, hard)
    resource.setrlimit(kind, (value, value))


def count(file):
    info = subprocess.check_output(["pdfinfo", "/proc/self/fd/0"], stdin=file)
    pages, = re.findall(rb"^Pages:[ \t]+([0-9]+)$", info, re.MULTILINE)
    return int(pages)


os.closerange(3, resource.getrlimit(resource.RLIMIT_NOFILE)[1])
limit(resource.RLIMIT_CORE, 0)
limit(resource.RLIMIT_AS, 1 << 30)
limit(resource.RLIMIT_FSIZE, 512 << 20)
limit(resource.RLIMIT_CPU, 60)

total = count(sys.stdin)
parts = []
selected = 0
for interval in sys.argv[1:]:
    first, last = map(int, interval.split("-"))
    if first > total:
        break
    last = min(last, total)
    part = f"{first}.pdf"
    subprocess.run(["pdftocairo", "-pdf", "-origpagesizes", "-f", str(first), "-l", str(last),
                    "/proc/self/fd/0", part], check=True)
    parts.append(part)
    selected += last - first + 1

if not parts:
    sys.exit(44)
if len(parts) == 1:
    with open(parts[0], "rb") as source:
        shutil.copyfileobj(source, sys.stdout.buffer)
        sys.stdout.buffer.flush()
else:
    subprocess.run(["pdfunite", *parts, "/proc/self/fd/1"], check=True)
if count(sys.stdout) != selected:
    sys.exit(1)
