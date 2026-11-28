#!/usr/bin/env python3
"""Summaries of the live camera runs, from the logs in docs/output/field/logs/.
The logs are optic-cam --log files (one row per scanned frame) and frame-snitch
index.csv files, kept from the runs of 2026-11-28 (see the method appendix).
Usage: python3 -I docs/tools/field.py [section ...]   sections: compare sweep snitch rate blocks"""
import csv, os, statistics as st, sys

LOGS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "output", "field", "logs")
rows = lambda name: list(csv.DictReader(open(os.path.join(LOGS, name))))

def summary(name, label):
    r = rows(name)
    n, t = len(r), float(r[-1]["t_s"])
    found = sum(1 for x in r if int(x["codes_found"]) > 0)
    dec = sum(1 for x in r if int(x["codes_decoded"]) > 0)
    m = [x for x in r if x["dark"]]
    mean = lambda k: st.mean(float(x[k]) for x in m)
    useful = max(int(x["useful"]) for x in r)
    first = next(float(x["t_s"]) for x in r if int(x["useful"]) > 0)
    print(f"{label:<24} scanned {n / t:4.1f}/s  found {100 * found / n:3.0f}%  decoded {100 * dec / n:3.0f}%  "
          f"useful {useful / (t - first):4.1f}/s  dark {mean('dark'):5.1f}  light {mean('light'):5.1f}  "
          f"contrast {mean('contrast'):5.1f}  clipped {mean('clipped_pct'):4.1f}%")

def compare():
    summary("webcam-run.csv", "laptop webcam, 720p")
    summary("yw3609a-run.csv", "YW3609A + 35 mm, 1080p")

def sweep():
    print("dyn gamma  fps  found decoded codes/s  dark light contrast clipped")
    for dyn in (1, 0):
        for g in (4, 8, 12, 16):
            r = rows(f"sweep-dyn{dyn}-g{g}.csv")
            n, t = len(r), float(r[-1]["t_s"]) or 1
            m = [x for x in r if x["dark"]]
            mean = lambda k: st.mean(float(x[k]) for x in m)
            print(f" {dyn}  {g:5d} {n / t:5.1f} {100 * sum(1 for x in r if int(x['codes_found']) > 0) / n:5.0f}% "
                  f"{100 * sum(1 for x in r if int(x['codes_decoded']) > 0) / n:6.0f}% "
                  f"{sum(int(x['codes_decoded']) for x in r) / t:7.1f} {mean('dark'):5.0f} {mean('light'):5.0f} "
                  f"{mean('contrast'):8.0f} {mean('clipped_pct'):6.1f}%")
    # The worst run, second by second: is there a change of light?
    print("dyn=1 gamma=8, per second: level / frames with a code found")
    per = {}
    for x in rows("sweep-dyn1-g8.csv"):
        per.setdefault(int(float(x["t_s"])), []).append(x)
    print("  " + "  ".join(f"{s}s {st.mean(float(x['frame_mean']) for x in v):.0f}/"
                           f"{sum(1 for x in v if int(x['codes_found']) > 0)}" for s, v in sorted(per.items())))

def snitch():
    r = [x for x in rows("webcam-snitch-index.csv") if x["code"] != ""]
    for dec, label in (("1", "decoded"), ("0", "undecoded")):
        m = [x for x in r if x["decoded"] == dec]
        mean = lambda k: st.mean(float(x[k]) for x in m)
        print(f"{label:<9} codes {len(m):3d}: dark {mean('dark'):5.1f} light {mean('light'):5.1f} "
              f"contrast {mean('contrast'):5.1f} clipped {mean('clipped_pct'):4.1f}%")
    reasons = {}
    for x in rows("webcam-snitch-index.csv"):
        reasons[x["reason"]] = reasons.get(x["reason"], 0) + 1
    print("frames saved by reason:", ", ".join(f"{k} {v}" for k, v in sorted(reasons.items())))

def rate():
    r = rows("webcam-run.csv")
    u = [(float(x["t_s"]), int(x["useful"]), float(x["rate_kbs"])) for x in r]
    first = next(t for t, n, _ in u if n > 0)
    for t_mark in range(6, 67, 12):
        n = max((n for t, n, _ in u if t <= t_mark), default=0)
        live = [x for t, _, x in u if t_mark - 1 < t <= t_mark]
        print(f"t={t_mark:2d}s useful {n:3d}  live rate {st.mean(live):4.1f} KB/s")
    live = [x for t, n, x in u if t > first + 3]
    print(f"live rate: mean {st.mean(live):.2f} KB/s, max {max(live):.2f} KB/s")

def blocks():
    r = rows("webcam-blocks.csv")
    for x in r[-4:]:
        print(f"t={float(x['t_s']):6.2f}s symbols {x['useful']}/{x['needed']}  blocks known {x['blocks_known']}/{x['blocks']}")

SECTIONS = {"compare": compare, "sweep": sweep, "snitch": snitch, "rate": rate, "blocks": blocks}
for name in sys.argv[1:] or SECTIONS:
    print(f"== {name}")
    SECTIONS[name]()
