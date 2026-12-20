package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"
)

func TestMedianAndPercentile(t *testing.T) {
	if got := round3(medianSorted([]float64{1, 3, 5})); got != 3 {
		t.Fatalf("median odd = %v, want 3", got)
	}
	if got := round3(medianSorted([]float64{1, 2, 4, 10})); got != 3 {
		t.Fatalf("median even = %v, want 3", got)
	}
	values := []float64{5, 1, 3, 2, 4}
	if got := round3(percentile(values, 50)); got != 3 {
		t.Fatalf("p50 = %v, want 3", got)
	}
	if got := round3(percentile(values, 95)); got != 5 {
		t.Fatalf("p95 = %v, want 5", got)
	}
	if got := percentile(nil, 95); got != 0 {
		t.Fatalf("empty percentile = %v, want 0", got)
	}
}

func TestStartupURLRegex(t *testing.T) {
	line := "conformance-fixture listening on http://127.0.0.1:43210 fixture_spec=7"
	if got := startupURL.FindString(line); got != "http://127.0.0.1:43210" {
		t.Fatalf("startup URL = %q", got)
	}
	if got := startupURL.FindString("no url here"); got != "" {
		t.Fatalf("unexpected URL %q", got)
	}
}

func TestProxySwitchAndGenerationHeader(t *testing.T) {
	first := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprint(w, `{"flags":[]}`)
	}))
	defer first.Close()
	second := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprint(w, `{"flags":[]}`)
	}))
	defer second.Close()

	proxy, err := newSpikeProxy(first.URL)
	if err != nil {
		t.Fatal(err)
	}
	defer proxy.close()
	client := newHTTPClient(time.Second)

	result := probeOnce(client, proxy.url)
	if !result.ok || result.gen != "1" {
		t.Fatalf("first probe = %+v, want ok generation 1", result)
	}
	gen2, err := newGeneration("2", second.URL)
	if err != nil {
		t.Fatal(err)
	}
	proxy.switchTo(gen2)
	result = probeOnce(client, proxy.url)
	if !result.ok || result.gen != "2" {
		t.Fatalf("second probe = %+v, want ok generation 2", result)
	}
}

func TestProxyReturns502AndGenerationOnDeadTarget(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {}))
	deadURL := server.URL
	server.Close()
	proxy, err := newSpikeProxy(deadURL)
	if err != nil {
		t.Fatal(err)
	}
	defer proxy.close()
	result := probeOnce(newHTTPClient(time.Second), proxy.url)
	if result.ok || result.status != http.StatusBadGateway || result.gen != "1" {
		t.Fatalf("dead target probe = %+v, want 502 generation 1", result)
	}
}

func TestSummarizeTrialsKeepsRawValues(t *testing.T) {
	stop1, stop2 := 2.0, 4.0
	trials := []trialResult{
		{Trial: 1, Mode: "restart", StopMS: &stop1, FirstRequestMS: 5},
		{Trial: 2, Mode: "restart", StopMS: &stop2, FirstRequestMS: 9},
	}
	summary := summarizeTrials("restart", trials)
	if summary["stop_ms"].Median != 3 {
		t.Fatalf("stop median = %v, want 3", summary["stop_ms"].Median)
	}
	if len(summary["first_request_ms"].Raw) != 2 {
		t.Fatalf("raw = %v", summary["first_request_ms"].Raw)
	}
	data, err := json.Marshal(summary["stop_ms"])
	if err != nil {
		t.Fatal(err)
	}
	var decoded map[string]any
	if err := json.Unmarshal(data, &decoded); err != nil {
		t.Fatal(err)
	}
	if decoded["median"] != 3.0 {
		t.Fatalf("json median = %v", decoded["median"])
	}
}
