#!/usr/bin/env bash
# Calls with arguments at the edges, the same ELF natively and under pi-linux
# (tests/boundary-args.c prints one "probe=result" per call and asserts nothing). The two
# outputs must differ exactly on the probes listed in tests/boundary-args.known: a new
# difference fails, and so does a listed probe that now agrees (delete its line).
# usage: scripts/check-boundary.sh [OUT]      (needs Docker's Linux arm64 VM, as scripts/gates.sh)
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C
export DOCKER_HOST=${DOCKER_HOST:-unix://$HOME/.colima/pi-sandbox/docker.sock}
image=alpine@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf
out=${1:-build/boundary}
make build/boundary-args build/pilinux-mac build/store-embed > /dev/null
rm -rf "$out"; mkdir -p "$out/store"
out=$(cd "$out" && pwd)
# A fresh directory each time: the VM's file sharing can serve a stale view of a reused one.
stage=$(mktemp -d "$PWD/build/boundary-bin.XXXXXX")
trap 'rm -rf "$stage"' EXIT
cp build/boundary-args "$stage/"
docker run --rm --platform linux/arm64 --tmpfs /tmp -v "$stage:/fixtures:ro" "$image" \
    /bin/sh -c 'cd / && timeout 120 /fixtures/boundary-args' > "$out/native.out"
build/store-embed --copy "$out/store" /boundary-args build/boundary-args
build/pilinux-mac run --store "$out/store" /boundary-args > "$out/guest.out"
[[ -s $out/native.out && $(wc -l < "$out/native.out") == $(wc -l < "$out/guest.out") ]] ||
    { echo 'boundary: the two runs printed different numbers of probes' >&2; exit 1; }
join -t= <(sort -t= -k1,1 "$out/native.out") <(sort -t= -k1,1 "$out/guest.out") | awk -F= '$2 != $3 { print $1 }' | sort > "$out/differ"
sed 's/#.*//; s/[[:space:]]*$//; /^$/d' tests/boundary-args.known | sort > "$out/known"
new=$(comm -23 "$out/differ" "$out/known"); fixed=$(comm -13 "$out/differ" "$out/known")
for probe in $new; do
    echo "boundary: $probe: Linux $(grep "^$probe=" "$out/native.out" | cut -d= -f2), pi-linux $(grep "^$probe=" "$out/guest.out" | cut -d= -f2)"
done
for probe in $fixed; do echo "boundary: $probe agrees with Linux now: remove it from tests/boundary-args.known"; done
echo "boundary: $(wc -l < "$out/native.out" | tr -d ' ') probes, $(wc -l < "$out/differ" | tr -d ' ') differ from Linux, $(wc -l < "$out/known" | tr -d ' ') known"
[[ -z $new && -z $fixed ]]
