package thermal

import (
	"testing"
	"time"
)

func TestAcquireSlotEvictsIdleOnly(t *testing.T) {
	g := New(true, 1, 7*time.Minute)
	stopped := map[string]int{}
	g.Register("opencode", func() { stopped["opencode"]++ })
	g.Register("claude", func() { stopped["claude"]++ })
	g.Register("codex", func() { stopped["codex"]++ })

	g.AcquireSlot("opencode")
	// opencode is idle -> acquiring claude must evict opencode
	evicted := g.AcquireSlot("claude")
	if len(evicted) != 1 || evicted[0] != "opencode" {
		t.Fatalf("expected opencode evicted, got %v", evicted)
	}
	if stopped["opencode"] != 1 {
		t.Fatalf("expected opencode stop callback once, got %d", stopped["opencode"])
	}

	// claude now has an active turn -> acquiring codex must NOT kill claude
	g.MarkTurnActive("claude", 1)
	evicted2 := g.AcquireSlot("codex")
	if len(evicted2) != 0 {
		t.Fatalf("expected no eviction when claude has active turn, got %v", evicted2)
	}
	if stopped["claude"] != 0 {
		t.Fatalf("expected claude stop callback 0, got %d", stopped["claude"])
	}
}

func TestReapIdleSkipsActiveTurns(t *testing.T) {
	now := time.Date(2026, 12, 31, 10, 0, 0, 0, time.UTC)
	g := New(true, 1, 5*time.Minute)
	g.nowFn = func() time.Time { return now }

	stopped := map[string]int{}
	g.Register("idle-agent", func() { stopped["idle-agent"]++ })
	g.Register("busy-agent", func() { stopped["busy-agent"]++ })

	g.TouchActivity("idle-agent")
	g.MarkTurnActive("busy-agent", 1)

	// Advance past idle timeout
	now = now.Add(6 * time.Minute)
	reaped := g.ReapIdle()
	if len(reaped) != 1 || reaped[0] != "idle-agent" {
		t.Fatalf("expected only idle-agent reaped, got %v", reaped)
	}
	if stopped["busy-agent"] != 0 {
		t.Fatalf("expected busy-agent preserved, stop count=%d", stopped["busy-agent"])
	}
}

func TestDisabledGuardDoesNotEvict(t *testing.T) {
	g := New(false, 1, 1*time.Minute)
	g.Register("a", func() { t.Fatal("must not stop a") })
	g.Register("b", func() { t.Fatal("must not stop b") })
	g.AcquireSlot("a")
	g.AcquireSlot("b")
	if reaped := g.ReapIdle(); len(reaped) != 0 {
		t.Fatalf("expected none reaped, got %v", reaped)
	}
}
