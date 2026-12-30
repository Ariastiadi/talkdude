#!/usr/bin/env bash
# Starts talkdude on an Android emulator and checks that it opens cleanly:
# no crash, no errors from the screen, the start time and the memory it uses.
# Usage (inside the emulator runner): scripts/android-check.sh path/to/talkdude-android-x86_64.apk
set -u
APK="$1"
PKG=io.github.ariastiadi.talkdude
mkdir -p check
adb install -r -g "$APK" || exit 1
adb logcat -c
fail=0
for run in cold warm; do
  if [ "$run" = cold ]; then adb shell am force-stop $PKG; sleep 2; fi
  adb shell am start -W -n $PKG/.MainActivity | tee "check/start-$run.txt"
  sleep 20
  adb exec-out screencap -p > "check/screen-$run.png"
  adb shell input keyevent KEYCODE_HOME
  sleep 2
done
# Rotate and come back once (layout and state survive).
adb shell am start -n $PKG/.MainActivity; sleep 5
adb shell settings put system accelerometer_rotation 0
adb shell settings put system user_rotation 1; sleep 6
adb exec-out screencap -p > check/screen-landscape.png
adb shell settings put system user_rotation 0; sleep 4
# Back button: closes nothing on the main screen, the app goes to the background without a crash.
adb shell input keyevent KEYCODE_BACK; sleep 3
adb shell dumpsys meminfo $PKG | grep -E "TOTAL PSS|TOTAL RSS|Native Heap|Graphics" | tee check/memory.txt
adb logcat -d -v brief > check/logcat.txt
echo "=== WebView ==="; adb shell dumpsys webviewupdate | grep -m1 "Current WebView package"
echo "=== start times ==="; grep -h -E "TotalTime|WaitTime" check/start-*.txt
echo "=== text on the screen ==="
adb shell am start -n $PKG/.MainActivity >/dev/null; sleep 4
adb shell uiautomator dump /sdcard/ui.xml >/dev/null 2>&1; adb exec-out cat /sdcard/ui.xml > check/ui.xml
grep -oE 'text="[^"]+"' check/ui.xml | head -12
if grep -q "can't start\|can&apos;t start" check/ui.xml; then echo "the app did not start"; fail=1; fi
echo "=== crashes ==="
if grep -E "FATAL EXCEPTION|panicked|SIGSEGV|SIGILL|SIGABRT|ANR in $PKG" check/logcat.txt; then fail=1; else echo none; fi
echo "=== screen console (warnings and errors) ==="
grep -E "Tauri/Console|chromium.*CONSOLE|Console" check/logcat.txt | grep -viE "^I/" | head -50 || true
if grep -E "^E/Tauri/Console" check/logcat.txt; then fail=1; fi
echo "=== app log ==="
grep -E "talkdude|RustStdoutStderr|Tauri" check/logcat.txt | grep -vE "Tauri/Console" | tail -60 || true
python3 - <<'PY'
import struct, zlib, sys
def stats(path):
    data = open(path, "rb").read()
    pos, w, h, idat = 8, 0, 0, b""
    while pos < len(data):
        n, t = struct.unpack(">I4s", data[pos:pos+8]); body = data[pos+8:pos+8+n]; pos += 12 + n
        if t == b"IHDR": w, h, depth, ctype = struct.unpack(">IIBB", body[:10])
        if t == b"IDAT": idat += body
    raw = zlib.decompress(idat); bpp = 4 if ctype == 6 else 3; stride = w * bpp + 1
    seen = set()
    for y in range(0, h, 3):
        row = raw[y*stride+1:(y+1)*stride]
        for x in range(0, w, 5): seen.add(tuple(row[x*bpp:x*bpp+3]))
    return w, h, len(seen)
empty = False
for name in ["cold", "warm", "landscape"]:
    w, h, colours = stats(f"check/screen-{name}.png")
    print(f"screen-{name}: {w}x{h}, {colours} colours" + ("  <-- looks empty" if colours < 6 else ""))
    empty = empty or colours < 6
sys.exit(1 if empty else 0)
PY
[ $? -eq 0 ] || fail=1
exit $fail
