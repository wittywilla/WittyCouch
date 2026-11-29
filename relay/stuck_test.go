// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package relay

import (
	"os/exec"
	"testing"
	"time"

	"github.com/wittywilla/wittycouch/relay/fakehost"
)

type nopSink struct{}

func (nopSink) Video(bool, uint32, []byte)    {}
func (nopSink) Audio([]byte)                  {}
func (nopSink) Rumble(uint16, uint16, uint16) {}
func (nopSink) Event(Event)                   {}

// A host program that's alive but stopped reading its input, once a viewer's typing has filled the
// pipe, held Close for good: the quit message blocked before the kill timer began. With it, the
// session, ending it, and the server's stop all hung. Input is dropped rather than queued behind it.
func TestCloseEndsAHostThatStoppedReading(t *testing.T) {
	opts := fakeOptions(t, "stuck")
	h, err := StartHostWith(opts.Program, nil, func(c *exec.Cmd) { c.Env = append(c.Env, fakehost.Env+"=stuck") }, nil, nopSink{})
	if err != nil {
		t.Fatal(err)
	}
	msg := append([]byte{CmdText}, make([]byte, 256)...)
	for i := range msg[1:] {
		msg[i+1] = 'a'
	}
	stop := make(chan struct{})
	typed := make(chan struct{})
	go func() {
		defer close(typed)
		for {
			select {
			case <-stop:
				return
			default:
				_ = h.Input(msg)
			}
		}
	}()
	time.Sleep(time.Second)
	// Input doesn't wait behind a pipe that's full.
	start := time.Now()
	for i := 0; i < 10; i++ {
		_ = h.Input(msg)
	}
	if d := time.Since(start); d > 3*time.Second {
		t.Errorf("input waited %v behind a host that isn't reading", d)
	}
	done := make(chan struct{})
	go func() { h.Close(); close(done) }()
	select {
	case <-done:
	case <-time.After(10 * time.Second):
		t.Fatal("Close still waiting after 10 s")
	}
	close(stop)
	<-typed
}
