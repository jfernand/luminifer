#import "lib.typ": *

= How this report was produced <app-method>

The report describes one commit, #raw(pinned). Its first version described `570f366`, the workspace's first commit, drafted against the working tree before that commit existed. This version moved every listing to #raw(pinned) with `tools/repin.py`, which shifts a listing whose code only moved and flags one whose code changed (four did, and were redone), recorded every output again, and added @optic-camera, @test-cam and @field. Its typesetting, its listing tools and its method are those of the green-tea report (ISSS-TR-0506). Three scripts in `docs/` keep it honest, and each can be run again.

#dtable(columns: (auto, 1fr), ("Script", "What it does"),
  [`record.sh`], [Runs the commands whose outputs the report quotes, into `output/<section>/`. With `UPSTREAM` and `TSX` set, it also runs upstream's TypeScript receiver on a stream sent by `decimen`],
  [`tools/check-snippets.py`], [Compares every listing with the pinned commit, line by line, ignoring whitespace],
  [`tools/check-quotes.py`], [Finds every line of every quoted output in that section's recordings],
)

`tools/expand.py` writes the listings in the first place, from a marker naming a file and line ranges, so that no listing is typed by hand.

The TypeScript side of @app-conformance ran upstream's `shared/` modules from a shallow clone of its default branch, under Node 26 with `tsx`. The fixtures in `crates/decimen/tests/fixtures/` were generated the same way, once, and are checked in. Upstream's code was read and executed, never copied into the workspace.

The adapter outputs of @adapters were recorded by `record.sh`, with a fresh random 50,000-byte file, except the screenshot of the live window, which was taken by hand.

The field results of @field couldn't be scripted: they needed a phone playing a movie in front of a camera. Their outputs were kept as they happened, on 2026-11-28: each run's final report in `output/field/runs/`, the per-frame logs (`optic-cam --log`) and the snitch's indexes in `output/field/logs/`, and the pictures in `figures/`. `tools/field.py` computes every summary the chapter quotes from those logs, and `record.sh` runs it. `tools/sensor.py` repeats the sensor checks from two saved frames; the full-resolution frames themselves are not kept in the repository. The camera's control list and the microphone test were recorded again, by `record.sh`'s commands, once the work was committed. The first two runs predate the stats card and report less. The camera of runs 1 to 7 was the laptop's own; in run 4 the transfer stopped at its 300-second limit. The measurements of @measurements are deterministic. The loss patterns come from splitmix32 seeds, and running `compare` again gives the same frame counts. Only the milliseconds vary from run to run.

The references were downloaded, where a legitimate free copy exists, into `docs/refs/`, and listed with their sources in `docs/refs.bib` and `docs/refs/MANIFEST.tsv`, for the bibliographer.

The crates were written, and the report drafted, by Claude Code (Opus 5.5) in one session, from upstream's documents and code. Each claim about upstream was checked against its source, and each number against a recording.
