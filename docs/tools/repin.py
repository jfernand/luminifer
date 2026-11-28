#!/usr/bin/env python3
"""Moves every #srcfile listing to a new commit: finds each listed range's lines in the
file at NEW, shifts the line numbers (and the notes' line numbers) by however far the
code moved, and reports any listing whose code itself changed, for fixing by hand.
Usage: python3 -I docs/tools/repin.py NEW docs/crates/*.typ"""
import os, re, subprocess, sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
NEW, files = sys.argv[1], sys.argv[2:]
norm = lambda t: re.sub(r"\s+", "", t)
cache = {}

def source(path):
    if path not in cache:
        cache[path] = subprocess.run(["git", "-C", ROOT, "show", f"{NEW}:{path}"], capture_output=True, text=True, check=True).stdout.split("\n")
    return cache[path]

pat = re.compile(r'#srcfile\("([^"]+)",\s*lines:\s*\(((?:\s*\(\d+,\s*\d+\),?)+)\s*\)(.*?)\[```(\w*)\n(.*?)\n```\]', re.S)
bad = 0
for file in files:
    text = open(file).read()

    def fix(m):
        global bad
        path, ranges, extra, lang, code = m.group(1), m.group(2), m.group(3), m.group(4), m.group(5)
        pairs = [(int(a), int(b)) for a, b in re.findall(r"\((\d+),\s*(\d+)\)", ranges)]
        # The listing's lines, grouped by range (a `// …` line separates ranges).
        chunks, cur = [], []
        for l in code.split("\n"):
            if l.strip() == "// …":
                chunks.append(cur); cur = []
            elif l.startswith("»"):
                cur[-1] += l[1:]
            else:
                cur.append(l)
        chunks.append(cur)
        src = source(path)
        new_pairs, shifts = [], []
        for (a, b), chunk in zip(pairs, chunks):
            want = [norm(l) for l in chunk]
            hits = [s for s in range(len(src) - len(want) + 1) if [norm(x) for x in src[s:s + len(want)]] == want]
            if not hits:
                bad += 1
                print(f"{file}: {path} {a}-{b}: code changed, fix by hand")
                return m.group(0)
            # Nearest match to the old position, in case the same lines occur twice.
            s = min(hits, key=lambda h: abs(h + 1 - a))
            shifts.append((a, b, s + 1 - a))
            new_pairs.append((s + 1, s + len(want)))
        def shift_note(n):
            for a, b, d in shifts:
                if a <= n <= b:
                    return n + d
            return n
        extra = re.sub(r"\(\s*(\d+),\s*\[", lambda k: f"({shift_note(int(k.group(1)))}, [", extra)
        lines = ", ".join(f"({a}, {b})" for a, b in new_pairs)
        return f'#srcfile("{path}", lines: ({lines},){extra}[```{lang}\n{code}\n```]'

    new = pat.sub(fix, text)
    if new != text:
        open(file, "w").write(new)
        print(f"{file}: updated")
print(f"{bad} listings need fixing by hand")
sys.exit(1 if bad else 0)
