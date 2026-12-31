package rules

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestChangePlanMatchesSharedFixture(t *testing.T) {
	path := filepath.Join("..", "..", "crates", "iron-rules", "fixtures", "change-plan.tsv")
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read shared fixture: %v", err)
	}
	lines := strings.Split(strings.TrimRight(string(data), "\r\n"), "\n")
	if len(lines) == 0 {
		t.Fatal("shared fixture is empty")
	}
	const header = "change\tstyleSwappable\trouteSkipped\thasDom\thasBaseline\tbaselineReason\texpectedKind\texpectedValue"
	if lines[0] != header {
		t.Fatalf("header = %q, want %q", lines[0], header)
	}
	count := 0
	for _, line := range lines[1:] {
		fields := strings.Split(line, "\t")
		if len(fields) != 8 {
			t.Fatalf("malformed fixture line %q", line)
		}
		baselineReason := ""
		if fields[5] != "none" {
			baselineReason = fields[5]
		}
		options := Options{
			StyleSwappable: fields[1] == "true",
			RouteSkipped:   fields[2] == "true",
			HasDom:         fields[3] == "true",
			HasBaseline:    fields[4] == "true",
			BaselineReason: baselineReason,
		}
		got := ChangePlan(fields[0], options)
		want := Outcome{}
		if fields[6] == "reload" {
			want.Reload = fields[7]
		} else {
			want.Action = fields[7]
		}
		if got != want {
			t.Fatalf("change=%s options=%+v: got %+v, want %+v", fields[0], options, got, want)
		}
		count++
	}
	if count != 288 {
		t.Fatalf("fixture cases = %d, want 288", count)
	}
}
