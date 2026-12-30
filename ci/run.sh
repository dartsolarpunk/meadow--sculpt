#!/bin/bash
# Builds, then (each only if the one before allows) screenshots, clippy and tests. Results go to out/.
mkdir -p out; rm -rf out/*
cargo build -p oxy-app 2>&1 | tail -300 > out/build.txt
if ! test -x target/debug/oxybrush || grep -q "^error" out/build.txt; then exit 0; fi
export XDG_RUNTIME_DIR=/tmp
shot() { # name width height scale args...
  local n=$1 w=$2 h=$3 s=$4; shift 4
  local pw ph; pw=$(python3 -c "print(round($w*$s))"); ph=$(python3 -c "print(round($h*$s))")
  WINIT_X11_SCALE_FACTOR=$s timeout 150 xvfb-run -a -s "-screen 0 ${pw}x${ph}x24" ./target/debug/oxybrush --layout touch --screenshot out/$n.png "$@" > out/$n.log 2>&1
}
python3 ci/shell.py /tmp/shell.obj
M=crates/oxy-app/assets/demo/coral.oxb; T="--set window=1280,800,false"
shot tablet 1280 800 1.5 $T $M
shot tablet-shelf 1280 800 1.5 $T --set shelf_collapsed=false --set quick_bar_collapsed=false $M
shot tablet-gizmo 1280 800 1.5 $T --gizmo piece $M
shot tablet-welcome 1280 800 1.5 $T --splash-at 9
shot tablet-theme 1280 800 1.5 $T --open-theme $M
P="--set window=640,1420,false --set ui_scale=1.553 --set settings_panel=false"
shot phone 640 1420 1.5 $P $M
shot phone-panel 640 1420 1.5 --set window=640,1420,false --set ui_scale=1.553 $M
shot phone-wide 1421 640 1.5 --set window=1421,640,false --set ui_scale=1.553 --set settings_panel=false $M
WINIT_X11_SCALE_FACTOR=1 timeout 150 xvfb-run -a -s "-screen 0 1600x1000x24" ./target/debug/oxybrush --screenshot out/desktop.png $M > out/desktop.log 2>&1
cargo clippy -p oxy-app --all-targets -- -D warnings 2>&1 | grep -v "Compiling\|Checking" | tail -400 > out/clippy.txt
cargo test -p oxy-app --lib 2>&1 | grep -v "\.\.\. ok$\|Compiling" | tail -500 > out/test.txt
true
