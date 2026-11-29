# The S24 speed workloads, shared by the Mac calibration and the phone driver.
# Each is one /bin/sh -c text run in the guest; WORK_<name> is its command.
# go_build is cold every time (its own cache in the store, cleared); go_test uses
# the default cache, primed once by PRIME (untimed), so it times the go command,
# one compile, the link and the test run; bc is the BusyBox suite pipeline at
# bound 4096. PRIME also runs every workload once so that no timed run is the
# first to read its files from flash.
GO_ENV='export HOME=/root CGO_ENABLED=0 GOFLAGS=-buildvcs=false GOTOOLCHAIN=local GOPROXY=off'
WORK_go_build="$GO_ENV GOCACHE=/root/.cache/gocache-cold; rm -rf /root/.cache/gocache-cold; cd /w/small && go build -o /tmp/small . && /tmp/small"
WORK_go_test="$GO_ENV; cd /w/lib && go test -count=1 ./..."
WORK_bc='data=$(busybox cat /w/bc.in); busybox echo -ne "$data" | eval "bc 2>&1 | bc 2>&1 | md5sum 2>&1"'
WORK_python='python3 /w/loop.py'
PRIME="( $WORK_go_build ) && ( $GO_ENV; cd /w/lib && go test -count=1 ./... ) && ( $WORK_bc ) && ( $WORK_python )"
WORKS=(go_build go_test bc python)
# Expected last line of output, checked on every run.
EXPECT_go_build='small'
EXPECT_go_test_prefix='ok  	lib'
EXPECT_bc='1212ac0fd268dd00a5da993ad0f9832e  -'
EXPECT_python='3999997'
