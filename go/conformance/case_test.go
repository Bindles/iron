package conformance

import (
	"strings"
	"testing"
)

func decodeCase(t *testing.T, text string) any {
	t.Helper()
	value, err := DecodeJSON([]byte(text))
	if err != nil {
		t.Fatalf("decode case: %v", err)
	}
	return value
}

func TestParseCaseRejectsUnknownFieldsButKeepsExtensions(t *testing.T) {
	base := `{
		"schema": 1,
		"id": "orm.find.example",
		"feature": "orm.find",
		"level": "core",
		"steps": [{
			"when": {"kind": "model", "op": "find", "model": "Post", "id": 10},
			"then": {"row": {"id": 10}}
		}]
	}`
	if _, err := ParseCase(decodeCase(t, base)); err != nil {
		t.Fatalf("base case should parse: %v", err)
	}
	extended := strings.Replace(base, `"level": "core",`, `"level": "core", "x-note": "reader extension",`, 1)
	extended = strings.Replace(extended, `"when": {"kind": "model", "op": "find", "model": "Post", "id": 10}`, `"when": {"kind": "model", "op": "find", "model": "Post", "id": 10, "x-kind": true}`, 1)
	if _, err := ParseCase(decodeCase(t, extended)); err != nil {
		t.Fatalf("x- extensions should parse: %v", err)
	}
	unknown := strings.Replace(base, `"level": "core",`, `"level": "core", "bogus": 1,`, 1)
	if _, err := ParseCase(decodeCase(t, unknown)); err == nil || !strings.Contains(err.Error(), "unknown field `bogus`") {
		t.Fatalf("unknown field error = %v", err)
	}
	badStep := strings.Replace(base, `"then": {"row": {"id": 10}}`, `"then": {"row": {"id": 10}, "bogus": true}`, 1)
	if _, err := ParseCase(decodeCase(t, badStep)); err == nil || !strings.Contains(err.Error(), "unknown field `bogus`") {
		t.Fatalf("unknown then field error = %v", err)
	}
}

func TestCanonicalHashIgnoresWhitespaceAndKeyOrder(t *testing.T) {
	firstText := `{"schema":1,"id":"orm.hash.example","feature":"orm.hash","level":"core","steps":[{"when":{"kind":"model","op":"find","model":"Post","id":10},"then":{"row":{"id":10}}}]}`
	secondText := `{
		"steps": [{
			"then": {"row": {"id": 10}},
			"when": {"id": 10, "model": "Post", "op": "find", "kind": "model"}
		}],
		"level": "core",
		"feature": "orm.hash",
		"id": "orm.hash.example",
		"schema": 1
	}`
	first, err := ParseCase(decodeCase(t, firstText))
	if err != nil {
		t.Fatal(err)
	}
	second, err := ParseCase(decodeCase(t, secondText))
	if err != nil {
		t.Fatal(err)
	}
	if HashCase(first) != HashCase(second) {
		t.Fatalf("hash differs for equivalent cases: %s vs %s", HashCase(first), HashCase(second))
	}
	changedText := strings.Replace(secondText, `"id": 10`, `"id": 11`, 1)
	changed, err := ParseCase(decodeCase(t, changedText))
	if err != nil {
		t.Fatal(err)
	}
	if HashCase(changed) == HashCase(second) {
		t.Fatal("hash did not change when case content changed")
	}
}

func TestCaptureRequiresOneGroupAndExtendedSQLNotes(t *testing.T) {
	noGroup := `{"schema":1,"id":"http.capture.example","feature":"http.capture","level":"core","steps":[{"when":{"kind":"http","method":"GET","path":"/x"},"then":{"status":200},"capture":{"token":{"from":"body.text","match":"token"}}}]}`
	if _, err := ParseCase(decodeCase(t, noGroup)); err == nil || !strings.Contains(err.Error(), "exactly one capture group") {
		t.Fatalf("capture group error = %v", err)
	}
	sqlCore := `{"schema":1,"id":"orm.sql.example","feature":"orm.sql","level":"core","notes":"range","steps":[{"when":{"kind":"model","op":"sql","statement":"SELECT id FROM posts"},"then":{"rows":[]}}]}`
	if _, err := ParseCase(decodeCase(t, sqlCore)); err == nil || !strings.Contains(err.Error(), "allowed only at extended level") {
		t.Fatalf("sql level error = %v", err)
	}
	sqlNoNotes := `{"schema":1,"id":"orm.sql.example","feature":"orm.sql","level":"extended","steps":[{"when":{"kind":"model","op":"sql","statement":"SELECT id FROM posts"},"then":{"rows":[]}}]}`
	if _, err := ParseCase(decodeCase(t, sqlNoNotes)); err == nil || !strings.Contains(err.Error(), "needs a case `notes` entry") {
		t.Fatalf("sql notes error = %v", err)
	}
}

func TestValueAndSubsetMatchers(t *testing.T) {
	expected := decodeCase(t, `{"id":1,"name":"$any","rows":[{"id":"$not_null"}],"text":"$contains:token"}`)
	actual := decodeCase(t, `{"id":1.0,"name":"Ada","rows":[{"id":2,"extra":true}],"text":"a token here"}`)
	if err := SubsetMatches(expected, actual); err != nil {
		t.Fatalf("subset should match: %v", err)
	}
	if err := ValueMatches(expected, actual); err == nil {
		t.Fatal("exact match should reject extra keys and array length differences")
	}
	if err := ValueMatches(decodeCase(t, `"$any"`), nil); err == nil {
		t.Fatal("$any must reject null")
	}
	if err := ValueMatches(decodeCase(t, `"$contains:token"`), "nothing"); err == nil {
		t.Fatal("$contains must reject a missing substring")
	}
}
