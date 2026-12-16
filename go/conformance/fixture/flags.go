package fixture

import (
	"fmt"
	"net/http"
	"net/url"
	"sort"
	"strings"
)

const maxFlagNameLen = 128

type flagDefinition struct {
	name       string
	enabled    bool
	percentage int
	allow      []string
	deny       []string
	killSwitch bool
}

func (d flagDefinition) public() map[string]any {
	allow := make([]string, len(d.allow))
	copy(allow, d.allow)
	deny := make([]string, len(d.deny))
	copy(deny, d.deny)
	return map[string]any{
		"name":        d.name,
		"enabled":     d.enabled,
		"percentage":  d.percentage,
		"allow":       allow,
		"deny":        deny,
		"kill_switch": d.killSwitch,
	}
}

func sortedSubjects(values []string) []string {
	seen := map[string]bool{}
	out := make([]string, 0, len(values))
	for _, value := range values {
		if seen[value] {
			continue
		}
		seen[value] = true
		out = append(out, value)
	}
	sort.Strings(out)
	return out
}

func containsSubject(values []string, subject string) bool {
	for _, value := range values {
		if value == subject {
			return true
		}
	}
	return false
}

func validateFlagName(name string) *apiError {
	if name == "" {
		return bad("a flag name must not be empty")
	}
	if len(name) > maxFlagNameLen {
		return bad(fmt.Sprintf("a flag name must be at most %d bytes", maxFlagNameLen))
	}
	for _, char := range name {
		if (char >= 'a' && char <= 'z') || (char >= 'A' && char <= 'Z') ||
			(char >= '0' && char <= '9') || char == '_' || char == '-' || char == '.' || char == ':' {
			continue
		}
		return bad("a flag name cannot contain `" + string(char) + "`; use letters, digits, `_`, `-`, `.` or `:`")
	}
	return nil
}

func parseFlagDefinition(name string, raw []byte) (flagDefinition, *apiError) {
	value, err := decodeJSON(raw)
	if err != nil {
		return flagDefinition{}, bad("invalid JSON")
	}
	object, ok := value.(map[string]any)
	if !ok {
		return flagDefinition{}, bad("body must be a JSON object")
	}
	for key := range object {
		switch key {
		case "enabled", "percentage", "allow", "deny", "kill_switch":
		default:
			return flagDefinition{}, bad("unknown field `" + key + "`")
		}
	}
	def := flagDefinition{name: name, allow: []string{}, deny: []string{}}
	if rawEnabled, ok := object["enabled"]; ok {
		enabled, ok := rawEnabled.(bool)
		if !ok {
			return flagDefinition{}, bad("`enabled` must be a boolean")
		}
		def.enabled = enabled
	}
	if rawPercentage, ok := object["percentage"]; ok {
		percentage, ok := decodeNumber(rawPercentage)
		if !ok || percentage < 0 || percentage > 100 {
			return flagDefinition{}, bad("`percentage` must be an integer from 0 to 100")
		}
		def.percentage = int(percentage)
	}
	for _, key := range []string{"allow", "deny"} {
		rawList, ok := object[key]
		if !ok {
			continue
		}
		items, ok := rawList.([]any)
		if !ok {
			return flagDefinition{}, bad("`" + key + "` must be an array of strings")
		}
		subjects := make([]string, 0, len(items))
		for _, item := range items {
			text, ok := item.(string)
			if !ok {
				return flagDefinition{}, bad("`" + key + "` must be an array of strings")
			}
			subjects = append(subjects, text)
		}
		if key == "allow" {
			def.allow = sortedSubjects(subjects)
		} else {
			def.deny = sortedSubjects(subjects)
		}
	}
	if rawKill, ok := object["kill_switch"]; ok {
		killSwitch, ok := rawKill.(bool)
		if !ok {
			return flagDefinition{}, bad("`kill_switch` must be a boolean")
		}
		def.killSwitch = killSwitch
	}
	if apiErr := validateFlagName(name); apiErr != nil {
		return flagDefinition{}, apiErr
	}
	return def, nil
}

func rolloutBucket(flagName, subject string) int {
	const offset uint64 = 0xcbf29ce484222325
	const prime uint64 = 0x100000001b3
	hash := offset
	for index := 0; index < len(flagName); index++ {
		hash ^= uint64(flagName[index])
		hash *= prime
	}
	hash ^= 0xff
	hash *= prime
	for index := 0; index < len(subject); index++ {
		hash ^= uint64(subject[index])
		hash *= prime
	}
	return int(hash % 100)
}

// FlagsHTTP handles the /flags feature routes.
func (f *Fixture) FlagsHTTP(r *http.Request, body []byte) (int, any) {
	path := r.URL.Path
	if path == "/flags" {
		if r.Method != http.MethodGet {
			return http.StatusNotFound, map[string]any{"error": "not found"}
		}
		return http.StatusOK, map[string]any{"flags": f.flagDefinitions()}
	}
	const prefix = "/flags/"
	if !strings.HasPrefix(path, prefix) {
		return http.StatusNotFound, map[string]any{"error": "not found"}
	}
	parts := strings.Split(strings.TrimPrefix(path, prefix), "/")
	if len(parts) == 1 {
		if r.Method != http.MethodPut {
			return http.StatusNotFound, map[string]any{"error": "not found"}
		}
		return f.flagsUpsert(parts[0], body)
	}
	if len(parts) == 2 && parts[1] == "evaluate" && r.Method == http.MethodGet {
		return f.flagsEvaluate(parts[0], r.URL.Query())
	}
	return http.StatusNotFound, map[string]any{"error": "not found"}
}

func (f *Fixture) flagsUpsert(name string, body []byte) (int, any) {
	def, apiErr := parseFlagDefinition(name, body)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	f.mu.Lock()
	if f.flags == nil {
		f.flags = map[string]flagDefinition{}
	}
	f.flags[name] = def
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"flag": def.public()}
}

func (f *Fixture) flagsEvaluate(name string, query url.Values) (int, any) {
	for key := range query {
		if key != "subject" {
			return http.StatusBadRequest, map[string]any{"error": "unknown query parameter `" + key + "`"}
		}
	}
	subjects, ok := query["subject"]
	if !ok || len(subjects) == 0 {
		return http.StatusBadRequest, map[string]any{"error": "`subject` query parameter is required"}
	}
	subject := subjects[0]
	f.mu.Lock()
	def, found := f.flags[name]
	f.mu.Unlock()
	evaluation := map[string]any{"enabled": false, "reason": "not_found", "bucket": nil}
	if found {
		switch {
		case def.killSwitch:
			evaluation = map[string]any{"enabled": false, "reason": "kill_switch", "bucket": nil}
		case !def.enabled:
			evaluation = map[string]any{"enabled": false, "reason": "disabled", "bucket": nil}
		case containsSubject(def.deny, subject):
			evaluation = map[string]any{"enabled": false, "reason": "deny_list", "bucket": nil}
		case containsSubject(def.allow, subject):
			evaluation = map[string]any{"enabled": true, "reason": "allow_list", "bucket": nil}
		default:
			bucket := rolloutBucket(def.name, subject)
			evaluation = map[string]any{
				"enabled": bucket < def.percentage,
				"reason":  "percentage",
				"bucket":  bucket,
			}
		}
	}
	return http.StatusOK, map[string]any{"evaluation": evaluation}
}

func (f *Fixture) flagDefinitions() []any {
	f.mu.Lock()
	defer f.mu.Unlock()
	names := make([]string, 0, len(f.flags))
	for name := range f.flags {
		names = append(names, name)
	}
	sort.Strings(names)
	flags := make([]any, 0, len(names))
	for _, name := range names {
		flags = append(flags, f.flags[name].public())
	}
	return flags
}

func (f *Fixture) clearFlags() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	cleared := len(f.flags)
	f.flags = map[string]flagDefinition{}
	return cleared
}
