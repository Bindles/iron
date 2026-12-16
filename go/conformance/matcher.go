package conformance

import (
	"encoding/json"
	"fmt"
	"sort"
	"strconv"
	"strings"
)

// ValueMatches matches actual against expected exactly, allowing the three
// shared matchers at any depth.
func ValueMatches(expected, actual any) error {
	return matchExact(expected, actual, "$")
}

// SubsetMatches matches actual against expected as a JSON subset. Extra object
// keys in actual are allowed; arrays must have the same length.
func SubsetMatches(expected, actual any) error {
	return matchSubset(expected, actual, "$")
}

func matchExact(expected, actual any, path string) error {
	if handled, err := matchSentinel(expected, actual, path); handled {
		return err
	}
	switch wanted := expected.(type) {
	case nil:
		if actual == nil {
			return nil
		}
	case bool:
		if got, ok := actual.(bool); ok && got == wanted {
			return nil
		}
	case json.Number:
		if isNumber(actual) && numbersEqual(wanted, actual) {
			return nil
		}
	case string:
		if got, ok := actual.(string); ok && got == wanted {
			return nil
		}
	case []any:
		got, ok := actual.([]any)
		if !ok {
			break
		}
		if len(got) != len(wanted) {
			return fmt.Errorf("%s: expected an array of %d items, got %d (%s)", path, len(wanted), len(got), shortValue(actual))
		}
		for index := range wanted {
			if err := matchExact(wanted[index], got[index], fmt.Sprintf("%s[%d]", path, index)); err != nil {
				return err
			}
		}
		return nil
	case map[string]any:
		got, ok := actual.(map[string]any)
		if !ok {
			break
		}
		for _, key := range sortedKeys(wanted) {
			gotValue, present := got[key]
			if !present {
				return fmt.Errorf("%s.%s: expected %s, but the field is missing", path, key, shortValue(wanted[key]))
			}
			if err := matchExact(wanted[key], gotValue, path+"."+key); err != nil {
				return err
			}
		}
		for _, key := range sortedKeys(got) {
			if _, present := wanted[key]; !present {
				return fmt.Errorf("%s.%s: unexpected field with value %s", path, key, shortValue(got[key]))
			}
		}
		return nil
	}
	// Allow numeric values constructed as Go ints/floats to match JSON numbers.
	if isNumber(expected) && isNumber(actual) && numbersEqual(expected, actual) {
		return nil
	}
	return fmt.Errorf("%s: expected %s, got %s", path, shortValue(expected), shortValue(actual))
}

func matchSubset(expected, actual any, path string) error {
	if handled, err := matchSentinel(expected, actual, path); handled {
		return err
	}
	if wanted, ok := expected.(map[string]any); ok {
		got, ok := actual.(map[string]any)
		if !ok {
			return fmt.Errorf("%s: expected %s, got %s", path, shortValue(expected), shortValue(actual))
		}
		for _, key := range sortedKeys(wanted) {
			gotValue, present := got[key]
			if !present {
				return fmt.Errorf("%s.%s: expected %s, but the field is missing", path, key, shortValue(wanted[key]))
			}
			if err := matchSubset(wanted[key], gotValue, path+"."+key); err != nil {
				return err
			}
		}
		return nil
	}
	if wanted, ok := expected.([]any); ok {
		got, ok := actual.([]any)
		if !ok {
			return fmt.Errorf("%s: expected %s, got %s", path, shortValue(expected), shortValue(actual))
		}
		if len(got) != len(wanted) {
			return fmt.Errorf("%s: expected an array of %d items, got %d (%s)", path, len(wanted), len(got), shortValue(actual))
		}
		for index := range wanted {
			if err := matchSubset(wanted[index], got[index], fmt.Sprintf("%s[%d]", path, index)); err != nil {
				return err
			}
		}
		return nil
	}
	return matchExact(expected, actual, path)
}

func matchSentinel(expected, actual any, path string) (bool, error) {
	text, ok := expected.(string)
	if !ok {
		return false, nil
	}
	switch text {
	case "$any", "$not_null":
		if actual == nil {
			return true, fmt.Errorf("%s: expected a non-null value, got %s", path, shortValue(actual))
		}
		return true, nil
	}
	if needle, ok := strings.CutPrefix(text, "$contains:"); ok {
		if got, ok := actual.(string); ok {
			if strings.Contains(got, needle) {
				return true, nil
			}
			return true, fmt.Errorf("%s: expected a string containing %s, got %s", path, strconv.Quote(needle), strconv.Quote(got))
		}
		return true, fmt.Errorf("%s: expected a string containing %s, got %s", path, strconv.Quote(needle), shortValue(actual))
	}
	return false, nil
}

func isNumber(value any) bool {
	switch value.(type) {
	case json.Number, int, int64, uint64, float64, float32:
		return true
	}
	return false
}

func numberAsFloat64(value any) (float64, bool) {
	switch typed := value.(type) {
	case json.Number:
		number, err := typed.Float64()
		return number, err == nil
	case int:
		return float64(typed), true
	case int64:
		return float64(typed), true
	case uint64:
		return float64(typed), true
	case float64:
		return typed, true
	case float32:
		return float64(typed), true
	}
	return 0, false
}

func numbersEqual(left, right any) bool {
	if leftNumber, ok := left.(json.Number); ok {
		if rightNumber, ok := right.(json.Number); ok && leftNumber.String() == rightNumber.String() {
			return true
		}
	}
	leftFloat, leftOK := numberAsFloat64(left)
	rightFloat, rightOK := numberAsFloat64(right)
	return leftOK && rightOK && leftFloat == rightFloat
}

func sortedKeys(object map[string]any) []string {
	keys := make([]string, 0, len(object))
	for key := range object {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}

func shortValue(value any) string {
	text := CanonicalJSON(value)
	runes := []rune(text)
	if len(runes) > 120 {
		return string(runes[:117]) + "..."
	}
	return text
}
