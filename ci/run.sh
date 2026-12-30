#!/bin/bash
# Builds, then (each only if the one before allows) screenshots, clippy and tests. Results go to out/.
mkdir -p out; rm -rf out/*
cargo build -p oxy-app 2>&1 | tail -300 > out/build.txt
if ! test -x target/debug/oxybrush || grep -q "^error" out/build.txt; then exit 0; fi
export XDG_RUNTIME_DIR=/tmp
shot() { # name width height scale args...
  local n=$1 w=$2 h=$3 s=$4; shift 4
  local pw ph; pw=$(python3 -c "print(round($w*$s))"); ph=$(python3 -c "print(round($h*$s))")
  WINIT_X11_SCALE_FACTOR=$s timeout 150 xvfb-run -a -s "-screen 0 ${pw}x${ph}x24" ./target/debug/oxybrush --demo --layout touch --set window=$w,$h,false --screenshot out/$n.png "$@" > out/$n.log 2>&1
}
shot tablet 1280 800 1.5
shot tablet-shelf 1280 800 1.5 --set shelf_collapsed=false --set quick_bar_collapsed=false
shot tablet-gizmo 1280 800 1.5 --gizmo piece
shot phone 412 915 2.5
shot phone-wide 915 412 2.5
shot tablet-splash 1280 800 1.5 --splash-at 6
shot tablet-theme 1280 800 1.5 --open-theme
WINIT_X11_SCALE_FACTOR=1 timeout 150 xvfb-run -a -s "-screen 0 1600x1000x24" ./target/debug/oxybrush --demo --screenshot out/desktop.png > out/desktop.log 2>&1
cargo clippy -p oxy-app --all-targets -- -D warnings 2>&1 | grep -v "Compiling\|Checking" | tail -400 > out/clippy.txt
cargo test -p oxy-app --lib 2>&1 | grep -v "\.\.\. ok$\|Compiling" | tail -500 > out/test.txt
true
