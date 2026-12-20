package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"
)

func exeSuffix() string {
	if runtime.GOOS == "windows" {
		return ".exe"
	}
	return ""
}

func goCommand() string {
	candidate := filepath.Join(runtime.GOROOT(), "bin", "go"+exeSuffix())
	if _, err := os.Stat(candidate); err == nil {
		return candidate
	}
	return "go"
}

func buildFixtureBinary(t *testing.T) string {
	t.Helper()
	dir, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	binary := filepath.Join(t.TempDir(), "conformance-fixture-test"+exeSuffix())
	ctx, cancel := context.WithTimeout(context.Background(), 120*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, goCommand(), "build", "-o", binary, ".")
	cmd.Dir = dir
	output, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("go build: %v\n%s", err, output)
	}
	return binary
}

func baseEnv() []string {
	env := make([]string, 0, len(os.Environ())+1)
	for _, entry := range os.Environ() {
		if strings.HasPrefix(entry, "CONFORMANCE=") {
			continue
		}
		env = append(env, entry)
	}
	return env
}

func envWithConformance(value string) []string {
	return append(baseEnv(), "CONFORMANCE="+value)
}

type commandResult struct {
	stdout   string
	stderr   string
	exitCode int
}

func runFixtureCommand(t *testing.T, binary string, env []string, args ...string) commandResult {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, binary, args...)
	cmd.Env = env
	var stdout, stderr bytes.Buffer
	cmd.Stdout = &stdout
	cmd.Stderr = &stderr
	err := cmd.Run()
	if ctx.Err() != nil {
		t.Fatalf("conformance-fixture %v timed out", args)
	}
	code := 0
	if err != nil {
		var exitErr *exec.ExitError
		if !errors.As(err, &exitErr) {
			t.Fatalf("run conformance-fixture %v: %v", args, err)
		}
		code = exitErr.ExitCode()
	}
	return commandResult{stdout: stdout.String(), stderr: stderr.String(), exitCode: code}
}

func TestRefusesToStartWithoutConformanceEnv(t *testing.T) {
	binary := buildFixtureBinary(t)
	cases := []struct {
		name string
		env  []string
		args []string
	}{
		{name: "unset", env: baseEnv()},
		{name: "zero", env: envWithConformance("0")},
		{name: "true", env: envWithConformance("true")},
		{name: "empty", env: envWithConformance("")},
		{name: "checked before arguments", env: baseEnv(), args: []string{"--port", "nope"}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			result := runFixtureCommand(t, binary, tc.env, tc.args...)
			if result.exitCode != 1 {
				t.Fatalf("exit = %d, want 1; stderr = %q", result.exitCode, result.stderr)
			}
			if result.stdout != "" {
				t.Fatalf("stdout = %q, want empty", result.stdout)
			}
			if !strings.Contains(result.stderr, "CONFORMANCE=1") {
				t.Fatalf("stderr = %q, want CONFORMANCE=1 message", result.stderr)
			}
		})
	}
}

func TestListenFailureExitsWithCode1(t *testing.T) {
	binary := buildFixtureBinary(t)
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("reserve port: %v", err)
	}
	defer listener.Close()
	port := listener.Addr().(*net.TCPAddr).Port
	result := runFixtureCommand(t, binary, envWithConformance("1"), "--port", strconv.Itoa(port))
	if result.exitCode != 1 {
		t.Fatalf("exit = %d, want 1; stdout = %q; stderr = %q", result.exitCode, result.stdout, result.stderr)
	}
	if result.stdout != "" {
		t.Fatalf("stdout = %q, want empty", result.stdout)
	}
	if !strings.Contains(result.stderr, "conformance-fixture:") {
		t.Fatalf("stderr = %q, want conformance-fixture error", result.stderr)
	}
}

func TestBadArgumentsExitWithCode2(t *testing.T) {
	binary := buildFixtureBinary(t)
	cases := []struct {
		name string
		args []string
	}{
		{name: "missing port value", args: []string{"--port"}},
		{name: "port not a number", args: []string{"--port", "nope"}},
		{name: "port negative", args: []string{"--port", "-1"}},
		{name: "port too large", args: []string{"--port", "70000"}},
		{name: "equals port not a number", args: []string{"--port=abc"}},
		{name: "equals port empty", args: []string{"--port="}},
		{name: "equals port too large", args: []string{"--port=70000"}},
		{name: "unknown option", args: []string{"--bogus"}},
		{name: "positional argument", args: []string{"extra"}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			result := runFixtureCommand(t, binary, envWithConformance("1"), tc.args...)
			if result.exitCode != 2 {
				t.Fatalf("exit = %d, want 2; stdout = %q; stderr = %q", result.exitCode, result.stdout, result.stderr)
			}
			if result.stdout != "" {
				t.Fatalf("stdout = %q, want empty", result.stdout)
			}
			if !strings.Contains(result.stderr, "conformance-fixture:") {
				t.Fatalf("stderr = %q, want conformance-fixture error", result.stderr)
			}
		})
	}
}

type lockedBuffer struct {
	mu     sync.Mutex
	buffer bytes.Buffer
}

func (b *lockedBuffer) Write(data []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buffer.Write(data)
}

func (b *lockedBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buffer.String()
}

func TestSpawnedFixtureServesReadyHandshake(t *testing.T) {
	binary := buildFixtureBinary(t)
	startupPattern := regexp.MustCompile(`^conformance-fixture listening on (http://127\.0\.0\.1:\d+) fixture_spec=10$`)
	for _, tc := range []struct {
		name string
		args []string
	}{
		{name: "separate port flag", args: []string{"--port", "0"}},
		{name: "equals port flag", args: []string{"--port=0"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			ctx, cancel := context.WithCancel(context.Background())
			defer cancel()
			cmd := exec.CommandContext(ctx, binary, tc.args...)
			cmd.Env = envWithConformance("1")
			stdout, err := cmd.StdoutPipe()
			if err != nil {
				t.Fatal(err)
			}
			stderr := &lockedBuffer{}
			cmd.Stderr = stderr
			if err := cmd.Start(); err != nil {
				t.Fatalf("start conformance-fixture: %v", err)
			}
			waited := false
			defer func() {
				if !waited && cmd.Process != nil {
					_ = cmd.Process.Kill()
					_ = cmd.Wait()
				}
			}()

			lines := make(chan string, 1)
			readErrors := make(chan error, 1)
			go func() {
				scanner := bufio.NewScanner(stdout)
				if scanner.Scan() {
					lines <- scanner.Text()
					return
				}
				if err := scanner.Err(); err != nil {
					readErrors <- err
					return
				}
				readErrors <- errors.New("stdout closed before startup line")
			}()
			var line string
			select {
			case line = <-lines:
			case err := <-readErrors:
				t.Fatalf("read startup line: %v; stderr = %q", err, stderr.String())
			case <-time.After(10 * time.Second):
				t.Fatalf("timed out waiting for startup line; stderr = %q", stderr.String())
			}
			match := startupPattern.FindStringSubmatch(line)
			if len(match) != 2 {
				t.Fatalf("startup line = %q", line)
			}
			baseURL := match[1]

			client := &http.Client{Timeout: 5 * time.Second}
			response, err := client.Get(baseURL + "/__conformance/ready")
			if err != nil {
				t.Fatalf("GET ready: %v; stderr = %q", err, stderr.String())
			}
			raw, err := io.ReadAll(response.Body)
			response.Body.Close()
			if err != nil {
				t.Fatalf("read ready: %v", err)
			}
			if response.StatusCode != 200 {
				t.Fatalf("ready status = %d: %s", response.StatusCode, raw)
			}
			var ready struct {
				FixtureSpec  int      `json:"fixture_spec"`
				Host         string   `json:"host"`
				Capabilities []string `json:"capabilities"`
			}
			if err := json.Unmarshal(raw, &ready); err != nil {
				t.Fatalf("decode ready %s: %v", raw, err)
			}
			if ready.FixtureSpec != 10 || ready.Host != "go" {
				t.Fatalf("ready = %+v", ready)
			}
			wantCapabilities := "http,model,clock,mail,jobs,trace,audit,flags,tenancy,webhooks,media,storage"
			if got := strings.Join(ready.Capabilities, ","); got != wantCapabilities {
				t.Fatalf("capabilities = %q, want %q", got, wantCapabilities)
			}

			if err := cmd.Process.Kill(); err != nil && !errors.Is(err, os.ErrProcessDone) {
				t.Fatalf("kill fixture: %v", err)
			}
			waitErr := cmd.Wait()
			waited = true
			if waitErr == nil {
				t.Fatalf("fixture exited with code 0 after kill")
			}
			if diagnostics := strings.TrimSpace(stderr.String()); diagnostics != "" {
				t.Fatalf("unexpected fixture stderr = %q", diagnostics)
			}
		})
	}
}
