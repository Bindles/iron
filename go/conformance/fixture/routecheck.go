package fixture

import (
	"net/http"
	"strings"
)

type routeCheckEntry struct {
	method  string
	pattern string
}

// routeCheckTable mirrors the static route_check.routes list in fixture spec v10.
var routeCheckTable = []routeCheckEntry{
	{"GET", "/posts"},
	{"POST", "/posts"},
	{"GET", "/posts/:id"},
	{"PATCH", "/posts/:id"},
	{"DELETE", "/posts/:id"},
	{"POST", "/files"},
	{"GET", "/files/:id"},
	{"GET", "/storage/blobs/*"},
	{"PUT", "/storage/blobs/*"},
	{"DELETE", "/storage/blobs/*"},
	{"GET", "/flags"},
	{"PUT", "/flags/:name"},
	{"GET", "/flags/:name/evaluate"},
	{"GET", "/webhooks/endpoints"},
	{"*", "/auth/*"},
	{"*", "/admin/auth/*"},
}

func routeCheckSegments(path string) []string {
	stripped := strings.TrimPrefix(path, "/")
	if stripped == "" {
		return []string{}
	}
	return strings.Split(strings.TrimRight(stripped, "/"), "/")
}

// routeCheckMatch matches one normalized pattern against one normalized path.
// :name captures one non-empty segment; *name or * captures the rest.
func routeCheckMatch(pattern, path string) (map[string]string, bool) {
	patternSegments := routeCheckSegments(pattern)
	pathSegments := routeCheckSegments(path)
	params := map[string]string{}
	pathIndex := 0
	for _, segment := range patternSegments {
		if strings.HasPrefix(segment, ":") {
			name := strings.TrimPrefix(segment, ":")
			if paren := strings.IndexByte(name, '('); paren >= 0 {
				name = name[:paren]
			}
			if name == "" || pathIndex >= len(pathSegments) {
				return nil, false
			}
			value := pathSegments[pathIndex]
			if value == "" {
				return nil, false
			}
			params[name] = value
			pathIndex++
		} else if strings.HasPrefix(segment, "*") {
			rest := strings.Join(pathSegments[pathIndex:], "/")
			if rest == "" {
				return nil, false
			}
			name := strings.TrimLeft(strings.TrimPrefix(segment, "*"), "*")
			if name == "" {
				name = "wildcard"
			}
			params[name] = rest
			pathIndex = len(pathSegments)
		} else {
			if pathIndex >= len(pathSegments) || pathSegments[pathIndex] != segment {
				return nil, false
			}
			pathIndex++
		}
	}
	if pathIndex != len(pathSegments) {
		return nil, false
	}
	return params, true
}

func normalizeRouteCheck(method, path string) (string, string, string) {
	normalizedMethod := strings.ToUpper(strings.TrimSpace(method))
	if normalizedMethod == "" {
		return "", "", "invalid route-check method"
	}
	for _, char := range normalizedMethod {
		if (char < 'A' || char > 'Z') && char != '-' {
			return "", "", "invalid route-check method"
		}
	}
	trimmed := strings.TrimSpace(path)
	if !strings.HasPrefix(trimmed, "/") {
		return "", "", "route-check path must start with /"
	}
	withoutFragment := trimmed
	if index := strings.IndexByte(withoutFragment, '#'); index >= 0 {
		withoutFragment = withoutFragment[:index]
	}
	withoutQuery := withoutFragment
	if index := strings.IndexByte(withoutQuery, '?'); index >= 0 {
		withoutQuery = withoutQuery[:index]
	}
	for len(withoutQuery) > 1 && strings.HasSuffix(withoutQuery, "/") {
		withoutQuery = withoutQuery[:len(withoutQuery)-1]
	}
	return normalizedMethod, withoutQuery, ""
}

func (s *server) handleRouteCheck(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodGet {
		writeError(w, http.StatusNotFound, "not found")
		return
	}
	query := r.URL.Query()
	rawMethod, hasMethod := query["method"]
	rawPath, hasPath := query["path"]
	if !hasMethod || !hasPath || len(rawMethod) == 0 || len(rawPath) == 0 {
		writeError(w, http.StatusBadRequest, "route-check requires method and path")
		return
	}
	method, path, problem := normalizeRouteCheck(rawMethod[0], rawPath[0])
	if problem != "" {
		writeError(w, http.StatusBadRequest, problem)
		return
	}
	for _, entry := range routeCheckTable {
		if entry.method != "*" && !strings.EqualFold(entry.method, method) {
			continue
		}
		if params, ok := routeCheckMatch(entry.pattern, path); ok {
			writeJSON(w, http.StatusOK, map[string]any{
				"matched": true,
				"method":  method,
				"path":    path,
				"route":   entry.pattern,
				"params":  params,
				"reason":  nil,
			})
			return
		}
	}
	writeJSON(w, http.StatusOK, map[string]any{
		"matched": false,
		"method":  method,
		"path":    path,
		"route":   nil,
		"params":  map[string]string{},
		"reason":  "no route matches " + method + " " + path,
	})
}
