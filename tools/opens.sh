#!/bin/sh
# Installs Printer Buddy on a clean Linux, opens it, and closes it again. The tests never start the finished program: a
# fault that only the finished program has is found here, before anybody gets it. Needs xvfb, dbus-x11 and xdotool.
#   sh tools/opens.sh <package.deb | file.AppImage> <version> [picture.png]
set -eu
file=$(readlink -f "$1"); version=$2; picture=${3:-}
sudo=$(command -v sudo || true)
case "$file" in
  *.deb) $sudo apt-get install -y "$file"; app=$(command -v printer-buddy);;
  # An AppImage takes the graphics libraries of the system. Every desktop has them, but not a server such as GitHub's.
  *) $sudo apt-get install -qy libegl1 libgles2 libgl1 libgbm1 > /dev/null
     chmod +x "$file"; app=$file; export APPIMAGE_EXTRACT_AND_RUN=1;;
esac
if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] || [ -z "${DISPLAY:-}" ]; then
  exec dbus-run-session -- xvfb-run -a -s "-screen 0 1400x1000x24" sh "$0" "$@"
fi
PRINTER_BUDDY_DATA=$(mktemp -d); export PRINTER_BUDDY_DATA
log=$PRINTER_BUDDY_DATA/logs/technical.log
"$app" & run=$!
fail() { echo "$1"; cat "$log" 2>/dev/null || true; kill $run 2>/dev/null || true; exit 1; }
alive() { kill -0 $run 2>/dev/null || fail "Printer Buddy ended by itself $1."; }

# Its own window, and not only a message that it could not start: the log has to agree.
window=; i=0
while [ $i -lt 60 ]; do
  sleep 1; i=$((i + 1)); alive "while it opened"
  if grep -qsF "version $version" "$log"; then window=$(xdotool search --onlyvisible --name '^Printer Buddy$' 2>/dev/null | head -1 || true); fi
  [ -n "$window" ] && break
done
grep -qsF "version $version" "$log" || fail "Printer Buddy did not note the start of version $version in its log."
[ -n "$window" ] || fail "Printer Buddy opened no window."
sleep 10; alive "soon after it opened"
pgrep -f WebKitWebProcess > /dev/null || fail "The window shows no page."
[ -n "$picture" ] && import -window "$window" "$picture"

"$app" --quit
i=0; while kill -0 $run 2>/dev/null; do i=$((i + 1)); [ $i -lt 20 ] || fail "Printer Buddy did not close."; sleep 1; done
code=0; wait $run || code=$?
cat "$log"
[ $code = 0 ] || { echo "Printer Buddy closed with the code $code."; exit 1; }
echo "Printer Buddy $version opens and closes."
