#!/bin/sh
# Same command body on native Alpine and writable pi-linux.
set -eu
export GOMAXPROCS=4 CGO_ENABLED=0 GOTOOLCHAIN=local CARGO_BUILD_JOBS=2
export npm_config_audit=false npm_config_fund=false npm_config_fetch_retries=0 npm_config_fetch_timeout=30000
export GOSUMDB=sum.golang.org CARGO_NET_RETRY=0 CARGO_HTTP_TIMEOUT=30
cd /step8
case "$1" in
    node) exec node -e 'console.log([1, 2, 3].reduce((a, b) => a + b))' ;;
    v8) exec node --allow-natives-syntax jit.cjs ;;
    npm-install) cd js; exec npm install ;;
    npm-test) cd js; exec npm test ;;
    go-version) exec go version ;;
    go-build) cd go; go build -o probe .; exec ./probe ;;
    go-test) cd go; exec go test -count=1 -v . ;;
    go-download) cd go-dep; exec go mod download -json rsc.io/quote@v1.5.2 ;;
    go-prebuilt) exec /step8/go-probe ;;
    go-preempt) exec /step8/go-probe.test -test.v -test.timeout=10s ;;
    rust-version) rustc --version; exec cargo --version ;;
    cargo-new) mkdir -p rust; cd rust; cargo new --vcs none tiny; cp ../rust-main.rs tiny/src/main.rs ;;
    cargo-build) cd rust/tiny; cargo build; exec target/debug/tiny ;;
    cargo-test) cd rust/tiny; exec cargo test ;;
    cargo-crate) cd rust-dep; cargo build; exec target/debug/probe ;;
    gh) exec /step8/bin/gh --version ;;
    rg) exec /step8/bin/rg -n '^alpha' lines.txt ;;
    uv-musl|uv-gnu) exec "/step8/bin/$1" --version ;;
    jq) exec /step8/bin/jq -c '.x | add' data.json ;;
    download-jq)
        curl -fsSL --max-time 45 -o jq.download https://github.com/jqlang/jq/releases/download/jq-1.8.1/jq-linux-arm64
        printf '%s  %s\n' 6bc62f25981328edd3cfcfe6fe51b073f2d7e7710d7ef7fcdac28d4e384fc3d4 jq.download | sha256sum -c -
        chmod 755 jq.download
        exec ./jq.download -c '.x | add' data.json
        ;;
    upstream-node) exec /step8/bin/node -e 'console.log([1, 2, 3].reduce((a, b) => a + b))' ;;
    *) exit 2 ;;
esac
