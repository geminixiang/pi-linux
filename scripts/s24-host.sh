#!/usr/bin/env bash
# Sourced by the phone drivers, from the repository root. The S24's adb address is on the
# user's private network, so it is not in the repository: it comes from PL_S24_HOST, or
# from the first line of ${XDG_CONFIG_HOME:-~/.config}/pi-linux/s24-host. With neither,
# no serial is the S24 and every phone driver refuses to run.
S24_HOST=${PL_S24_HOST:-}
if [[ -z $S24_HOST && -r ${XDG_CONFIG_HOME:-$HOME/.config}/pi-linux/s24-host ]]; then
    read -r S24_HOST < "${XDG_CONFIG_HOME:-$HOME/.config}/pi-linux/s24-host" || true
fi
# True when $1 is the S24's wireless adb serial, HOST:PORT.
is_s24() { [[ -n $S24_HOST && $1 == "$S24_HOST":* ]]; }
