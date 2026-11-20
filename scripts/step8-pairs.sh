#!/usr/bin/env bash
# Measure the staged Step 8 roots. See docs/step8-results.md for preparation.
set -euo pipefail
cd "$(dirname "$0")/.."
out=$(cd "${1:?usage: step8-pairs.sh EVIDENCE_DIRECTORY [CASE...]}" && pwd)
shift
container=${STEP8_VM:-pi-linux-step8}
reps=${STEP8_REPS:-3}
pool=${STEP8_MIB:-312}
runner=${STEP8_RUNNER:-$out/run}
mode=${STEP8_MODE:-quiet}
[[ $mode = quiet || $mode = profile || $mode = counts ]]
unset PL_WALL_PROFILE PL_MEMORY_PROFILE PL_XLAT_PROFILE
mac_only=${STEP8_MAC_ONLY:-0}
direct_short=${STEP8_DIRECT_SHORT:-0}
results=${STEP8_RESULTS:-$out/$mode-$pool}
mkdir -p "$results"
quiet() {
    [[ $mode = quiet ]] || return 0
    local devices
    devices=$(adb devices)
    printf '%s\n%s\n' "$(date -u +%FT%TZ) $label sample $i" "$devices" >> "$results/adb.log"
    if grep -q '^emulator-' <<< "$devices"; then echo 'Android emulator is active; stop timing' >&2; exit 3; fi
}
vm() { docker exec "$container" "$@"; }
reset_vm() { if [[ $mac_only = 0 ]]; then vm "$@"; fi; }
mac() { "$runner" "$store" "$pool" "$1" "$2" "${@:3}"; }
reset() {
    # Reset only the requested fixture's build/install cache, outside timing.
    local paths=()
    case "$label" in
        npm-install) paths=(/step8/js/node_modules /step8/js/package-lock.json /root/.npm) ;;
        npm-test) paths=(/step8/js/node_modules /step8/js/package-lock.json) ;;
        go-download) paths=(/root/go/pkg/mod /root/go/pkg/sumdb /step8/go-dep/go.sum) ;;
        go-build) paths=(/root/.cache/go-build /step8/go/probe) ;;
        go-test) paths=(/root/.cache/go-build) ;;
        cargo-new) paths=(/step8/rust/tiny) ;;
        cargo-build|cargo-test) paths=(/step8/rust/tiny/target) ;;
        cargo-crate) paths=(/step8/rust-dep/target /root/.cargo/registry) ;;
    esac
    if ((${#paths[@]})); then
        mac 30000 "$results/setup.xlat" /bin/rm -rf "${paths[@]}" 2>> "$results/setup.log"
        reset_vm chroot "$root" /bin/rm -rf "${paths[@]}"
    fi
    if [[ $label = npm-test ]]; then
        local unpack=(/bin/tar -C /step8/js -xf /step8/npm-deps.tar)
        mac 30000 "$results/setup.xlat" "${unpack[@]}" 2>> "$results/setup.log"
        reset_vm chroot "$root" "${unpack[@]}"
    fi
}
if (($# == 0)); then
    set -- node-install go-install rust-install node v8 npm-install npm-test go-version go-build go-test go-download \
        go-prebuilt go-preempt rust-version cargo-new cargo-build cargo-test cargo-crate gh rg uv-musl jq download-jq \
        uv-gnu-bare upstream-node-bare uv-gnu-gcompat upstream-node-gcompat
fi
for label; do
    lang= case_name=$label
    case "$label" in
        node-install|node|v8|npm-*) lang=node ;;
        go-install|go-version|go-build|go-test|go-download) lang=go ;;
        rust-install|rust-version|cargo-*) lang=rust ;;
        go-prebuilt|go-preempt) lang=go-runtime ;;
        download-jq) lang=download ;;
        *-bare) lang=bare; case_name=${label%-bare} ;;
        *-gcompat) lang=node; case_name=${label%-gcompat} ;;
        gh|rg|uv-musl|jq) lang=bare ;;
        *) echo "unknown case: $label" >&2; exit 2 ;;
    esac
    for ((i=1; i<=reps; i++)); do
        prefix=$results/$label.$i
        [[ ! -f "$prefix.status" ]] || continue
        quiet
        store=$out/$lang-full
        root=/offline-$lang
        if [[ $lang = go-runtime ]]; then store=$out/go-runtime/store; root=/offline-go; fi
        args=(/bin/sh /step8/probe.sh "$case_name")
        if [[ $direct_short = 1 ]]; then
            case "$label" in
                go-version) args=(/usr/bin/go version) ;;
                jq) args=(/step8/bin/jq -c '.x | add' /step8/data.json) ;;
                node) args=(/usr/bin/node -e 'console.log([1, 2, 3].reduce((a, b) => a + b))') ;;
            esac
        fi
        case "$label" in
            node-install) set_pkgs=(nodejs npm) ;;
            go-install) set_pkgs=(go) ;;
            rust-install) set_pkgs=(rust cargo) ;;
            *) set_pkgs=() ;;
        esac
        if ((${#set_pkgs[@]})); then
            store=$out/timed-store
            root=/timed-install
            rm -rf "$store"
            cp -cR "$out/full-staged" "$store"
            reset_vm /bin/sh /out/prepare-install-vm.sh "$root"
            args=(/sbin/apk --repositories-file /step8-repo/repositories --no-network add "${set_pkgs[@]}")
        else
            reset
        fi
        quiet
        native=- guest=0
        if [[ $mac_only = 0 ]]; then
            native=0
            vm /out/timer timeout 120 chroot "$root" /bin/busybox env -i PATH=/bin:/usr/bin:/sbin:/usr/sbin HOME=/root LC_ALL=C \
                "${args[@]}" > "$prefix.vm.out" 2> "$prefix.vm.err" || native=$?
        fi
        quiet
        if [[ $mode = profile ]]; then
            PL_WALL_PROFILE="$prefix.wall" PL_MEMORY_PROFILE="$prefix.mem" \
                mac 120000 "$prefix.xlat" "${args[@]}" > "$prefix.mac.out" 2> "$prefix.mac.err" || guest=$?
        elif [[ $mode = counts ]]; then
            PL_XLAT_PROFILE="$prefix.counts" mac 120000 "$prefix.xlat" "${args[@]}" > "$prefix.mac.out" 2> "$prefix.mac.err" || guest=$?
        else
            mac 120000 "$prefix.xlat" "${args[@]}" > "$prefix.mac.out" 2> "$prefix.mac.err" || guest=$?
        fi
        quiet
        printf '%s\t%s\n' "$native" "$guest" > "$prefix.status"
        printf '%s %s VM=%s Mac=%s\n' "$label" "$i" "$native" "$guest"
    done
done
