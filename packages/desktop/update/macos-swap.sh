#!/bin/sh
pid="$1"; target="$2"; staged="$3"; root="$4"; marker="$5"; version="$6"
log="${TMPDIR:-/tmp}/sesh-update.log"
say() { echo "$(date '+%Y-%m-%dT%H:%M:%S') $*" >> "$log"; }
i=0
while kill -0 "$pid" 2>/dev/null; do
  i=$((i + 1))
  if [ "$i" -gt 600 ]; then say "Sesh did not exit"; rm -rf "$root"; exit 1; fi
  sleep 0.2
done
lock="$marker.lock"
if ! mkdir "$lock"; then
  say "another update is in progress"; rm -rf "$root"; exit 1
fi
trap 'rmdir "$lock"' 0
if [ -e "$marker" ]; then
  say "a previous update is pending"; rm -rf "$root"; exit 1
fi
backup="$root/.sesh-update-previous.app"
if ! mv "$target" "$backup"; then
  say "could not move the current bundle aside"; open "$target"; rm -rf "$root"; exit 1
fi
marker_created=no
launch_attempted=no
restore() {
  if [ "$launch_attempted" = yes ]; then
    executable="$(printf '%s' "$target/Contents/MacOS/sesh" | sed 's/[][\\.^$*+?(){}|]/\\&/g')"
    pkill -f "^$executable([[:space:]]|$)" 2>/dev/null
    sleep 1
  fi
  if [ "$marker_created" = yes ]; then rm -f "$marker"; fi
  if rm -rf "$target" && mv "$backup" "$target"; then
    say "restored the previous version"
    open "$target"
    rm -rf "$root"
  else
    say "could not restore the previous version from $backup"
  fi
  exit 1
}
mv "$staged" "$target" || { say "could not move the update into place"; restore; }
(umask 077; set -C; printf '%s' "$version" > "$marker") || { say "could not create the launch marker"; restore; }
marker_created=yes
launch_attempted=yes
open "$target" || { say "the update did not open"; restore; }
i=0
while [ -e "$marker" ]; do
  i=$((i + 1))
  if [ "$i" -gt 300 ]; then say "the update did not start"; restore; fi
  sleep 0.2
done
say "updated $target"
rm -rf "$backup" "$root"
