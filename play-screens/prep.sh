# settings and model for a run: prep "<extra settings lines>"
prep() {
  start 8; stop
  [ -f play-screens/coral.obj ] || gunzip -k play-screens/coral.obj.gz
  adb shell mkdir -p $D/projects; adb push play-screens/coral.obj "$D/projects/Coral.obj" >/dev/null
  local S=$D/config/oxybrush/settings.txt
  adb shell "sed -i -e '/^show_splash/d' -e '/^restore_session/d' -e '/^recent/d' -e '/^agent_mcp/d' $S; printf '%s\n' 'restore_session = false' 'agent_mcp = true' 'recent = $D/projects/Coral.obj' $1 >> $S"; own
}
m() { echo "> $1 ${2:-}" | tee -a "$OUT/log.txt"; timeout 80 python3 play-screens/mcp.py "$@" 2>&1 | tee -a "$OUT/log.txt"; }
full() { timeout 60 python3 play-screens/mcp.py "$1" "$2" full > "$OUT/$3" 2>&1; }
