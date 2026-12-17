package conformance

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"time"
)

const (
	// ReportSchemaVersion is the report format version.
	ReportSchemaVersion = 1
	// ExitPass means every selected core case passed.
	ExitPass = 0
	// ExitFailure means a core case failed or timed out.
	ExitFailure = 1
	// ExitSetup means bad cases, bad fixture, handshake or version mismatch.
	ExitSetup = 2
	// ExitSkip means an unapproved skip.
	ExitSkip = 3
	// DefaultTimeout is the default per-step timeout from CONFORMANCE.md.
	DefaultTimeout = 10 * time.Second
	// RunnerVersion is reported by the Go runner.
	RunnerVersion = "0.1.0"
)

const usage = `conformance - the shared conformance runner for Go hosts

Usage:
  conformance run --host <name> --cases <directory> --fixture <url or command> --report <path>
                  [--filter <prefix>] [--level core|all] [--fail-on-skip]
  conformance --help

Options:
  --host <name>          Host adapter name (go)
  --cases <directory>    Directory of shared case JSON files (recursive)
  --fixture <url or cmd> Fixture endpoint or command
  --report <path>        Where to write the JSON report
  --filter <prefix>      Only cases whose id or feature starts with prefix
  --level core|all       core (default) or core + extended + quarantine
  --fail-on-skip         Exit 3 on a skip of any level, not only core
`

// Handshake is the fixture ready response from CONFORMANCE.md section 6.5.
type Handshake struct {
	FixtureSpec     uint32
	Host            string
	HostVersion     string
	ProtocolVersion uint32
	Capabilities    []string
	Seed            any
}

// RunOptions controls which cases run and how the report is built.
type RunOptions struct {
	Filter              string
	HasFilter           bool
	Level               string
	FailOnSkip          bool
	ExpectedFixtureSpec uint32
}

// Summary counts case outcomes. Fail includes timeouts.
type Summary struct {
	Total int `json:"total"`
	Pass  int `json:"pass"`
	Fail  int `json:"fail"`
	Skip  int `json:"skip"`
}

// ReportCase is one case entry in the report.
type ReportCase struct {
	ID         string          `json:"id"`
	Status     string          `json:"status"`
	DurationMS uint64          `json:"duration_ms"`
	Step       *uint32         `json:"step,omitempty"`
	Expected   json.RawMessage `json:"expected,omitempty"`
	Actual     json.RawMessage `json:"actual,omitempty"`
	Message    string          `json:"message,omitempty"`
}

// Report is the JSON report from CONFORMANCE.md section 5.5 plus cases_hash.
type Report struct {
	Schema      int          `json:"schema"`
	Host        string       `json:"host"`
	HostVersion string       `json:"host_version"`
	FixtureSpec uint32       `json:"fixture_spec"`
	Runner      string       `json:"runner"`
	Started     string       `json:"started"`
	CasesHash   string       `json:"cases_hash"`
	Summary     Summary      `json:"summary"`
	Cases       []ReportCase `json:"cases"`
}

// RunResult is a completed report and its process exit code.
type RunResult struct {
	Report   Report
	ExitCode int
}

type hostError struct {
	timeout bool
	message string
}

func (e *hostError) Error() string { return e.message }

// FixtureHost connects to one fixture over HTTP and manages cookies.
type FixtureHost struct {
	baseURL      string
	client       *http.Client
	child        *exec.Cmd
	jars         map[string]*cookieJar
	capabilities map[string]bool
}

func newClient() *http.Client {
	return &http.Client{
		Timeout: DefaultTimeout,
		CheckRedirect: func(*http.Request, []*http.Request) error {
			return http.ErrUseLastResponse
		},
	}
}

func newFixtureHost(base string, child *exec.Cmd, timeout time.Duration) *FixtureHost {
	client := newClient()
	client.Timeout = timeout
	return &FixtureHost{
		baseURL: base, client: client, child: child,
		jars: map[string]*cookieJar{}, capabilities: map[string]bool{},
	}
}

// ConnectFixture connects to a fixture URL or spawns a fixture command. Leading
// NAME=VALUE tokens set child environment; CONFORMANCE=1 is supplied when the
// command does not set it.
func ConnectFixture(fixture string, timeout time.Duration) (*FixtureHost, error) {
	trimmed := strings.TrimSpace(fixture)
	if trimmed == "" {
		return nil, errors.New("fixture URL or command must not be empty")
	}
	if timeout <= 0 {
		timeout = DefaultTimeout
	}
	if strings.HasPrefix(trimmed, "http://") || strings.HasPrefix(trimmed, "https://") {
		base, err := normalizeBaseURL(trimmed)
		if err != nil {
			return nil, err
		}
		return newFixtureHost(base, nil, timeout), nil
	}
	base, child, err := spawnFixture(trimmed, timeout)
	if err != nil {
		return nil, err
	}
	return newFixtureHost(base, child, timeout), nil
}

// Close stops a spawned fixture process.
func (h *FixtureHost) Close() {
	if h == nil || h.child == nil || h.child.Process == nil {
		return
	}
	if runtime.GOOS == "windows" {
		kill := exec.Command("taskkill", "/PID", strconv.Itoa(h.child.Process.Pid), "/T", "/F")
		kill.Stdout = io.Discard
		kill.Stderr = io.Discard
		_ = kill.Run()
	} else {
		_ = h.child.Process.Kill()
	}
	_ = h.child.Wait()
	h.child = nil
}

func normalizeBaseURL(raw string) (string, error) {
	parsed, err := url.Parse(raw)
	if err != nil {
		return "", fmt.Errorf("invalid fixture URL: %v", err)
	}
	if parsed.Scheme != "http" && parsed.Scheme != "https" {
		return "", fmt.Errorf("invalid fixture URL `%s`: expected http:// or https://", raw)
	}
	if parsed.Host == "" {
		return "", fmt.Errorf("invalid fixture URL `%s`: missing host", raw)
	}
	parsed.Path = strings.TrimRight(parsed.Path, "/")
	parsed.RawQuery = ""
	parsed.Fragment = ""
	return strings.TrimRight(parsed.String(), "/"), nil
}

func splitCommand(input string) ([]string, error) {
	var tokens []string
	var current strings.Builder
	inSingle, inDouble, hasToken := false, false, false
	runes := []rune(input)
	for index := 0; index < len(runes); index++ {
		char := runes[index]
		switch {
		case char == '\'' && !inDouble:
			inSingle = !inSingle
			hasToken = true
		case char == '"' && !inSingle:
			inDouble = !inDouble
			hasToken = true
		case char == '\\' && !inSingle:
			if index+1 < len(runes) {
				next := runes[index+1]
				if next == ' ' || next == '\t' || next == '\r' || next == '\n' || next == '"' || next == '\'' || next == '\\' {
					current.WriteRune(next)
					index++
				} else {
					current.WriteRune('\\')
				}
			} else {
				current.WriteRune('\\')
			}
			hasToken = true
		case (char == ' ' || char == '\t' || char == '\r' || char == '\n') && !inSingle && !inDouble:
			if hasToken || current.Len() > 0 {
				tokens = append(tokens, current.String())
				current.Reset()
				hasToken = false
			}
		default:
			current.WriteRune(char)
			hasToken = true
		}
	}
	if inSingle || inDouble {
		return nil, errors.New("unterminated quote in fixture command")
	}
	if hasToken || current.Len() > 0 {
		tokens = append(tokens, current.String())
	}
	return tokens, nil
}

func isEnvName(name string) bool {
	if name == "" {
		return false
	}
	for index, char := range name {
		if index == 0 {
			if !((char >= 'a' && char <= 'z') || (char >= 'A' && char <= 'Z') || char == '_') {
				return false
			}
			continue
		}
		if !((char >= 'a' && char <= 'z') || (char >= 'A' && char <= 'Z') || (char >= '0' && char <= '9') || char == '_') {
			return false
		}
	}
	return true
}

func spawnFixture(commandLine string, timeout time.Duration) (string, *exec.Cmd, error) {
	tokens, err := splitCommand(commandLine)
	if err != nil {
		return "", nil, err
	}
	if len(tokens) == 0 {
		return "", nil, errors.New("fixture command is empty")
	}
	var envs [][2]string
	index := 0
	for index < len(tokens) {
		if name, value, ok := strings.Cut(tokens[index], "="); ok && isEnvName(name) {
			envs = append(envs, [2]string{name, value})
			index++
			continue
		}
		break
	}
	if index >= len(tokens) {
		return "", nil, errors.New("fixture command has no program")
	}
	program := tokens[index]
	command := exec.Command(program, tokens[index+1:]...)
	command.Stdin = nil
	command.Stderr = os.Stderr
	hasConformance := false
	for _, pair := range envs {
		if pair[0] == "CONFORMANCE" {
			hasConformance = true
		}
	}
	env := os.Environ()
	if !hasConformance {
		env = append(env, "CONFORMANCE=1")
	}
	for _, pair := range envs {
		env = append(env, pair[0]+"="+pair[1])
	}
	command.Env = env
	stdout, err := command.StdoutPipe()
	if err != nil {
		return "", nil, fmt.Errorf("fixture stdout was not piped: %v", err)
	}
	if err := command.Start(); err != nil {
		return "", nil, fmt.Errorf("could not spawn fixture `%s`: %v", program, err)
	}
	type lineResult struct {
		line string
		err  error
	}
	results := make(chan lineResult, 1)
	go func() {
		reader := bufio.NewReader(stdout)
		line, readErr := reader.ReadString('\n')
		results <- lineResult{line: line, err: readErr}
	}()
	startupTimeout := 10 * time.Second
	if timeout > startupTimeout {
		startupTimeout = timeout
	}
	var line string
	select {
	case result := <-results:
		if result.err != nil && result.line == "" {
			_ = command.Process.Kill()
			_ = command.Wait()
			return "", nil, fmt.Errorf("could not read fixture startup line: %v", result.err)
		}
		line = strings.TrimSpace(result.line)
	case <-time.After(startupTimeout):
		_ = command.Process.Kill()
		_ = command.Wait()
		return "", nil, fmt.Errorf("fixture did not print a startup line within %s", startupTimeout)
	}
	if line == "" {
		_ = command.Process.Kill()
		_ = command.Wait()
		return "", nil, errors.New("fixture exited before printing a startup line")
	}
	var fixtureURL string
	reportedSpec := ""
	for _, token := range strings.Fields(line) {
		if strings.HasPrefix(token, "http://") || strings.HasPrefix(token, "https://") {
			fixtureURL = token
		}
		if strings.HasPrefix(token, "fixture_spec=") {
			reportedSpec = strings.TrimPrefix(token, "fixture_spec=")
		}
	}
	if fixtureURL == "" {
		_ = command.Process.Kill()
		_ = command.Wait()
		return "", nil, fmt.Errorf("startup line has no http:// URL: %q", line)
	}
	if reportedSpec == "" {
		_ = command.Process.Kill()
		_ = command.Wait()
		return "", nil, fmt.Errorf("startup line has no fixture_spec=<n> token: %q", line)
	}
	base, err := normalizeBaseURL(fixtureURL)
	if err != nil {
		_ = command.Process.Kill()
		_ = command.Wait()
		return "", nil, err
	}
	spec, err := strconv.ParseUint(reportedSpec, 10, 32)
	if err != nil {
		_ = command.Process.Kill()
		_ = command.Wait()
		return "", nil, fmt.Errorf("startup line has an invalid fixture_spec: %q", line)
	}
	if uint32(spec) != FixtureSpecVersion {
		_ = command.Process.Kill()
		_ = command.Wait()
		return "", nil, fmt.Errorf("fixture startup reported spec %d, expected %d", spec, FixtureSpecVersion)
	}
	return base, command, nil
}

func (h *FixtureHost) classifyError(err error) error {
	if err == nil {
		return nil
	}
	var netErr net.Error
	if errors.As(err, &netErr) && netErr.Timeout() || errors.Is(err, context.DeadlineExceeded) || os.IsTimeout(err) {
		return &hostError{timeout: true, message: fmt.Sprintf("request timed out: %v", err)}
	}
	return &hostError{message: err.Error()}
}

func (h *FixtureHost) send(method, path string, headers map[string]string, body []byte) (int, http.Header, []byte, error) {
	request, err := http.NewRequest(method, h.baseURL+path, bytes.NewReader(body))
	if err != nil {
		return 0, nil, nil, &hostError{message: err.Error()}
	}
	for name, value := range headers {
		if strings.EqualFold(name, "Host") {
			request.Host = value
			continue
		}
		request.Header.Set(name, value)
	}
	if request.Header.Get("Accept") == "" && strings.HasPrefix(path, "/__conformance/") {
		request.Header.Set("Accept", "application/json")
	}
	response, err := h.client.Do(request)
	if err != nil {
		return 0, nil, nil, h.classifyError(err)
	}
	defer response.Body.Close()
	raw, readErr := io.ReadAll(response.Body)
	if readErr != nil {
		return 0, nil, nil, h.classifyError(readErr)
	}
	return response.StatusCode, response.Header, raw, nil
}

func (h *FixtureHost) setupRequest(path string, payload any) (any, error) {
	body, err := json.Marshal(payload)
	if err != nil {
		return nil, &hostError{message: fmt.Sprintf("could not encode request: %v", err)}
	}
	status, _, raw, err := h.send("POST", path, map[string]string{
		"Content-Type": "application/json",
		"Accept":       "application/json",
	}, body)
	if err != nil {
		return nil, &hostError{message: fmt.Sprintf("POST %s: %s", path, err.Error())}
	}
	if status != 200 {
		return nil, &hostError{message: fmt.Sprintf("POST %s returned status %d: %s", path, status, strings.TrimSpace(string(raw)))}
	}
	if len(raw) == 0 {
		return nil, nil
	}
	value, err := DecodeJSON(raw)
	if err != nil {
		return nil, &hostError{message: fmt.Sprintf("POST %s returned invalid JSON: %v", path, err)}
	}
	return value, nil
}

// Handshake reads GET /__conformance/ready and validates the required fields.
func (h *FixtureHost) Handshake() (Handshake, error) {
	status, _, raw, err := h.send("GET", "/__conformance/ready", map[string]string{"Accept": "application/json"}, nil)
	if err != nil {
		return Handshake{}, err
	}
	if status != 200 {
		return Handshake{}, &hostError{message: fmt.Sprintf("GET /__conformance/ready returned status %d", status)}
	}
	value, err := DecodeJSON(raw)
	if err != nil {
		return Handshake{}, &hostError{message: fmt.Sprintf("ready response is not valid JSON: %v", err)}
	}
	object, ok := value.(map[string]any)
	if !ok {
		return Handshake{}, &hostError{message: "ready response must be a JSON object"}
	}
	fixtureSpec, err := readyUint(object, "fixture_spec")
	if err != nil {
		return Handshake{}, err
	}
	protocol, err := readyUint(object, "protocol_version")
	if err != nil {
		return Handshake{}, err
	}
	if protocol != 1 {
		return Handshake{}, &hostError{message: fmt.Sprintf("fixture protocol version %d is not supported (expected 1)", protocol)}
	}
	host, err := readyString(object, "host")
	if err != nil {
		return Handshake{}, err
	}
	hostVersion, err := readyString(object, "host_version")
	if err != nil {
		return Handshake{}, err
	}
	capabilitiesValue, ok := object["capabilities"]
	if !ok {
		return Handshake{}, &hostError{message: "ready response is missing `capabilities`"}
	}
	capabilitiesArray, ok := capabilitiesValue.([]any)
	if !ok {
		return Handshake{}, &hostError{message: "ready response `capabilities` must be an array"}
	}
	capabilities := make([]string, 0, len(capabilitiesArray))
	for _, item := range capabilitiesArray {
		text, ok := item.(string)
		if !ok {
			return Handshake{}, &hostError{message: "ready response `capabilities` entries must be strings"}
		}
		capabilities = append(capabilities, text)
	}
	seed, ok := object["seed"]
	if !ok {
		return Handshake{}, &hostError{message: "ready response is missing `seed`"}
	}
	h.capabilities = map[string]bool{}
	for _, capability := range capabilities {
		h.capabilities[capability] = true
	}
	return Handshake{
		FixtureSpec: fixtureSpec, Host: host, HostVersion: hostVersion,
		ProtocolVersion: protocol, Capabilities: capabilities, Seed: seed,
	}, nil
}

func readyUint(object map[string]any, key string) (uint32, error) {
	value, ok := object[key]
	if !ok {
		return 0, &hostError{message: fmt.Sprintf("ready response is missing `%s`", key)}
	}
	number, ok := asUint64(value)
	if !ok {
		return 0, &hostError{message: fmt.Sprintf("ready response `%s` must be an integer", key)}
	}
	if number > uint64(^uint32(0)) {
		return 0, &hostError{message: fmt.Sprintf("ready response `%s` is out of range", key)}
	}
	return uint32(number), nil
}

func readyString(object map[string]any, key string) (string, error) {
	value, ok := object[key]
	text, okString := value.(string)
	if !ok || !okString {
		return "", &hostError{message: fmt.Sprintf("ready response `%s` must be a string", key)}
	}
	return text, nil
}

// Reset clears fixture state and cookies.
func (h *FixtureHost) Reset() error {
	h.jars = map[string]*cookieJar{}
	_, err := h.setupRequest("/__conformance/reset", map[string]any{})
	h.jars = map[string]*cookieJar{}
	return err
}

// SetClock sets the fixture test clock.
func (h *FixtureHost) SetClock(at string) error {
	_, err := h.setupRequest("/__conformance/clock", map[string]any{"at": at})
	return err
}

// AdvanceClock advances the fixture test clock by seconds.
func (h *FixtureHost) AdvanceClock(seconds uint64) error {
	_, err := h.setupRequest("/__conformance/clock", map[string]any{"advance": seconds})
	return err
}

// ApplyGiven sends the case's given records and replace list to the fixture.
func (h *FixtureHost) ApplyGiven(given *Given) error {
	records := make(map[string]any, len(given.Records))
	for table, rows := range given.Records {
		records[table] = rows
	}
	replace := given.Replace
	if replace == nil {
		replace = []string{}
	}
	_, err := h.setupRequest("/__conformance/given", map[string]any{
		"replace": replace, "records": records,
	})
	return err
}

type stateMask uint8

const (
	stateMail stateMask = 1 << iota
	stateJobs
	stateTrace
	stateAudit
	stateFlags
	stateAll = stateMail | stateJobs | stateTrace | stateAudit | stateFlags
)

func (m stateMask) has(flag stateMask) bool {
	return m&flag != 0
}

func stepStateNeeds(step Step) stateMask {
	var needs stateMask
	then := step.Then
	if then.HasMail {
		needs |= stateMail
	}
	if then.HasJobs {
		needs |= stateJobs
	}
	if then.HasTrace {
		needs |= stateTrace
	}
	if then.HasAudit {
		needs |= stateAudit
	}
	if then.HasFlags {
		needs |= stateFlags
	}
	for _, capture := range step.Capture {
		root := capture.From
		if index := strings.IndexByte(root, '.'); index >= 0 {
			root = root[:index]
		}
		switch root {
		case "mail":
			needs |= stateMail
		case "jobs":
			needs |= stateJobs
		case "trace":
			needs |= stateTrace
		case "audit":
			needs |= stateAudit
		case "flags":
			needs |= stateFlags
		}
	}
	return needs
}

// Execute runs one substituted step and attaches all available state stores.
func (h *FixtureHost) Execute(when When) (any, error) {
	return h.execute(when, stateAll)
}

func (h *FixtureHost) execute(when When, needs stateMask) (any, error) {
	if when.Kind == "http" {
		return h.executeHTTP(when.HTTP, needs)
	}
	if when.Kind == "model" {
		return h.executeModel(when.Model, needs)
	}
	return nil, &hostError{message: fmt.Sprintf("unknown step kind `%s`", when.Kind)}
}

type storedCookie struct {
	value    string
	httpOnly bool
	secure   bool
}

type cookieJar struct {
	cookies map[string]storedCookie
}

func newCookieJar() *cookieJar {
	return &cookieJar{cookies: map[string]storedCookie{}}
}

func (j *cookieJar) headerValue() string {
	if j == nil || len(j.cookies) == 0 {
		return ""
	}
	if len(j.cookies) == 1 {
		for name, cookie := range j.cookies {
			return name + "=" + cookie.value
		}
	}
	names := make([]string, 0, len(j.cookies))
	for name := range j.cookies {
		names = append(names, name)
	}
	sort.Strings(names)
	parts := make([]string, 0, len(names))
	for _, name := range names {
		parts = append(parts, name+"="+j.cookies[name].value)
	}
	return strings.Join(parts, "; ")
}

func (j *cookieJar) applySetCookie(header string) {
	parts := strings.Split(header, ";")
	if len(parts) == 0 {
		return
	}
	name, value, ok := strings.Cut(strings.TrimSpace(parts[0]), "=")
	if !ok {
		return
	}
	name = strings.TrimSpace(name)
	if name == "" {
		return
	}
	cookie := storedCookie{value: strings.TrimSpace(value)}
	expired := cookie.value == ""
	for _, rawAttribute := range parts[1:] {
		attribute := strings.TrimSpace(rawAttribute)
		if attribute == "" {
			continue
		}
		if strings.EqualFold(attribute, "httponly") {
			cookie.httpOnly = true
			continue
		}
		if strings.EqualFold(attribute, "secure") {
			cookie.secure = true
			continue
		}
		if key, attributeValue, ok := strings.Cut(attribute, "="); ok {
			key = strings.TrimSpace(key)
			attributeValue = strings.TrimSpace(attributeValue)
			if strings.EqualFold(key, "max-age") {
				if seconds, err := strconv.ParseInt(attributeValue, 10, 64); err == nil && seconds <= 0 {
					expired = true
				}
			} else if strings.EqualFold(key, "expires") && (strings.Contains(attributeValue, "1970") || strings.Contains(attributeValue, "1969")) {
				expired = true
			}
		}
	}
	if expired {
		delete(j.cookies, name)
		return
	}
	j.cookies[name] = cookie
}

func (j *cookieJar) snapshot() map[string]any {
	out := map[string]any{}
	if j == nil {
		return out
	}
	for name, cookie := range j.cookies {
		entry := map[string]any{"value": cookie.value, "http_only": cookie.httpOnly}
		if cookie.secure {
			entry["secure"] = true
		}
		out[name] = entry
	}
	return out
}

func (h *FixtureHost) fetchState(path string) (any, bool) {
	status, _, raw, err := h.send("GET", path, map[string]string{"Accept": "application/json"}, nil)
	if err != nil || status != 200 {
		return nil, false
	}
	value, err := DecodeJSON(raw)
	if err != nil {
		return nil, false
	}
	return value, true
}

var stateChecks = [...]struct {
	flag       stateMask
	capability string
	path       string
	kind       string
}{
	{stateMail, "mail", "/__conformance/mail", "array"},
	{stateJobs, "jobs", "/__conformance/jobs", "object"},
	{stateTrace, "trace", "/__conformance/trace", "array"},
	{stateAudit, "audit", "/__conformance/audit", "array"},
	{stateFlags, "flags", "/__conformance/flags", "array"},
}

func (h *FixtureHost) attachState(actual map[string]any, jarName string, needs stateMask) {
	if actual == nil {
		return
	}
	if jar := h.jars[jarName]; jar != nil {
		actual["cookies"] = jar.snapshot()
	} else {
		actual["cookies"] = map[string]any{}
	}
	for _, check := range stateChecks {
		if !needs.has(check.flag) || !h.capabilities[check.capability] {
			continue
		}
		value, ok := h.fetchState(check.path)
		if !ok {
			continue
		}
		if check.kind == "array" {
			if _, ok := value.([]any); !ok {
				continue
			}
		} else if check.kind == "object" {
			if _, ok := value.(map[string]any); !ok {
				continue
			}
		}
		actual[check.capability] = value
	}
}

func (h *FixtureHost) executeHTTP(request *HTTPWhen, needs stateMask) (any, error) {
	jarName := "default"
	if request.HasCook {
		jarName = request.Cookies
	}
	headers := make(map[string]string, len(request.Headers)+1)
	for name, value := range request.Headers {
		headers[name] = value
	}
	var explicitCookie string
	for name, value := range headers {
		if strings.EqualFold(name, "cookie") {
			explicitCookie = value
			delete(headers, name)
		}
	}
	jar := h.jars[jarName]
	if jar == nil {
		jar = newCookieJar()
		h.jars[jarName] = jar
	}
	combinedCookie := jar.headerValue()
	if explicitCookie != "" {
		if combinedCookie != "" {
			combinedCookie += "; " + explicitCookie
		} else {
			combinedCookie = explicitCookie
		}
	}
	if combinedCookie != "" {
		headers["Cookie"] = combinedCookie
	}
	var body []byte
	hasContentType := func() bool {
		for name := range headers {
			if strings.EqualFold(name, "content-type") {
				return true
			}
		}
		return false
	}
	if request.HasJSON {
		encoded, err := json.Marshal(request.JSON)
		if err != nil {
			return nil, &hostError{message: fmt.Sprintf("could not encode JSON body: %v", err)}
		}
		body = encoded
		if !hasContentType() {
			headers["Content-Type"] = "application/json"
		}
	} else if len(request.Form) > 0 {
		values := url.Values{}
		for key, value := range request.Form {
			values.Set(key, value)
		}
		body = []byte(values.Encode())
		if !hasContentType() {
			headers["Content-Type"] = "application/x-www-form-urlencoded"
		}
	} else if request.HasBody {
		body = []byte(request.Body)
	}
	status, responseHeaders, raw, err := h.send(request.Method, request.Path, headers, body)
	if err != nil {
		return nil, err
	}
	for _, setCookie := range responseHeaders.Values("Set-Cookie") {
		jar.applySetCookie(setCookie)
	}
	headersValue := make(map[string]any, len(responseHeaders))
	names := make([]string, 0, len(responseHeaders))
	for name := range responseHeaders {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		key := strings.ToLower(name)
		joined := strings.Join(responseHeaders.Values(name), ", ")
		if existing, ok := headersValue[key].(string); ok {
			headersValue[key] = existing + ", " + joined
		} else {
			headersValue[key] = joined
		}
	}
	bodyValue := map[string]any{"text": string(raw)}
	if len(raw) > 0 {
		if parsed, decodeErr := DecodeJSON(raw); decodeErr == nil {
			bodyValue["json"] = parsed
		}
	}
	actual := map[string]any{
		"status":  status,
		"headers": headersValue,
		"body":    bodyValue,
	}
	h.attachState(actual, jarName, needs)
	return actual, nil
}

func (h *FixtureHost) executeModel(request *ModelWhen, needs stateMask) (any, error) {
	payload := modelRequestJSON(request)
	body, err := json.Marshal(payload)
	if err != nil {
		return nil, &hostError{message: fmt.Sprintf("could not encode model request: %v", err)}
	}
	status, _, raw, err := h.send("POST", "/__conformance/model", map[string]string{
		"Content-Type": "application/json",
		"Accept":       "application/json",
	}, body)
	if err != nil {
		return nil, err
	}
	if status != 200 {
		return nil, &hostError{message: fmt.Sprintf("model endpoint returned status %d: %s", status, strings.TrimSpace(string(raw)))}
	}
	actual, err := DecodeJSON(raw)
	if err != nil {
		return nil, &hostError{message: fmt.Sprintf("model endpoint returned invalid JSON: %v", err)}
	}
	if object, ok := actual.(map[string]any); ok {
		h.attachState(object, "default", needs)
	}
	return actual, nil
}

func whereJSON(condition *Where) any {
	if condition == nil {
		return nil
	}
	switch condition.Kind {
	case "field":
		return map[string]any{condition.Field: condition.Value}
	case "and", "or":
		items := make([]any, 0, len(condition.Items))
		for _, item := range condition.Items {
			items = append(items, whereJSON(item))
		}
		return map[string]any{condition.Kind: items}
	case "not":
		return map[string]any{"not": whereJSON(condition.Not)}
	}
	return nil
}

func modelRequestJSON(request *ModelWhen) map[string]any {
	payload := map[string]any{"kind": "model", "op": request.Op}
	if request.Model != "" {
		payload["model"] = request.Model
	}
	if request.HasID {
		payload["id"] = request.ID
	}
	if request.Name != "" {
		payload["name"] = request.Name
	}
	if request.HasAttrs {
		payload["attributes"] = request.Attributes
	}
	if request.Where != nil {
		payload["where"] = whereJSON(request.Where)
	}
	if request.HasOrder {
		payload["order"] = request.Order
	}
	if request.Limit != nil {
		payload["limit"] = *request.Limit
	}
	if request.Offset != nil {
		payload["offset"] = *request.Offset
	}
	if request.HasStmt {
		payload["statement"] = request.Statement
	}
	if request.HasBinds {
		payload["binds"] = request.Binds
	}
	return payload
}

func caseSelected(item *Case, options RunOptions) bool {
	level := options.Level
	if level == "" {
		level = LevelCore
	}
	if level != "all" && item.Level != LevelCore {
		return false
	}
	if !options.HasFilter {
		return true
	}
	if strings.HasPrefix(item.ID, options.Filter) || strings.HasPrefix(item.Feature, options.Filter) {
		return true
	}
	return false
}

// missingCapability returns a skip reason when the fixture handshake does not
// list a capability the case needs. A skipped core case is never a pass.
func missingCapability(item *Case, capabilities map[string]bool) string {
	required := map[string]bool{"clock": true}
	add := func(name string) { required[name] = true }
	for _, step := range item.Steps {
		if step.Then.Status != nil || step.Then.Headers != nil || step.Then.Body != nil || step.Then.Cookies != nil || step.Then.HasCookies {
			add("http")
		}
		if step.When.Kind == "http" {
			if step.When.HTTP != nil {
				add("http")
				path := step.When.HTTP.Path
				switch {
				case path == "/audit" || strings.HasPrefix(path, "/audit/") || strings.HasPrefix(path, "/audit?") || strings.HasPrefix(path, "/__conformance/audit"):
					add("audit")
				case path == "/flags" || strings.HasPrefix(path, "/flags/") || strings.HasPrefix(path, "/flags?") || strings.HasPrefix(path, "/__conformance/flags"):
					add("flags")
				case path == "/tenants" || strings.HasPrefix(path, "/tenants/") || path == "/tenancy" || strings.HasPrefix(path, "/tenancy/") || (strings.HasPrefix(path, "/t/") && strings.Contains(path, "/tenancy/items")):
					add("tenancy")
				case strings.HasPrefix(path, "/__conformance/mail"):
					add("mail")
				case path == "/jobs/run" || strings.HasPrefix(path, "/jobs/run?") || strings.HasPrefix(path, "/__conformance/jobs"):
					add("jobs")
				case strings.HasPrefix(path, "/__conformance/trace") || strings.HasPrefix(path, "/_iron/trace"):
					add("trace")
				}
			}
		}
		if step.When.Kind == "model" {
			add("model")
		}
		if step.Then.HasRows || step.Then.HasRow || step.Then.Count != nil || step.Then.HasErrors {
			add("model")
		}
		needs := stepStateNeeds(step)
		if needs.has(stateMail) {
			add("mail")
		}
		if needs.has(stateJobs) {
			add("jobs")
		}
		if needs.has(stateTrace) {
			add("trace")
		}
		if needs.has(stateAudit) {
			add("audit")
		}
		if needs.has(stateFlags) {
			add("flags")
		}
	}
	names := make([]string, 0, len(required))
	for name := range required {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		if !capabilities[name] {
			return fmt.Sprintf("fixture capability `%s` is missing", name)
		}
	}
	return ""
}

// RunCases runs the selected cases against host and returns the report and exit
// code. Setup failures are returned as errors and map to exit code 2.
func RunCases(host *FixtureHost, cases []*Case, options RunOptions) (*RunResult, error) {
	return RunCasesAt(host, cases, options, time.Now().UTC())
}

// RunCasesAt is RunCases with an explicit start time for deterministic reports.
func RunCasesAt(host *FixtureHost, cases []*Case, options RunOptions, started time.Time) (*RunResult, error) {
	expectedSpec := options.ExpectedFixtureSpec
	if expectedSpec == 0 {
		expectedSpec = FixtureSpecVersion
	}
	level := options.Level
	if level == "" {
		level = LevelCore
	}
	if level != "core" && level != "all" {
		return nil, fmt.Errorf("unknown level `%s` (expected `core` or `all`)", level)
	}
	options.Level = level
	var selected []*Case
	for _, item := range cases {
		if caseSelected(item, options) {
			selected = append(selected, item)
		}
	}
	if len(selected) == 0 {
		scope := "the loaded cases"
		if options.HasFilter {
			scope = fmt.Sprintf("filter `%s`", options.Filter)
		}
		return nil, fmt.Errorf("no cases matched %s at level %s", scope, level)
	}
	handshake, err := host.Handshake()
	if err != nil {
		return nil, fmt.Errorf("host handshake failed: %v", err)
	}
	if handshake.FixtureSpec != expectedSpec {
		return nil, fmt.Errorf("fixture spec mismatch: runner expects %d, fixture reports %d", expectedSpec, handshake.FixtureSpec)
	}
	casesHash := HashCases(cases)
	summary := Summary{Total: len(selected)}
	reportCases := make([]ReportCase, 0, len(selected))
	coreFailed, coreSkipped, anySkipped := false, false, false
	capabilities := map[string]bool{}
	for _, capability := range handshake.Capabilities {
		capabilities[capability] = true
	}

	for _, item := range selected {
		caseStart := time.Now()
		if reason := missingCapability(item, capabilities); reason != "" {
			anySkipped = true
			if item.Level == LevelCore {
				coreSkipped = true
			}
			summary.Skip++
			reportCases = append(reportCases, ReportCase{
				ID: item.ID, Status: "skip", DurationMS: elapsedMillis(caseStart), Message: reason,
			})
			continue
		}
		if err := setupCase(host, item); err != nil {
			return nil, fmt.Errorf("host setup failed: case `%s` %v", item.ID, err)
		}
		variables := map[string]string{}
		var failure *assertionFailure
		timedOut := false
		failingStep := uint32(0)
		var lastStep uint32
		for index, step := range item.Steps {
			stepNumber := uint32(index + 1)
			if step.Advance != nil {
				if err := host.AdvanceClock(*step.Advance); err != nil {
					return nil, fmt.Errorf("host clock advance failed: case `%s` step %d: %v", item.ID, stepNumber, err)
				}
			}
			when, substErr := substituteWhen(step.When, variables)
			if substErr != nil {
				failure = &assertionFailure{
					expected: rawValue(thenExpected(step.Then)),
					actual:   rawValue(nil),
					message:  fmt.Sprintf("step %d: %s", stepNumber, substErr),
				}
				failingStep = stepNumber
				break
			}
			actual, execErr := host.execute(when, stepStateNeeds(step))
			if execErr != nil {
				timedOut = isTimeoutError(execErr)
				label := "host error"
				if timedOut {
					label = "timeout"
				}
				failure = &assertionFailure{
					expected: rawValue(thenExpected(step.Then)),
					actual:   rawValue(nil),
					message:  fmt.Sprintf("step %d: %s: %s", stepNumber, label, execErr.Error()),
				}
				failingStep = stepNumber
				break
			}
			if mismatch := evaluateThen(when, step.Then, actual); mismatch != nil {
				failure = &assertionFailure{
					expected: rawValue(mismatch.expected),
					actual:   rawValue(mismatch.actual),
					message:  fmt.Sprintf("step %d: %s", stepNumber, mismatch.message),
				}
				failingStep = stepNumber
				break
			}
			if mismatch := applyCaptures(step.Capture, actual, variables); mismatch != nil {
				failure = &assertionFailure{
					expected: rawValue(mismatch.expected),
					actual:   rawValue(mismatch.actual),
					message:  fmt.Sprintf("step %d: %s", stepNumber, mismatch.message),
				}
				failingStep = stepNumber
				break
			}
			lastStep = stepNumber
		}
		duration := elapsedMillis(caseStart)
		if failure != nil {
			if item.Level == LevelCore {
				coreFailed = true
			}
			summary.Fail++
			status := "fail"
			if timedOut {
				status = "timeout"
			}
			step := failingStep
			reportCases = append(reportCases, ReportCase{
				ID: item.ID, Status: status, DurationMS: duration,
				Step: &step, Expected: failure.expected, Actual: failure.actual,
				Message: failure.message,
			})
			continue
		}
		summary.Pass++
		step := lastStep
		reportCases = append(reportCases, ReportCase{
			ID: item.ID, Status: "pass", DurationMS: duration, Step: &step,
		})
	}
	exitCode := ExitPass
	if coreFailed {
		exitCode = ExitFailure
	} else if coreSkipped || (options.FailOnSkip && anySkipped) {
		exitCode = ExitSkip
	}
	report := Report{
		Schema: ReportSchemaVersion, Host: handshake.Host, HostVersion: handshake.HostVersion,
		FixtureSpec: handshake.FixtureSpec, Runner: "go-conformance " + RunnerVersion,
		Started: started.UTC().Format("2006-01-02T15:04:05Z"), CasesHash: casesHash,
		Summary: summary, Cases: reportCases,
	}
	return &RunResult{Report: report, ExitCode: exitCode}, nil
}

func setupCase(host *FixtureHost, item *Case) error {
	if err := host.Reset(); err != nil {
		return fmt.Errorf("reset failed: %v", err)
	}
	if err := host.SetClock(item.ClockAt()); err != nil {
		return fmt.Errorf("set clock failed: %v", err)
	}
	if item.Given != nil {
		if err := host.ApplyGiven(item.Given); err != nil {
			return fmt.Errorf("seed failed: %v", err)
		}
	}
	return nil
}

func isTimeoutError(err error) bool {
	var hostErr *hostError
	if errors.As(err, &hostErr) {
		return hostErr.timeout
	}
	var netErr net.Error
	return errors.As(err, &netErr) && netErr.Timeout()
}

func elapsedMillis(start time.Time) uint64 {
	elapsed := time.Since(start).Milliseconds()
	if elapsed < 0 {
		return 0
	}
	return uint64(elapsed)
}

type assertionFailure struct {
	expected json.RawMessage
	actual   json.RawMessage
	message  string
}

func rawValue(value any) json.RawMessage {
	encoded, err := json.Marshal(value)
	if err != nil {
		return json.RawMessage("null")
	}
	return json.RawMessage(encoded)
}

func thenExpected(then Then) any {
	filtered := map[string]any{}
	for key, value := range then.Raw {
		if strings.HasPrefix(key, "x-") {
			continue
		}
		filtered[key] = value
	}
	return filtered
}

// WriteReport writes a pretty JSON report, creating parent directories.
func WriteReport(report *Report, path string) error {
	parent := filepath.Dir(path)
	if parent != "" && parent != "." {
		if err := os.MkdirAll(parent, 0o755); err != nil {
			return err
		}
	}
	var buffer bytes.Buffer
	encoder := json.NewEncoder(&buffer)
	encoder.SetEscapeHTML(false)
	encoder.SetIndent("", "  ")
	if err := encoder.Encode(report); err != nil {
		return err
	}
	return os.WriteFile(path, buffer.Bytes(), 0o644)
}

// Main is the CLI entry point. It returns the process exit code.
func Main(args []string) int {
	if len(args) == 0 || args[0] == "-h" || args[0] == "--help" || args[0] == "help" {
		fmt.Print(usage)
		return ExitPass
	}
	if args[0] != "run" {
		fmt.Fprintf(os.Stderr, "conformance: unknown command `%s` (try `conformance --help`)\n", args[0])
		return ExitSetup
	}
	for _, argument := range args[1:] {
		if argument == "-h" || argument == "--help" {
			fmt.Print(usage)
			return ExitPass
		}
	}
	code, err := runCommand(args[1:])
	if err != nil {
		fmt.Fprintf(os.Stderr, "conformance: %v\n", err)
		return ExitSetup
	}
	return code
}

func runCommand(args []string) (int, error) {
	var hostName, casesDir, fixture, reportPath, filter, level string
	var failOnSkip bool
	hasFilter := false
	index := 0
	for index < len(args) {
		flag := args[index]
		if flag == "--fail-on-skip" {
			failOnSkip = true
			index++
			continue
		}
		if index+1 >= len(args) {
			return ExitSetup, fmt.Errorf("missing value for `%s`", flag)
		}
		value := args[index+1]
		switch flag {
		case "--host":
			hostName = value
		case "--cases":
			casesDir = value
		case "--fixture":
			fixture = value
		case "--report":
			reportPath = value
		case "--filter":
			filter = value
			hasFilter = true
		case "--level":
			level = value
		default:
			return ExitSetup, fmt.Errorf("unknown option `%s` (try `conformance --help`)", flag)
		}
		index += 2
	}
	if hostName == "" {
		return ExitSetup, errors.New("missing required option `--host`")
	}
	if casesDir == "" {
		return ExitSetup, errors.New("missing required option `--cases`")
	}
	if fixture == "" {
		return ExitSetup, errors.New("missing required option `--fixture`")
	}
	if reportPath == "" {
		return ExitSetup, errors.New("missing required option `--report`")
	}
	if hostName != "go" {
		return ExitSetup, fmt.Errorf("unknown host adapter `%s` (available: go)", hostName)
	}
	if level == "" {
		level = LevelCore
	}
	if level != LevelCore && level != LevelAll {
		return ExitSetup, fmt.Errorf("unknown level `%s` (expected `core` or `all`)", level)
	}
	cases, err := LoadCasesDir(casesDir)
	if err != nil {
		return ExitSetup, err
	}
	if len(cases) == 0 {
		return ExitSetup, fmt.Errorf("no cases found under `%s`", casesDir)
	}
	host, err := ConnectFixture(fixture, DefaultTimeout)
	if err != nil {
		return ExitSetup, err
	}
	defer host.Close()
	options := RunOptions{
		Filter: filter, HasFilter: hasFilter, Level: level, FailOnSkip: failOnSkip,
		ExpectedFixtureSpec: FixtureSpecVersion,
	}
	result, err := RunCases(host, cases, options)
	if err != nil {
		return ExitSetup, err
	}
	if err := WriteReport(&result.Report, reportPath); err != nil {
		return ExitSetup, fmt.Errorf("could not write report `%s`: %v", reportPath, err)
	}
	summary := result.Report.Summary
	target := os.Stdout
	if result.ExitCode != ExitPass {
		target = os.Stderr
	}
	fmt.Fprintf(target, "conformance: %d passed, %d failed, %d skipped (%d total) -> %s\n",
		summary.Pass, summary.Fail, summary.Skip, summary.Total, reportPath)
	if result.ExitCode != ExitPass {
		for _, item := range result.Report.Cases {
			if item.Status == "fail" || item.Status == "timeout" {
				if item.Message != "" {
					fmt.Fprintf(target, "  %s [%s]: %s\n", item.ID, item.Status, item.Message)
				} else {
					fmt.Fprintf(target, "  %s [%s]\n", item.ID, item.Status)
				}
			}
		}
	}
	return result.ExitCode, nil
}

const LevelAll = "all"

func evaluateThen(when When, then Then, actualValue any) *assertionFailure {
	actual, _ := actualValue.(map[string]any)
	get := func(key string) (any, bool) {
		if actual == nil {
			return nil, false
		}
		value, ok := actual[key]
		return value, ok
	}
	if then.Status != nil {
		value, _ := get("status")
		got, ok := asInt64(value)
		if !ok || got != int64(*then.Status) {
			return &assertionFailure{
				expected: rawValue(*then.Status), actual: rawValue(value),
				message: fmt.Sprintf("status: expected %d, got %s", *then.Status, shortValue(value)),
			}
		}
	}
	if then.Headers != nil {
		value, _ := get("headers")
		headers, _ := value.(map[string]any)
		expectedKeys := make([]string, 0, len(then.Headers))
		for key := range then.Headers {
			expectedKeys = append(expectedKeys, key)
		}
		sort.Strings(expectedKeys)
		for _, name := range expectedKeys {
			expectedValue := then.Headers[name]
			var foundKey string
			var foundValue any
			found := false
			for key, candidate := range headers {
				if strings.EqualFold(key, name) {
					foundKey, foundValue, found = key, candidate, true
					break
				}
			}
			if !found {
				return &assertionFailure{
					expected: rawValue(expectedValue), actual: rawValue(nil),
					message: fmt.Sprintf("header `%s`: expected %s, header missing", name, strconv.Quote(expectedValue)),
				}
			}
			got, ok := foundValue.(string)
			if !ok || got != expectedValue {
				return &assertionFailure{
					expected: rawValue(expectedValue), actual: rawValue(foundValue),
					message: fmt.Sprintf("header `%s` (matched header `%s`): expected %s, got %s", name, foundKey, strconv.Quote(expectedValue), shortValue(foundValue)),
				}
			}
		}
	}
	if then.Body != nil {
		body := then.Body
		if body.HasJSON {
			got, ok := actualJSON(actual)
			if !ok {
				return &assertionFailure{expected: rawValue(body.JSON), actual: rawValue(nil), message: "body.json: the step result has no JSON body"}
			}
			if err := SubsetMatches(body.JSON, got); err != nil {
				return &assertionFailure{expected: rawValue(body.JSON), actual: rawValue(got), message: "body.json: " + err.Error()}
			}
		}
		if body.HasText {
			got, ok := actualText(actual)
			if !ok || got != body.Text {
				var actualValue any
				if ok {
					actualValue = got
				}
				return &assertionFailure{expected: rawValue(body.Text), actual: rawValue(actualValue), message: "body.text: expected exact body text"}
			}
		}
		if body.HasContains {
			got, ok := actualText(actual)
			if !ok || !strings.Contains(got, body.Contains) {
				var actualValue any
				if ok {
					actualValue = got
				}
				return &assertionFailure{expected: rawValue(body.Contains), actual: rawValue(actualValue), message: fmt.Sprintf("body.contains: expected substring %s", strconv.Quote(body.Contains))}
			}
		}
		if body.HasHTML {
			got, ok := actualText(actual)
			expectedNormalized := normalizeHTMLSpace(body.HTML)
			if !ok || !strings.Contains(normalizeHTMLSpace(got), expectedNormalized) {
				var actualValue any
				if ok {
					actualValue = got
				}
				return &assertionFailure{expected: rawValue(body.HTML), actual: rawValue(actualValue), message: fmt.Sprintf("body.html: expected normalized HTML to contain %s", strconv.Quote(expectedNormalized))}
			}
		}
		if body.HasNot {
			got, ok := actualText(actual)
			if !ok {
				return &assertionFailure{expected: rawValue(body.NotContains), actual: rawValue(nil), message: "body.not_contains: the step result has no body text"}
			}
			for _, needle := range body.NotContains {
				if strings.Contains(got, needle) {
					return &assertionFailure{
						expected: rawValue(fmt.Sprintf("body without substring %s", strconv.Quote(needle))),
						actual:   rawValue(got),
						message:  fmt.Sprintf("body.not_contains: body contains forbidden substring %s", strconv.Quote(needle)),
					}
				}
			}
		}
	}
	if then.HasRows {
		rowsValue, _ := get("rows")
		actualRows, ok := rowsValue.([]any)
		if !ok {
			return &assertionFailure{expected: rawValue(then.Rows), actual: rawValue(rowsValue), message: "rows: expected an array"}
		}
		if when.RowsAreOrdered() {
			if len(actualRows) != len(then.Rows) {
				return &assertionFailure{expected: rawValue(then.Rows), actual: rawValue(actualRows),
					message: fmt.Sprintf("rows (ordered): expected %d rows, got %d", len(then.Rows), len(actualRows))}
			}
			for index := range then.Rows {
				if err := ValueMatches(then.Rows[index], actualRows[index]); err != nil {
					return &assertionFailure{expected: rawValue(then.Rows), actual: rawValue(actualRows),
						message: fmt.Sprintf("rows[%d] (ordered): %s", index, err.Error())}
				}
			}
		} else if !rowsMatchUnordered(then.Rows, actualRows) {
			return &assertionFailure{expected: rawValue(then.Rows), actual: rawValue(actualRows), message: "rows: expected rows did not match as a set"}
		}
	}
	if then.HasRow {
		rowValue, _ := get("row")
		if err := ValueMatches(then.Row, rowValue); err != nil {
			return &assertionFailure{expected: rawValue(then.Row), actual: rawValue(rowValue), message: "row: " + err.Error()}
		}
	}
	if then.Count != nil {
		countValue, _ := get("count")
		got, ok := asInt64(countValue)
		if !ok || got != *then.Count {
			return &assertionFailure{expected: rawValue(*then.Count), actual: rawValue(countValue),
				message: fmt.Sprintf("count: expected %d, got %s", *then.Count, shortValue(countValue))}
		}
	}
	optional := []struct {
		key      string
		has      bool
		expected any
	}{
		{"errors", then.HasErrors, then.Errors},
		{"mail", then.HasMail, then.Mail},
		{"jobs", then.HasJobs, then.Jobs},
		{"trace", then.HasTrace, then.Trace},
		{"audit", then.HasAudit, then.Audit},
		{"flags", then.HasFlags, then.Flags},
		{"cookies", then.HasCookies, then.Cookies},
	}
	for _, entry := range optional {
		if !entry.has {
			continue
		}
		value, _ := get(entry.key)
		if err := ValueMatches(entry.expected, value); err != nil {
			return &assertionFailure{expected: rawValue(entry.expected), actual: rawValue(value), message: entry.key + ": " + err.Error()}
		}
	}
	return nil
}

func actualText(actual map[string]any) (string, bool) {
	if actual == nil {
		return "", false
	}
	body, ok := actual["body"]
	if !ok {
		return "", false
	}
	switch typed := body.(type) {
	case string:
		return typed, true
	case map[string]any:
		if text, ok := typed["text"].(string); ok {
			return text, true
		}
		if jsonValue, ok := typed["json"]; ok {
			return CanonicalJSON(jsonValue), true
		}
	}
	return "", false
}

func actualJSON(actual map[string]any) (any, bool) {
	if actual == nil {
		return nil, false
	}
	body, ok := actual["body"]
	if !ok {
		return nil, false
	}
	switch typed := body.(type) {
	case string:
		parsed, err := DecodeJSON([]byte(typed))
		if err != nil {
			return nil, false
		}
		return parsed, true
	case map[string]any:
		if value, ok := typed["json"]; ok {
			return value, true
		}
		if text, ok := typed["text"].(string); ok {
			parsed, err := DecodeJSON([]byte(text))
			if err != nil {
				return nil, false
			}
			return parsed, true
		}
		return typed, true
	default:
		return typed, true
	}
}

func rowsMatchUnordered(expected, actual []any) bool {
	if len(expected) != len(actual) {
		return false
	}
	used := make([]bool, len(actual))
	var matchFrom func(int) bool
	matchFrom = func(index int) bool {
		if index == len(expected) {
			return true
		}
		for candidate := range actual {
			if used[candidate] {
				continue
			}
			if ValueMatches(expected[index], actual[candidate]) == nil {
				used[candidate] = true
				if matchFrom(index + 1) {
					return true
				}
				used[candidate] = false
			}
		}
		return false
	}
	return matchFrom(0)
}

func normalizeHTMLSpace(text string) string {
	return strings.Join(strings.Fields(text), " ")
}

func substituteWhen(when When, variables map[string]string) (When, error) {
	if when.Kind == "http" && when.HTTP != nil {
		output := *when.HTTP
		var err error
		if output.Path, err = substituteString(when.HTTP.Path, variables); err != nil {
			return When{}, err
		}
		output.Headers = make(map[string]string, len(when.HTTP.Headers))
		for key, value := range when.HTTP.Headers {
			rendered, err := substituteString(value, variables)
			if err != nil {
				return When{}, err
			}
			output.Headers[key] = rendered
		}
		output.Form = make(map[string]string, len(when.HTTP.Form))
		for key, value := range when.HTTP.Form {
			rendered, err := substituteString(value, variables)
			if err != nil {
				return When{}, err
			}
			output.Form[key] = rendered
		}
		if when.HTTP.HasJSON {
			output.JSON, err = substituteValue(when.HTTP.JSON, variables)
			if err != nil {
				return When{}, err
			}
		}
		if when.HTTP.HasBody {
			output.Body, err = substituteString(when.HTTP.Body, variables)
			if err != nil {
				return When{}, err
			}
		}
		return When{Kind: "http", HTTP: &output}, nil
	}
	if when.Kind == "model" && when.Model != nil {
		output := *when.Model
		var err error
		if when.Model.HasID {
			output.ID, err = substituteValue(when.Model.ID, variables)
			if err != nil {
				return When{}, err
			}
		}
		if when.Model.HasAttrs {
			output.Attributes = make(map[string]any, len(when.Model.Attributes))
			for key, value := range when.Model.Attributes {
				rendered, err := substituteValue(value, variables)
				if err != nil {
					return When{}, err
				}
				output.Attributes[key] = rendered
			}
		}
		if when.Model.Where != nil {
			output.Where, err = substituteWhere(when.Model.Where, variables)
			if err != nil {
				return When{}, err
			}
		}
		if when.Model.HasBinds {
			output.Binds = make([]any, 0, len(when.Model.Binds))
			for _, value := range when.Model.Binds {
				rendered, err := substituteValue(value, variables)
				if err != nil {
					return When{}, err
				}
				output.Binds = append(output.Binds, rendered)
			}
		}
		return When{Kind: "model", Model: &output}, nil
	}
	return when, nil
}

func substituteWhere(condition *Where, variables map[string]string) (*Where, error) {
	if condition == nil {
		return nil, nil
	}
	switch condition.Kind {
	case "field":
		value, err := substituteValue(condition.Value, variables)
		if err != nil {
			return nil, err
		}
		return &Where{Kind: "field", Field: condition.Field, Value: value}, nil
	case "and", "or":
		items := make([]*Where, 0, len(condition.Items))
		for _, item := range condition.Items {
			rendered, err := substituteWhere(item, variables)
			if err != nil {
				return nil, err
			}
			items = append(items, rendered)
		}
		return &Where{Kind: condition.Kind, Items: items}, nil
	case "not":
		rendered, err := substituteWhere(condition.Not, variables)
		if err != nil {
			return nil, err
		}
		return &Where{Kind: "not", Not: rendered}, nil
	}
	return condition, nil
}

func substituteValue(value any, variables map[string]string) (any, error) {
	switch typed := value.(type) {
	case string:
		rendered, err := substituteString(typed, variables)
		if err != nil {
			return nil, err
		}
		return rendered, nil
	case []any:
		output := make([]any, 0, len(typed))
		for _, item := range typed {
			rendered, err := substituteValue(item, variables)
			if err != nil {
				return nil, err
			}
			output = append(output, rendered)
		}
		return output, nil
	case map[string]any:
		output := make(map[string]any, len(typed))
		for key, item := range typed {
			rendered, err := substituteValue(item, variables)
			if err != nil {
				return nil, err
			}
			output[key] = rendered
		}
		return output, nil
	default:
		return value, nil
	}
}

func substituteString(input string, variables map[string]string) (string, error) {
	var output strings.Builder
	rest := input
	for {
		start := strings.Index(rest, "${")
		if start < 0 {
			output.WriteString(rest)
			break
		}
		output.WriteString(rest[:start])
		after := rest[start+2:]
		end := strings.Index(after, "}")
		if end < 0 {
			return "", fmt.Errorf("unterminated placeholder in %q", input)
		}
		name := after[:end]
		if !ValidCaptureName(name) {
			return "", fmt.Errorf("invalid placeholder `${%s}`", name)
		}
		value, ok := variables[name]
		if !ok {
			return "", fmt.Errorf("placeholder `${%s}` has no captured value", name)
		}
		output.WriteString(value)
		rest = after[end+1:]
	}
	return output.String(), nil
}

func applyCaptures(captures []Capture, actual any, variables map[string]string) *assertionFailure {
	actualMap, _ := actual.(map[string]any)
	for _, capture := range captures {
		found, ok := lookupResultPath(actualMap, actual, capture.From)
		if !ok {
			return &assertionFailure{
				expected: rawValue(fmt.Sprintf("field `%s`", capture.From)), actual: rawValue(nil),
				message: fmt.Sprintf("capture `%s`: field `%s` is missing from the step result", capture.Name, capture.From),
			}
		}
		var source string
		switch typed := found.(type) {
		case string:
			source = typed
		case json.Number:
			source = typed.String()
		case int:
			source = strconv.Itoa(typed)
		case int64:
			source = strconv.FormatInt(typed, 10)
		case float64:
			source = strconv.FormatFloat(typed, 'f', -1, 64)
		case bool:
			source = strconv.FormatBool(typed)
		default:
			return &assertionFailure{
				expected: rawValue(fmt.Sprintf("string value at `%s`", capture.From)), actual: rawValue(found),
				message: fmt.Sprintf("capture `%s`: field `%s` must be a string, number or boolean", capture.Name, capture.From),
			}
		}
		compiled := capture.Regexp
		if compiled == nil {
			var err error
			compiled, err = regexp.Compile(capture.Match)
			if err != nil {
				return &assertionFailure{
					expected: rawValue(capture.Match), actual: rawValue(source),
					message: fmt.Sprintf("capture `%s`: invalid regex: %v", capture.Name, err),
				}
			}
		}
		matches := compiled.FindAllStringSubmatchIndex(source, -1)
		if len(matches) != 1 {
			return &assertionFailure{
				expected: rawValue(fmt.Sprintf("one match of /%s/", capture.Match)),
				actual:   rawValue(source),
				message:  fmt.Sprintf("capture `%s`: /%s/ matched %d times (must match exactly once)", capture.Name, capture.Match, len(matches)),
			}
		}
		if len(matches[0]) < 4 || matches[0][2] < 0 {
			return &assertionFailure{
				expected: rawValue(fmt.Sprintf("capture group 1 of /%s/", capture.Match)),
				actual:   rawValue(source),
				message:  fmt.Sprintf("capture `%s`: capture group 1 did not match", capture.Name),
			}
		}
		variables[capture.Name] = source[matches[0][2]:matches[0][3]]
	}
	return nil
}

func lookupResultPath(actual map[string]any, root any, path string) (any, bool) {
	if strings.HasPrefix(path, "body.json") {
		rest := strings.TrimPrefix(path, "body.json")
		if rest == "" {
			return actualJSON(actual)
		}
		if strings.HasPrefix(rest, ".") {
			jsonValue, ok := actualJSON(actual)
			if !ok {
				return nil, false
			}
			return lookupPath(jsonValue, rest[1:])
		}
	}
	if path == "body.text" {
		text, ok := actualText(actual)
		if !ok {
			return nil, false
		}
		return text, true
	}
	return lookupPath(root, path)
}

func lookupPath(root any, path string) (any, bool) {
	current := root
	for _, segment := range strings.Split(path, ".") {
		if segment == "" {
			return nil, false
		}
		switch typed := current.(type) {
		case map[string]any:
			value, ok := typed[segment]
			if !ok {
				return nil, false
			}
			current = value
		case []any:
			index, err := strconv.Atoi(segment)
			if err != nil || index < 0 || index >= len(typed) {
				return nil, false
			}
			current = typed[index]
		default:
			return nil, false
		}
	}
	return current, true
}
