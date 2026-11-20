package main

import (
	"runtime"
	"sync/atomic"
	"testing"
	"time"
)

func TestLoopback(t *testing.T) {
	if body, err := run(); err != nil || body != "hello step8" {
		t.Fatalf("got %q, %v", body, err)
	}
}

func TestAsyncPreemption(t *testing.T) {
	old := runtime.GOMAXPROCS(1)
	defer runtime.GOMAXPROCS(old)
	var stop atomic.Bool
	started, done := make(chan struct{}), make(chan struct{})
	go func() {
		close(started)
		for !stop.Load() {
		}
		close(done)
	}()
	<-started
	time.Sleep(20 * time.Millisecond)
	stop.Store(true)
	<-done
}
