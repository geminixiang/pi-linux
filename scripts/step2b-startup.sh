# Pass a BusyBox path and optionally its ELF interpreter (adb native).
# Invoke BusyBox by path, not the shell builtin; require every child to succeed.
set -e
bb=$1
loader=${2-}
i=0
while [ "$i" -lt 1000 ]; do
    if [ -n "$loader" ]; then "$loader" "$bb" true; else "$bb" true; fi
    i=$((i + 1))
done
test "$i" -eq 1000
