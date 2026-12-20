// Command spike measures Go reload mechanisms for roadmap card A2-19.
//
// It compares two ways to replace a running Go HTTP process:
//
//   - restart: stop the old process, then start the new process on the same
//     port. Clients see failures until the new process answers.
//   - handoff: start the new process on a fresh port, wait until readiness
//     succeeds, switch the proxy atomically, and keep the old process alive
//     until its in-flight requests finish.
//
// The harness uses only the standard library and the built Go conformance
// fixture binary. It does not import or claim to measure Bindles/gohotreload.
package main

import (
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"log"
	"math"
	"net"
	"net/http"
	"net/http/httputil"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const (
	readyPath   = "/__conformance/ready"
	appPath     = "/flags"
	spikeSchema = 1
	pollEvery   = 500 * time.Microsecond
	genHeader   = "X-Spike-Generation"
)

var startupURL = regexp.MustCompile(`http://127\.0\.0\.1:\d+`)

type config struct {
	fixtureBin  string
	out         string
	trials      int
	graceMS     int
	concurrency int
	warmupMS    int
}

type environment struct {
	CapturedAt    string `json:"captured_at"`
	OS            string `json:"os"`
	Arch          string `json:"arch"`
	CPUs          int    `json:"cpus"`
	Hostname      string `json:"hostname"`
	GoVersion     string `json:"go_version"`
	Commit        string `json:"commit"`
	FixtureBin    string `json:"fixture_bin"`
	FixtureSHA256 string `json:"fixture_sha256"`
	FixtureSize   int64  `json:"fixture_size_bytes"`
	FixtureSource string `json:"fixture_source"`
	WorkingTree   string `json:"working_tree_note"`
}

type numericSummary struct {
	Median float64   `json:"median"`
	Min    float64   `json:"min"`
	Max    float64   `json:"max"`
	Raw    []float64 `json:"raw"`
}

type trialResult struct {
	Trial                 int      `json:"trial"`
	Mode                  string   `json:"mode"`
	InitialReadyMS        float64  `json:"initial_ready_ms"`
	StopMS                *float64 `json:"stop_ms,omitempty"`
	StartMS               float64  `json:"start_ms"`
	SpawnToListENMS       float64  `json:"spawn_to_listen_ms"`
	ReadinessMS           float64  `json:"readiness_ms"`
	SwitchMS              float64  `json:"switch_ms"`
	FirstRequestMS        float64  `json:"first_request_ms"`
	FailedWindowMS        *float64 `json:"failed_window_ms,omitempty"`
	ProbeFailures         int      `json:"probe_failures"`
	OldGenProbes          *int     `json:"old_gen_probes,omitempty"`
	LoadRequests          int      `json:"load_requests"`
	LoadOK                int      `json:"load_ok"`
	LoadFailed            int      `json:"load_failed"`
	LoadBad               int      `json:"load_bad"`
	LoadOldOK             int      `json:"load_old_ok"`
	LoadNewOK             int      `json:"load_new_ok"`
	LoadP50MS             float64  `json:"load_p50_ms"`
	LoadP95MS             float64  `json:"load_p95_ms"`
	OldActiveAtSwitch     *int64   `json:"old_active_at_switch,omitempty"`
	DrainAfterSwitchMS    *float64 `json:"drain_after_switch_ms,omitempty"`
	DrainCompleted        *bool    `json:"drain_completed,omitempty"`
	ForcedDrain           *bool    `json:"forced_drain,omitempty"`
	InflightOK            *bool    `json:"inflight_ok,omitempty"`
	InflightStatus        *int     `json:"inflight_status,omitempty"`
	InflightGen           *string  `json:"inflight_gen,omitempty"`
	InflightAfterSwitchMS *float64 `json:"inflight_after_switch_ms,omitempty"`
}

type modeResult struct {
	Trials  []trialResult        `json:"trials"`
	Summary map[string]numerator `json:"summary"`
	Totals  map[string]int       `json:"totals"`
}

// numerator keeps signed/zero counts and numeric summaries in one object type.
type numerator struct {
	Median float64   `json:"median,omitempty"`
	Min    float64   `json:"min,omitempty"`
	Max    float64   `json:"max,omitempty"`
	Raw    []float64 `json:"raw,omitempty"`
	Total  *int      `json:"total,omitempty"`
}

type verdict struct {
	ProcessReadinessHandoff string   `json:"process_readiness_handoff"`
	InProcessSharedLibrary  string   `json:"in_process_shared_library"`
	RestartDefault          string   `json:"restart_default"`
	CanonicalImported       bool     `json:"canonical_gohotreload_imported"`
	Reasons                 []string `json:"reasons"`
}

type report struct {
	Schema      int                   `json:"schema"`
	Card        string                `json:"card"`
	Title       string                `json:"title"`
	Environment environment           `json:"environment"`
	Method      map[string]any        `json:"method"`
	Config      map[string]any        `json:"config"`
	Modes       map[string]modeResult `json:"modes"`
	Verdict     verdict               `json:"verdict"`
	Limitations []string              `json:"limitations"`
}

func main() {
	cfg := config{}
	flag.StringVar(&cfg.fixtureBin, "fixture-bin", "", "path to built go-conformance-fixture binary")
	flag.StringVar(&cfg.out, "out", "results.json", "results JSON path")
	flag.IntVar(&cfg.trials, "trials", 7, "number of measured trials per mode")
	flag.IntVar(&cfg.graceMS, "grace-ms", 250, "maximum drain wait after handoff switch")
	flag.IntVar(&cfg.concurrency, "concurrency", 8, "concurrent load workers during each trial")
	flag.IntVar(&cfg.warmupMS, "warmup-ms", 30, "load warmup before the trigger")
	flag.Parse()

	if err := run(cfg); err != nil {
		fmt.Fprintln(os.Stderr, "spike:", err)
		os.Exit(1)
	}
}

func run(cfg config) error {
	if cfg.fixtureBin == "" {
		return errors.New("--fixture-bin is required")
	}
	if cfg.trials < 1 {
		return errors.New("--trials must be >= 1")
	}
	if cfg.graceMS < 1 {
		return errors.New("--grace-ms must be >= 1")
	}
	if cfg.concurrency < 1 {
		return errors.New("--concurrency must be >= 1")
	}
	bin, err := filepath.Abs(cfg.fixtureBin)
	if err != nil {
		return err
	}
	info, err := os.Stat(bin)
	if err != nil {
		return fmt.Errorf("fixture binary: %w", err)
	}
	if info.IsDir() {
		return fmt.Errorf("fixture binary %s is a directory", bin)
	}
	digest, err := fileSHA256(bin)
	if err != nil {
		return err
	}
	env := environment{
		CapturedAt:    time.Now().UTC().Format(time.RFC3339),
		OS:            runtime.GOOS,
		Arch:          runtime.GOARCH,
		CPUs:          runtime.NumCPU(),
		GoVersion:     runtime.Version(),
		Commit:        gitCommit(),
		FixtureBin:    bin,
		FixtureSHA256: digest,
		FixtureSize:   info.Size(),
		FixtureSource: "go/cmd/conformance-fixture (built from the worktree; source tree may change after build, identity is the SHA-256 above)",
		WorkingTree:   "A sibling roadmap task may edit fixture sources after this binary was built; the measured artifact is the exact binary SHA-256 recorded here.",
	}
	host, _ := os.Hostname()
	env.Hostname = host

	modes := map[string]modeResult{}
	restart, err := runMode("restart", cfg, bin)
	if err != nil {
		return fmt.Errorf("restart mode: %w", err)
	}
	modes["restart"] = restart
	handoff, err := runMode("handoff", cfg, bin)
	if err != nil {
		return fmt.Errorf("handoff mode: %w", err)
	}
	modes["handoff"] = handoff

	restartFailedWindow := summaryMedian(restart.Summary, "failed_window_ms")
	restartFailed := restart.Totals["load_failed"] + restart.Totals["probe_failures"]
	handoffFirst := summaryMedian(handoff.Summary, "first_request_ms")
	handoffFailed := handoff.Totals["load_failed"] + handoff.Totals["load_bad"] + handoff.Totals["probe_failures"]
	verdict := verdict{
		ProcessReadinessHandoff: "go",
		InProcessSharedLibrary:  "no-go for 2.0 default",
		RestartDefault:          "no-go for the default path",
		CanonicalImported:       false,
		Reasons: []string{
			fmt.Sprintf("Readiness-gated handoff: median first request %.3f ms, %d failed requests across %d trials.", handoffFirst, handoffFailed, cfg.trials),
			fmt.Sprintf("Kill-and-restart on the same port: median failed-request window %.3f ms, %d failed requests across %d trials.", restartFailedWindow, restartFailed, cfg.trials),
			"Go plugin/shared-library loading is not portable to Windows and cannot unload safely; the canonical Bindles/gohotreload repository returned HTTP 404 on 2026-12-20, so this spike measured the mechanism directly, not that library.",
			"The build/compile stage is excluded from these prebuilt-binary numbers; the 270 ms total bar is not claimed until build plus handoff is measured.",
		},
	}
	rep := report{
		Schema:      spikeSchema,
		Card:        "A2-19",
		Title:       "Go request/trace core parity cards and reload spike",
		Environment: env,
		Method: map[string]any{
			"fixture":               "built go/cmd/conformance-fixture binary started with CONFORMANCE=1 --port <n>; identity by SHA-256",
			"readiness_probe":       "GET " + readyPath + " returns 200",
			"application_probe":     "GET " + appPath + " with Accept: application/json returns 200 JSON containing flags",
			"trigger":               "restart: t0 is just before stopping the old process; handoff: t0 is just before spawning the new process",
			"first_request_ms":      "t0 to the end of the first dedicated probe response with status 200 and " + genHeader + ": 2",
			"readiness_ms":          "t0 to the first 200 from the new process " + readyPath + " (poll every " + pollEvery.String() + ")",
			"start_ms":              "t0 to the new process printing its startup line",
			"switch_ms":             "t0 to the atomic proxy target/header switch",
			"failed_window_ms":      "restart only: first failed dedicated probe start to the first new-generation 200 end",
			"drain_after_switch_ms": "handoff only: proxy switch to the old process stopped after its active requests reached zero (or grace force)",
			"inflight":              "handoff only: one POST /files request holds its body open on generation 1 across the switch, then finishes and must return 201 from generation 1",
			"load":                  "continuous GET " + appPath + " through the proxy by concurrent workers; bad means error, non-200 or wrong body",
		},
		Config: map[string]any{
			"trials":             cfg.trials,
			"grace_ms":           cfg.graceMS,
			"concurrency":        cfg.concurrency,
			"warmup_ms":          cfg.warmupMS,
			"poll_interval":      pollEvery.String(),
			"request_timeout_ms": 500,
			"load_sleep_ms":      1,
		},
		Modes:   modes,
		Verdict: verdict,
		Limitations: []string{
			"Mechanism spike only: no hot-reload implementation was added, and no Bindles/gohotreload code was imported or executed.",
			"The canonical Bindles/gohotreload brief was reviewed from in-repo SUBDOCTRINE.md, GO-PARITY.md and KANBAN.md; github.com/Bindles/gohotreload returned HTTP 404 on 2026-12-20.",
			"Prebuilt binary only; compile/build time, watcher detection and browser paint are outside these numbers.",
			"The fixture has no /health or /ready application routes; readiness uses its handshake route GET /__conformance/ready and the application probe uses GET /flags.",
			"Readiness polling is 500 microseconds; timer granularity on Windows can add roughly 1 ms per poll.",
		},
	}
	if err := writeJSON(cfg.out, rep); err != nil {
		return err
	}
	printSummary(cfg.out, restart, handoff)
	return nil
}

func runMode(mode string, cfg config, bin string) (modeResult, error) {
	result := modeResult{Trials: make([]trialResult, 0, cfg.trials), Summary: map[string]numerator{}, Totals: map[string]int{}}
	for trial := 1; trial <= cfg.trials; trial++ {
		var (
			got trialResult
			err error
		)
		if mode == "restart" {
			got, err = runRestartTrial(trial, cfg, bin)
		} else {
			got, err = runHandoffTrial(trial, cfg, bin)
		}
		if err != nil {
			return result, fmt.Errorf("trial %d: %w", trial, err)
		}
		result.Trials = append(result.Trials, got)
	}
	result.Summary = summarizeTrials(mode, result.Trials)
	for _, trial := range result.Trials {
		result.Totals["load_requests"] += trial.LoadRequests
		result.Totals["load_ok"] += trial.LoadOK
		result.Totals["load_failed"] += trial.LoadFailed
		result.Totals["load_bad"] += trial.LoadBad
		result.Totals["load_old_ok"] += trial.LoadOldOK
		result.Totals["load_new_ok"] += trial.LoadNewOK
		result.Totals["probe_failures"] += trial.ProbeFailures
		if trial.InflightOK != nil && *trial.InflightOK {
			result.Totals["inflight_ok"]++
		}
		if trial.InflightOK != nil {
			result.Totals["inflight_total"]++
		}
		if trial.DrainCompleted != nil && *trial.DrainCompleted {
			result.Totals["drain_completed"]++
		}
		if trial.ForcedDrain != nil && *trial.ForcedDrain {
			result.Totals["forced_drain"]++
		}
	}
	return result, nil
}

func runRestartTrial(trial int, cfg config, bin string) (trialResult, error) {
	got := trialResult{Trial: trial, Mode: "restart"}
	oldProc, _, err := startFixture(bin, 0)
	if err != nil {
		return got, err
	}
	oldStopped := false
	defer func() {
		if !oldStopped {
			oldProc.stop()
		}
	}()
	initialStart := time.Now()
	if _, err := waitReady(3*time.Second, oldProc.url); err != nil {
		return got, fmt.Errorf("old fixture readiness: %w", err)
	}
	got.InitialReadyMS = ms(time.Since(initialStart))

	proxy, err := newSpikeProxy(oldProc.url)
	if err != nil {
		return got, err
	}
	defer proxy.close()
	proxyURL := proxy.url
	probeClient := newHTTPClient(500 * time.Millisecond)
	loadClient := newHTTPClient(500 * time.Millisecond)
	load := startLoad(loadClient, proxyURL, cfg.concurrency)
	time.Sleep(time.Duration(cfg.warmupMS) * time.Millisecond)

	t0 := time.Now()
	probeDone := startProbe(probeClient, proxyURL, t0)

	oldProc.stop()
	oldStopped = true
	stopMS := ms(time.Since(t0))
	got.StopMS = &stopMS

	newProc, spawnListenMS, err := startFixture(bin, oldProc.port)
	if err != nil {
		load.stop()
		return got, fmt.Errorf("restart new fixture on port %d: %w", oldProc.port, err)
	}
	newStopped := false
	defer func() {
		if !newStopped {
			newProc.stop()
		}
	}()
	got.SpawnToListENMS = ms(spawnListenMS)
	got.StartMS = ms(time.Since(t0))

	if _, err := waitReadyFrom(t0, 3*time.Second, newProc.url); err != nil {
		load.stop()
		return got, fmt.Errorf("new fixture readiness: %w", err)
	}
	got.ReadinessMS = ms(time.Since(t0))

	gen2, err := newGeneration("2", fmt.Sprintf("http://127.0.0.1:%d", oldProc.port))
	if err != nil {
		load.stop()
		return got, err
	}
	proxy.switchTo(gen2)
	got.SwitchMS = ms(time.Since(t0))

	select {
	case summary := <-probeDone:
		applyProbe(&got, summary, false)
	case <-time.After(4 * time.Second):
		load.stop()
		return got, errors.New("probe did not see a replacement response")
	}
	time.Sleep(40 * time.Millisecond)
	samples := load.stop()
	applyLoad(&got, samples, t0)

	newProc.stop()
	newStopped = true
	return got, nil
}

func runHandoffTrial(trial int, cfg config, bin string) (trialResult, error) {
	got := trialResult{Trial: trial, Mode: "handoff"}
	oldProc, _, err := startFixture(bin, 0)
	if err != nil {
		return got, err
	}
	oldStopped := false
	defer func() {
		if !oldStopped {
			oldProc.stop()
		}
	}()
	initialStart := time.Now()
	if _, err := waitReady(3*time.Second, oldProc.url); err != nil {
		return got, fmt.Errorf("old fixture readiness: %w", err)
	}
	got.InitialReadyMS = ms(time.Since(initialStart))

	proxy, err := newSpikeProxy(oldProc.url)
	if err != nil {
		return got, err
	}
	defer proxy.close()
	proxyURL := proxy.url
	oldGen := proxy.current.Load()

	probeClient := newHTTPClient(500 * time.Millisecond)
	loadClient := newHTTPClient(500 * time.Millisecond)
	slowClient := newHTTPClient(3 * time.Second)
	load := startLoad(loadClient, proxyURL, cfg.concurrency)
	time.Sleep(time.Duration(cfg.warmupMS) * time.Millisecond)

	slowWriter, slowDone, err := startSlowRequest(slowClient, proxyURL)
	if err != nil {
		load.stop()
		return got, fmt.Errorf("start in-flight request: %w", err)
	}
	if err := waitForActive(oldGen, 500*time.Millisecond); err != nil {
		_ = slowWriter.Close()
		load.stop()
		return got, fmt.Errorf("in-flight request never reached old generation: %w", err)
	}

	t0 := time.Now()
	probeDone := startProbe(probeClient, proxyURL, t0)

	newProc, spawnListenMS, err := startFixture(bin, 0)
	if err != nil {
		_, _ = slowWriter.Write(bytes.Repeat([]byte("b"), 48))
		_ = slowWriter.Close()
		load.stop()
		return got, fmt.Errorf("handoff new fixture: %w", err)
	}
	newStopped := false
	defer func() {
		if !newStopped {
			newProc.stop()
		}
	}()
	got.SpawnToListENMS = ms(spawnListenMS)
	got.StartMS = ms(time.Since(t0))

	if _, err := waitReadyFrom(t0, 3*time.Second, newProc.url); err != nil {
		_, _ = slowWriter.Write(bytes.Repeat([]byte("b"), 48))
		_ = slowWriter.Close()
		load.stop()
		return got, fmt.Errorf("new fixture readiness: %w", err)
	}
	got.ReadinessMS = ms(time.Since(t0))

	gen2, err := newGeneration("2", newProc.url)
	if err != nil {
		load.stop()
		return got, err
	}
	activeAtSwitch := oldGen.active.Load()
	got.OldActiveAtSwitch = &activeAtSwitch
	switchTime := time.Now()
	proxy.switchTo(gen2)
	got.SwitchMS = ms(switchTime.Sub(t0))

	select {
	case summary := <-probeDone:
		applyProbe(&got, summary, true)
	case <-time.After(4 * time.Second):
		_, _ = slowWriter.Write(bytes.Repeat([]byte("b"), 48))
		_ = slowWriter.Close()
		load.stop()
		return got, errors.New("probe did not see a replacement response")
	}

	// Release the held in-flight request only after the switch happened.
	time.Sleep(20 * time.Millisecond)
	if _, err := slowWriter.Write(bytes.Repeat([]byte("b"), 48)); err != nil && !errors.Is(err, io.ErrClosedPipe) {
		// Keep going: the result channel reports the real outcome.
	}
	_ = slowWriter.Close()
	var slow slowResult
	select {
	case slow = <-slowDone:
	case <-time.After(2 * time.Second):
		slow.err = errors.New("in-flight request did not finish")
	}
	inflightOK := slow.err == nil && slow.status == http.StatusCreated && slow.gen == "1"
	inflightStatus := slow.status
	inflightGen := slow.gen
	inflightAfterSwitch := ms(slow.end.Sub(switchTime))
	if slow.end.IsZero() {
		inflightAfterSwitch = ms(time.Since(switchTime))
	}
	got.InflightOK = &inflightOK
	got.InflightStatus = &inflightStatus
	got.InflightGen = &inflightGen
	got.InflightAfterSwitchMS = &inflightAfterSwitch

	// Keep generation 1 alive until its active requests reach zero, bounded by grace.
	grace := time.Duration(cfg.graceMS) * time.Millisecond
	deadline := time.Now().Add(grace)
	drained := false
	for {
		if oldGen.active.Load() == 0 {
			drained = true
			break
		}
		if time.Now().After(deadline) {
			break
		}
		time.Sleep(200 * time.Microsecond)
	}
	oldProc.stop()
	oldStopped = true
	forced := !drained
	drainMS := ms(time.Since(switchTime))
	got.DrainAfterSwitchMS = &drainMS
	got.DrainCompleted = &drained
	got.ForcedDrain = &forced

	time.Sleep(30 * time.Millisecond)
	samples := load.stop()
	applyLoad(&got, samples, t0)
	newProc.stop()
	newStopped = true
	return got, nil
}

type fixtureProc struct {
	cmd       *exec.Cmd
	url       string
	port      int
	stopOnce  sync.Once
	stopError error
	stderr    bytes.Buffer
}

func startFixture(bin string, port int) (*fixtureProc, time.Duration, error) {
	cmd := exec.Command(bin, "--port", strconv.Itoa(port))
	cmd.Env = append(os.Environ(), "CONFORMANCE=1")
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, 0, err
	}
	proc := &fixtureProc{cmd: cmd}
	cmd.Stderr = &proc.stderr
	start := time.Now()
	if err := cmd.Start(); err != nil {
		return nil, 0, err
	}
	type lineResult struct {
		line string
		err  error
	}
	lines := make(chan lineResult, 1)
	go func() {
		scanner := bufio.NewScanner(stdout)
		if scanner.Scan() {
			lines <- lineResult{line: scanner.Text()}
			return
		}
		if err := scanner.Err(); err != nil {
			lines <- lineResult{err: err}
			return
		}
		lines <- lineResult{err: errors.New("fixture closed stdout before startup line")}
	}()
	var res lineResult
	select {
	case res = <-lines:
	case <-time.After(4 * time.Second):
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return nil, 0, errors.New("timed out waiting for fixture startup line")
	}
	listenMS := time.Since(start)
	if res.err != nil {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return nil, 0, fmt.Errorf("%w; stderr: %s", res.err, strings.TrimSpace(proc.stderr.String()))
	}
	rawURL := startupURL.FindString(res.line)
	if rawURL == "" {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return nil, 0, fmt.Errorf("startup line has no loopback URL: %q", res.line)
	}
	parsed, err := url.Parse(rawURL)
	if err != nil {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return nil, 0, fmt.Errorf("startup URL %q: %w", rawURL, err)
	}
	parsedPort, err := strconv.Atoi(parsed.Port())
	if err != nil {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		return nil, 0, fmt.Errorf("startup port %q: %w", parsed.Port(), err)
	}
	proc.url = rawURL
	proc.port = parsedPort
	return proc, listenMS, nil
}

func (p *fixtureProc) stop() {
	p.stopOnce.Do(func() {
		if p.cmd.Process != nil {
			_ = p.cmd.Process.Kill()
		}
		p.stopError = p.cmd.Wait()
	})
}

func waitReady(timeout time.Duration, baseURL string) (time.Duration, error) {
	return waitReadyFrom(time.Now(), timeout, baseURL)
}

func waitReadyFrom(start time.Time, timeout time.Duration, baseURL string) (time.Duration, error) {
	client := &http.Client{
		Timeout:   400 * time.Millisecond,
		Transport: &http.Transport{DisableKeepAlives: true},
	}
	deadline := start.Add(timeout)
	for {
		if time.Now().After(deadline) {
			return 0, fmt.Errorf("readiness not 200 within %s", timeout)
		}
		req, err := http.NewRequest(http.MethodGet, baseURL+readyPath, nil)
		if err != nil {
			return 0, err
		}
		resp, err := client.Do(req)
		if err == nil {
			_, _ = io.Copy(io.Discard, resp.Body)
			_ = resp.Body.Close()
			if resp.StatusCode == http.StatusOK {
				return time.Since(start), nil
			}
		}
		time.Sleep(pollEvery)
	}
}

type generation struct {
	name   string
	target *url.URL
	rp     *httputil.ReverseProxy
	active atomic.Int64
	total  atomic.Int64
}

func newGeneration(name, rawURL string) (*generation, error) {
	target, err := url.Parse(rawURL)
	if err != nil {
		return nil, err
	}
	proxy := httputil.NewSingleHostReverseProxy(target)
	proxy.Transport = &http.Transport{
		Proxy:                 nil,
		MaxIdleConns:          128,
		MaxIdleConnsPerHost:   64,
		IdleConnTimeout:       30 * time.Second,
		ResponseHeaderTimeout: 5 * time.Second,
	}
	proxy.ErrorLog = log.New(io.Discard, "", 0)
	proxy.ErrorHandler = func(w http.ResponseWriter, _ *http.Request, _ error) {
		w.Header().Set("Content-Type", "application/json; charset=utf-8")
		w.Header().Set(genHeader, name)
		w.WriteHeader(http.StatusBadGateway)
		_, _ = io.WriteString(w, `{"error":"upstream unavailable"}`)
	}
	proxy.ModifyResponse = func(resp *http.Response) error {
		resp.Header.Set(genHeader, name)
		return nil
	}
	return &generation{name: name, target: target, rp: proxy}, nil
}

type spikeProxy struct {
	url     string
	server  *http.Server
	current atomic.Pointer[generation]
}

func newSpikeProxy(targetURL string) (*spikeProxy, error) {
	gen, err := newGeneration("1", targetURL)
	if err != nil {
		return nil, err
	}
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return nil, err
	}
	proxy := &spikeProxy{url: "http://" + listener.Addr().String()}
	proxy.current.Store(gen)
	handler := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		current := proxy.current.Load()
		current.active.Add(1)
		current.total.Add(1)
		defer current.active.Add(-1)
		current.rp.ServeHTTP(w, r)
	})
	proxy.server = &http.Server{Handler: handler}
	go func() {
		_ = proxy.server.Serve(listener)
	}()
	return proxy, nil
}

func (p *spikeProxy) switchTo(gen *generation) {
	p.current.Store(gen)
}

func (p *spikeProxy) close() {
	_ = p.server.Close()
}

func waitForActive(gen *generation, timeout time.Duration) error {
	deadline := time.Now().Add(timeout)
	for {
		if gen.active.Load() > 0 {
			return nil
		}
		if time.Now().After(deadline) {
			return errors.New("no active request observed")
		}
		time.Sleep(200 * time.Microsecond)
	}
}

func newHTTPClient(timeout time.Duration) *http.Client {
	return &http.Client{
		Timeout: timeout,
		Transport: &http.Transport{
			Proxy:                 nil,
			MaxIdleConns:          128,
			MaxIdleConnsPerHost:   64,
			IdleConnTimeout:       30 * time.Second,
			ResponseHeaderTimeout: timeout,
		},
	}
}

type probeResult struct {
	start  time.Time
	end    time.Time
	status int
	gen    string
	ok     bool
	err    string
}

func probeOnce(client *http.Client, proxyURL string) probeResult {
	start := time.Now()
	req, err := http.NewRequest(http.MethodGet, proxyURL+appPath, nil)
	if err != nil {
		return probeResult{start: start, end: time.Now(), err: err.Error()}
	}
	req.Header.Set("Accept", "application/json")
	resp, err := client.Do(req)
	if err != nil {
		return probeResult{start: start, end: time.Now(), err: err.Error()}
	}
	body, readErr := io.ReadAll(io.LimitReader(resp.Body, 1<<20))
	_ = resp.Body.Close()
	end := time.Now()
	result := probeResult{start: start, end: end, status: resp.StatusCode, gen: resp.Header.Get(genHeader)}
	if readErr != nil {
		result.err = readErr.Error()
		return result
	}
	var flags struct {
		Flags []json.RawMessage `json:"flags"`
	}
	result.ok = resp.StatusCode == http.StatusOK && json.Unmarshal(body, &flags) == nil && flags.Flags != nil
	if !result.ok && result.err == "" {
		result.err = fmt.Sprintf("status %d body %q", resp.StatusCode, strings.TrimSpace(string(body)))
	}
	return result
}

type probeSummary struct {
	FirstNewMS     float64
	FailedWindowMS float64
	Failures       int
	OldOK          int
	TimedOut       bool
}

func startProbe(client *http.Client, proxyURL string, t0 time.Time) <-chan probeSummary {
	done := make(chan probeSummary, 1)
	go func() {
		summary := probeSummary{}
		var firstFailure time.Time
		deadline := time.Now().Add(5 * time.Second)
		for {
			if time.Now().After(deadline) {
				summary.TimedOut = true
				done <- summary
				return
			}
			result := probeOnce(client, proxyURL)
			if result.ok && result.gen == "2" {
				summary.FirstNewMS = ms(result.end.Sub(t0))
				if !firstFailure.IsZero() {
					summary.FailedWindowMS = ms(result.end.Sub(firstFailure))
				}
				done <- summary
				return
			}
			if !result.ok {
				summary.Failures++
				if firstFailure.IsZero() {
					firstFailure = result.start
				}
			} else if result.gen == "1" {
				summary.OldOK++
			}
			time.Sleep(time.Millisecond)
		}
	}()
	return done
}

func applyProbe(got *trialResult, summary probeSummary, handoff bool) {
	got.FirstRequestMS = summary.FirstNewMS
	got.ProbeFailures = summary.Failures
	if handoff {
		oldOK := summary.OldOK
		got.OldGenProbes = &oldOK
		return
	}
	failed := summary.FailedWindowMS
	got.FailedWindowMS = &failed
}

type loadSample struct {
	start  time.Time
	end    time.Time
	status int
	gen    string
	ok     bool
}

type loadRun struct {
	stopCh chan struct{}
	wg     sync.WaitGroup
	mu     sync.Mutex
	data   []loadSample
}

func startLoad(client *http.Client, proxyURL string, workers int) *loadRun {
	run := &loadRun{stopCh: make(chan struct{})}
	for i := 0; i < workers; i++ {
		run.wg.Add(1)
		go func() {
			defer run.wg.Done()
			var local []loadSample
			for {
				select {
				case <-run.stopCh:
					run.mu.Lock()
					run.data = append(run.data, local...)
					run.mu.Unlock()
					return
				default:
				}
				res := probeOnce(client, proxyURL)
				local = append(local, loadSample{start: res.start, end: res.end, status: res.status, gen: res.gen, ok: res.ok})
				time.Sleep(time.Millisecond)
			}
		}()
	}
	return run
}

func (l *loadRun) stop() []loadSample {
	select {
	case <-l.stopCh:
	default:
		close(l.stopCh)
	}
	l.wg.Wait()
	l.mu.Lock()
	defer l.mu.Unlock()
	out := make([]loadSample, len(l.data))
	copy(out, l.data)
	return out
}

func applyLoad(got *trialResult, samples []loadSample, t0 time.Time) {
	latencies := make([]float64, 0, len(samples))
	for _, sample := range samples {
		if sample.end.Before(t0) {
			continue
		}
		got.LoadRequests++
		latencies = append(latencies, ms(sample.end.Sub(sample.start)))
		if sample.ok {
			got.LoadOK++
			if sample.gen == "1" {
				got.LoadOldOK++
			}
			if sample.gen == "2" {
				got.LoadNewOK++
			}
			continue
		}
		if sample.status == http.StatusBadGateway || sample.status == 0 {
			got.LoadFailed++
		} else {
			got.LoadBad++
		}
	}
	got.LoadP50MS = round3(percentile(latencies, 50))
	got.LoadP95MS = round3(percentile(latencies, 95))
}

type slowResult struct {
	start  time.Time
	end    time.Time
	status int
	gen    string
	err    error
}

func startSlowRequest(client *http.Client, proxyURL string) (*io.PipeWriter, <-chan slowResult, error) {
	reader, writer := io.Pipe()
	req, err := http.NewRequest(http.MethodPost, proxyURL+"/files", reader)
	if err != nil {
		return nil, nil, err
	}
	req.ContentLength = 64
	req.Header.Set("Content-Type", "text/plain")
	done := make(chan slowResult, 1)
	go func() {
		result := slowResult{start: time.Now()}
		resp, err := client.Do(req)
		if err != nil {
			result.end = time.Now()
			result.err = err
			done <- result
			return
		}
		body, readErr := io.ReadAll(io.LimitReader(resp.Body, 1<<20))
		_ = resp.Body.Close()
		result.end = time.Now()
		result.status = resp.StatusCode
		result.gen = resp.Header.Get(genHeader)
		if readErr != nil {
			result.err = readErr
		} else if resp.StatusCode != http.StatusCreated || !json.Valid(body) {
			result.err = fmt.Errorf("slow request returned status %d body %q", resp.StatusCode, strings.TrimSpace(string(body)))
		}
		done <- result
	}()
	if _, err := writer.Write(bytes.Repeat([]byte("a"), 16)); err != nil {
		_ = writer.Close()
		return nil, nil, err
	}
	return writer, done, nil
}

func summarizeTrials(mode string, trials []trialResult) map[string]numerator {
	values := map[string][]float64{}
	add := func(key string, value float64) { values[key] = append(values[key], value) }
	for _, t := range trials {
		add("initial_ready_ms", t.InitialReadyMS)
		add("start_ms", t.StartMS)
		add("spawn_to_listen_ms", t.SpawnToListENMS)
		add("readiness_ms", t.ReadinessMS)
		add("switch_ms", t.SwitchMS)
		add("first_request_ms", t.FirstRequestMS)
		add("probe_failures", float64(t.ProbeFailures))
		add("load_requests", float64(t.LoadRequests))
		add("load_ok", float64(t.LoadOK))
		add("load_failed", float64(t.LoadFailed))
		add("load_bad", float64(t.LoadBad))
		add("load_old_ok", float64(t.LoadOldOK))
		add("load_new_ok", float64(t.LoadNewOK))
		add("load_p50_ms", t.LoadP50MS)
		add("load_p95_ms", t.LoadP95MS)
		if t.StopMS != nil {
			add("stop_ms", *t.StopMS)
		}
		if t.FailedWindowMS != nil {
			add("failed_window_ms", *t.FailedWindowMS)
		}
		if t.OldGenProbes != nil {
			add("old_gen_probes", float64(*t.OldGenProbes))
		}
		if t.DrainAfterSwitchMS != nil {
			add("drain_after_switch_ms", *t.DrainAfterSwitchMS)
		}
		if t.InflightAfterSwitchMS != nil {
			add("inflight_after_switch_ms", *t.InflightAfterSwitchMS)
		}
		if t.OldActiveAtSwitch != nil {
			add("old_active_at_switch", float64(*t.OldActiveAtSwitch))
		}
	}
	keys := make([]string, 0, len(values))
	for key := range values {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	out := make(map[string]numerator, len(keys))
	for _, key := range keys {
		raw := values[key]
		sorted := append([]float64(nil), raw...)
		sort.Float64s(sorted)
		out[key] = numerator{
			Median: round3(medianSorted(sorted)),
			Min:    round3(sorted[0]),
			Max:    round3(sorted[len(sorted)-1]),
			Raw:    raw,
		}
	}
	_ = mode
	return out
}

func round3(value float64) float64 {
	if math.IsNaN(value) || math.IsInf(value, 0) {
		return value
	}
	return math.Round(value*1000) / 1000
}

func ms(duration time.Duration) float64 {
	return round3(float64(duration) / float64(time.Millisecond))
}

func medianSorted(sorted []float64) float64 {
	if len(sorted) == 0 {
		return 0
	}
	mid := len(sorted) / 2
	if len(sorted)%2 == 1 {
		return sorted[mid]
	}
	return (sorted[mid-1] + sorted[mid]) / 2
}

func percentile(values []float64, p float64) float64 {
	if len(values) == 0 {
		return 0
	}
	sorted := append([]float64(nil), values...)
	sort.Float64s(sorted)
	rank := int(math.Ceil(p/100*float64(len(sorted)))) - 1
	if rank < 0 {
		rank = 0
	}
	if rank >= len(sorted) {
		rank = len(sorted) - 1
	}
	return sorted[rank]
}

func summaryMedian(summary map[string]numerator, key string) float64 {
	entry, ok := summary[key]
	if !ok {
		return 0
	}
	return entry.Median
}

func fileSHA256(path string) (string, error) {
	file, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer file.Close()
	hash := sha256.New()
	if _, err := io.Copy(hash, file); err != nil {
		return "", err
	}
	return hex.EncodeToString(hash.Sum(nil)), nil
}

func gitCommit() string {
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	out, err := exec.CommandContext(ctx, "git", "rev-parse", "HEAD").Output()
	if err != nil {
		return ""
	}
	return strings.TrimSpace(string(out))
}

func writeJSON(path string, value any) error {
	data, err := json.MarshalIndent(value, "", "  ")
	if err != nil {
		return err
	}
	data = append(data, '\n')
	if dir := filepath.Dir(path); dir != "." {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			return err
		}
	}
	return os.WriteFile(path, data, 0o644)
}

func printSummary(out string, restart, handoff modeResult) {
	line := func(name string, mode modeResult, key string) {
		entry := mode.Summary[key]
		fmt.Printf("%-8s %-22s median=%8.3f ms  min=%8.3f  max=%8.3f\n", name, key, entry.Median, entry.Min, entry.Max)
	}
	fmt.Println("A2-19 Go reload spike (prebuilt go-conformance-fixture, local loopback):")
	line("restart", restart, "failed_window_ms")
	line("restart", restart, "stop_ms")
	line("restart", restart, "readiness_ms")
	line("restart", restart, "first_request_ms")
	line("handoff", handoff, "readiness_ms")
	line("handoff", handoff, "first_request_ms")
	line("handoff", handoff, "drain_after_switch_ms")
	fmt.Printf("restart: failures=%d (%d probe), load=%d requests; handoff: failures=%d, load=%d requests, inflight OK=%d/%d, drain completed=%d/%d\n",
		restart.Totals["load_failed"]+restart.Totals["probe_failures"], restart.Totals["probe_failures"],
		restart.Totals["load_requests"],
		handoff.Totals["load_failed"]+handoff.Totals["load_bad"]+handoff.Totals["probe_failures"],
		handoff.Totals["load_requests"], handoff.Totals["inflight_ok"], handoff.Totals["inflight_total"],
		handoff.Totals["drain_completed"], len(handoff.Trials))
	fmt.Println("results:", out)
}
