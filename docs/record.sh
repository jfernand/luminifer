#!/bin/bash
# Records the outputs the report quotes into docs/output/<section>/.
# Usage: docs/record.sh [section ...]   (default: every section below)
# Reads the working tree. The report's recordings were made at commit 65a875b, with the
# compare and aliasing examples fixed to pack lucifer's own container; appendix-conformance's
# were made at 53c257e. Set UPSTREAM to a
# checkout of decimen-optical-transfer and TSX to tsx's esm loader to record the
# TypeScript interop check as well.
set -euo pipefail
DOCS=$(cd "$(dirname "$0")" && pwd)
cd "$DOCS/.."
export CARGO_TERM_COLOR=never
CARGO_TARGET_DIR_RELEASE=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')/release
run() { echo "\$ $*"; "$@" 2>&1; }
tests() { run cargo test --release -p "$1" -- --test-threads=1 | grep -E '^(\$|test |test result|     Running|   Doc-tests)'; }
decimen() { tests decimen > "$OUT/test.txt"; }
lucifer() {
    tests lucifer > "$OUT/test.txt"
    run cargo build --release -p lucifer --no-default-features --target thumbv7em-none-eabihf > "$OUT/no-std.txt"
}
measurements() {
    run cargo run -q --release -p lucifer --example compare -- 1048576 2953 10 > "$OUT/compare-1mb.txt"
    run cargo run -q --release -p lucifer --example compare -- 33554432 2953 3 > "$OUT/compare-32mb.txt"
    run cargo run -q --release -p lucifer --example aliasing > "$OUT/aliasing.txt"
}
adapters() {
    tests optic > "$OUT/test-optic.txt"
    tests optic-movie > "$OUT/test-optic-movie.txt"
    local tmp; tmp=$(mktemp -d)
    head -c 50000 /dev/urandom > "$tmp/blob.bin"
    cargo build -q --release -p optic -p optic-movie -p optic-window
    local bin=$CARGO_TARGET_DIR_RELEASE
    for codec in decimen lucifer; do
        "$bin/optic" send --codec $codec --codes 4 "$tmp/blob.bin" "$tmp/$codec" 2> "$OUT/cli-send-$codec.txt"
        # Lose every fifth image, as a camera that misses some would.
        ls "$tmp/$codec" | awk 'NR%5==2' | sed "s|^|$tmp/$codec/|" | xargs rm
        mkdir -p "$tmp/out-$codec"
        "$bin/optic" recv --out "$tmp/out-$codec" "$tmp/$codec"/*.png 2>&1 | tr '\r' '\n' | tail -2 | sed "s|$tmp|\$TMP|g" > "$OUT/cli-recv-$codec.txt"
        cmp -s "$tmp/out-$codec/blob.bin" "$tmp/blob.bin" && echo "identical: yes" >> "$OUT/cli-recv-$codec.txt"
    done
    for movie in loop.apng clip.mp4; do
        "$bin/optic-movie" encode --codec lucifer --codes 4 --fps 15 "$tmp/blob.bin" "$tmp/$movie" 2>&1 | sed "s|$tmp|\$TMP|g" > "$OUT/movie-$movie.txt"
        mkdir -p "$tmp/m-$movie"
        "$bin/optic-movie" decode --out "$tmp/m-$movie" "$tmp/$movie" 2>&1 | sed "s|$tmp|\$TMP|g" >> "$OUT/movie-$movie.txt"
    done
    if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
        "$bin/optic-show" --codec lucifer --codes 4 --fps 20 --exit-after 4 "$tmp/blob.bin" > "$OUT/show.txt" 2>&1
    fi
}
camera() {
    tests optic-camera > "$OUT/test-optic-camera.txt"
    tests test-cam > "$OUT/test-test-cam.txt"
}
# The live runs need a phone in front of a camera, so they are not re-run here. Their logs
# are kept in output/field/logs/, and this recomputes every summary the report quotes.
# With SENSOR set to a directory holding 4k.png and 1080p.png (optic-cam --snapshot of
# one still scene), it also re-runs the sensor checks; SENSOR_STATIC, the field-of-view check.
field() {
    python3 -I "$DOCS/tools/field.py" > "$OUT/summaries.txt"
    if [ -n "${SENSOR:-}" ]; then
        python3 -I "$DOCS/tools/sensor.py" "$SENSOR/4k.png" "$SENSOR/1080p.png" > "$OUT/sensor.txt"
    fi
    # The field-of-view comparison wants a scene that didn't change between the two
    # captures; SENSOR_STATIC holds such a pair (a defocused, still scene).
    if [ -n "${SENSOR_STATIC:-}" ]; then
        python3 -I "$DOCS/tools/sensor.py" "$SENSOR_STATIC/4k.png" "$SENSOR_STATIC/1080p.png" | head -2 > "$OUT/sensor-static.txt"
    fi
}
appendix-conformance() {
    if [ -n "${UPSTREAM:-}" ] && [ -n "${TSX:-}" ]; then
        local tmp; tmp=$(mktemp -d)
        mkdir -p crates/decimen/examples && cp "$DOCS/tools/dump-frames.rs" crates/decimen/examples/zz_dump.rs
        cargo run -q --release -p decimen --example zz_dump -- "$tmp/rust.frames"; rm crates/decimen/examples/zz_dump.rs
        rmdir crates/decimen/examples 2>/dev/null || true
        run node --import "$TSX" "$DOCS/tools/ts-decode.mts" "$UPSTREAM" "$tmp/rust.frames" > "$OUT/ts-decodes-rust.txt"
    fi
}
[ $# -eq 0 ] && set -- decimen lucifer measurements adapters camera field appendix-conformance
for s in "$@"; do
    export OUT=$DOCS/output/$s; mkdir -p "$OUT"; echo "=== $s"; "$s"
done
