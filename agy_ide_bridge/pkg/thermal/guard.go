package thermal

import (
	"encoding/json"
	"net/http"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"
)

// DefaultIdleTimeoutMinutes is the default idle timeout for heavy CLI agent processes.
const DefaultIdleTimeoutMinutes = 7

// AgentState captures live status for one managed CLI agent runner.
type AgentState struct {
	Name        string    `json:"name"`
	ActiveTurns int       `json:"active_turns"`
	LastActive  time.Time `json:"last_active"`
	Running     bool      `json:"running"`
	Evictions   int       `json:"evictions"`
}

type entry struct {
	name        string
	stopFn      func()
	activeTurns int
	lastActive  time.Time
	running     bool
	evictions   int
}

// Guard enforces Pezo's mobile thermal and RAM policy:
//   - At most MaxConcurrent heavy CLI agents running simultaneously (default 1).
//   - Automatically stops idle CLI agent processes after IdleTimeout (default 7 min),
//     while never terminating an agent with an active in-flight turn.
type Guard struct {
	mu            sync.Mutex
	enabled       bool
	maxConcurrent int
	idleTimeout   time.Duration
	agents        map[string]*entry
	nowFn         func() time.Time
	stopCh        chan struct{}
	startOnce     sync.Once
	stopOnce      sync.Once
}

// NewFromEnv initializes a Guard from PEZO_THERMAL_GUARD and PEZO_IDLE_AGENT_TIMEOUT_MINS.
func NewFromEnv() *Guard {
	enabled := true
	if raw := strings.TrimSpace(os.Getenv("PEZO_THERMAL_GUARD")); raw != "" {
		enabled = raw != "0" && !strings.EqualFold(raw, "false")
	}
	mins := DefaultIdleTimeoutMinutes
	if raw := strings.TrimSpace(os.Getenv("PEZO_IDLE_AGENT_TIMEOUT_MINS")); raw != "" {
		if v, err := strconv.Atoi(raw); err == nil {
			if v == 0 {
				enabled = false
			} else if v < 3 {
				mins = 3
			} else if v > 30 {
				mins = 30
			} else {
				mins = v
			}
		}
	}
	return New(enabled, 1, time.Duration(mins)*time.Minute)
}

// New constructs a Guard with explicit policy settings.
func New(enabled bool, maxConcurrent int, idleTimeout time.Duration) *Guard {
	if maxConcurrent < 1 {
		maxConcurrent = 1
	}
	return &Guard{
		enabled:       enabled,
		maxConcurrent: maxConcurrent,
		idleTimeout:   idleTimeout,
		agents:        make(map[string]*entry),
		nowFn:         time.Now,
		stopCh:        make(chan struct{}),
	}
}

// Register binds a named CLI agent and its graceful stop callback to the guard.
func (g *Guard) Register(name string, stopFn func()) {
	g.mu.Lock()
	defer g.mu.Unlock()
	e, ok := g.agents[name]
	if !ok {
		e = &entry{name: name, lastActive: g.nowFn()}
		g.agents[name] = e
	}
	e.stopFn = stopFn
}

// MarkRunning marks whether an agent's backing process is currently alive.
func (g *Guard) MarkRunning(name string, running bool) {
	g.mu.Lock()
	defer g.mu.Unlock()
	e := g.ensureLocked(name)
	e.running = running
	if running {
		e.lastActive = g.nowFn()
	}
}

// TouchActivity updates the idle clock for an agent.
func (g *Guard) TouchActivity(name string) {
	g.mu.Lock()
	defer g.mu.Unlock()
	e := g.ensureLocked(name)
	e.lastActive = g.nowFn()
	e.running = true
}

// MarkTurnActive adjusts the count of active in-flight turns for an agent.
func (g *Guard) MarkTurnActive(name string, delta int) {
	g.mu.Lock()
	defer g.mu.Unlock()
	e := g.ensureLocked(name)
	e.activeTurns += delta
	if e.activeTurns < 0 {
		e.activeTurns = 0
	}
	e.lastActive = g.nowFn()
	if delta > 0 {
		e.running = true
	}
}

// AcquireSlot ensures at most maxConcurrent heavy CLI agents run by stopping
// other idle agents before launching `name`. Never kills agents with active turns.
// Returns the names of evicted agents.
func (g *Guard) AcquireSlot(name string) []string {
	var toStop []*entry
	var evicted []string

	g.mu.Lock()
	target := g.ensureLocked(name)
	target.running = true
	target.lastActive = g.nowFn()

	if g.enabled {
		runningCount := 0
		for _, e := range g.agents {
			if e.running {
				runningCount++
			}
		}
		if runningCount > g.maxConcurrent {
			for _, e := range g.agents {
				if e.name == name || !e.running || e.activeTurns > 0 {
					continue
				}
				e.running = false
				e.evictions++
				evicted = append(evicted, e.name)
				toStop = append(toStop, e)
				runningCount--
				if runningCount <= g.maxConcurrent {
					break
				}
			}
		}
	}
	g.mu.Unlock()

	for _, e := range toStop {
		if e.stopFn != nil {
			e.stopFn()
		}
	}
	return evicted
}

// ReapIdle stops all idle agents whose inactivity exceeds idleTimeout.
// Returns the names of stopped agents.
func (g *Guard) ReapIdle() []string {
	var toStop []*entry
	var stopped []string

	g.mu.Lock()
	if g.enabled && g.idleTimeout > 0 {
		now := g.nowFn()
		for _, e := range g.agents {
			if !e.running || e.activeTurns > 0 {
				continue
			}
			if now.Sub(e.lastActive) >= g.idleTimeout {
				e.running = false
				e.evictions++
				stopped = append(stopped, e.name)
				toStop = append(toStop, e)
			}
		}
	}
	g.mu.Unlock()

	for _, e := range toStop {
		if e.stopFn != nil {
			e.stopFn()
		}
	}
	return stopped
}

// StartReaper starts the background idle reaper goroutine.
func (g *Guard) StartReaper(interval time.Duration) {
	if interval <= 0 {
		interval = 30 * time.Second
	}
	g.startOnce.Do(func() {
		go func() {
			ticker := time.NewTicker(interval)
			defer ticker.Stop()
			for {
				select {
				case <-ticker.C:
					g.ReapIdle()
				case <-g.stopCh:
					return
				}
			}
		}()
	})
}

// Stop terminates the background reaper goroutine cleanly.
func (g *Guard) Stop() {
	g.stopOnce.Do(func() { close(g.stopCh) })
}

// Snapshot returns a JSON-friendly status summary of the guard.
func (g *Guard) Snapshot() map[string]any {
	g.mu.Lock()
	defer g.mu.Unlock()
	list := make([]AgentState, 0, len(g.agents))
	for _, e := range g.agents {
		list = append(list, AgentState{
			Name:        e.name,
			ActiveTurns: e.activeTurns,
			LastActive:  e.lastActive,
			Running:     e.running,
			Evictions:   e.evictions,
		})
	}
	return map[string]any{
		"enabled":              g.enabled,
		"max_concurrent":       g.maxConcurrent,
		"idle_timeout_minutes": int(g.idleTimeout.Minutes()),
		"agents":               list,
	}
}

// ServeHTTP exposes read-only guard status on /api/thermal/status.
func (g *Guard) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(g.Snapshot())
}

func (g *Guard) ensureLocked(name string) *entry {
	e, ok := g.agents[name]
	if !ok {
		e = &entry{name: name, lastActive: g.nowFn()}
		g.agents[name] = e
	}
	return e
}
