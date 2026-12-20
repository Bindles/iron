package host

import (
	"net/http"
	"strconv"
	"strings"
)

// AnyMethod registers a route for every HTTP method.
const AnyMethod = "*"

type patternSegment struct {
	literal  string
	param    string
	wildcard bool
}

type route struct {
	method   string
	pattern  string
	segments []patternSegment
	handler  http.Handler
}

// Router is a small method-and-path router shared by Go hosts. It supports
// literal segments, :name parameters and a final * wildcard for one or more
// non-empty segments. It returns JSON 404 and 405 errors, adds Allow in route
// registration order (with HEAD after GET) on 405, handles HEAD through GET
// with no body, and stores the matched route pattern and parameters in the
// request context.
type Router struct {
	routes []route
}

// NewRouter returns an empty router.
func NewRouter() *Router {
	return &Router{}
}

// Handle registers a handler for method and pattern. method may be AnyMethod.
// A final * matches one or more non-empty remaining segments.
func (rt *Router) Handle(method, pattern string, handler http.Handler) {
	if !strings.HasPrefix(pattern, "/") {
		panic("host: route pattern must start with /")
	}
	if handler == nil {
		panic("host: route handler must not be nil")
	}
	method = strings.ToUpper(strings.TrimSpace(method))
	if method == "" {
		panic("host: route method must not be empty")
	}
	rt.routes = append(rt.routes, route{
		method:   method,
		pattern:  pattern,
		segments: parsePattern(pattern),
		handler:  handler,
	})
}

// HandleFunc registers a handler function for method and pattern.
func (rt *Router) HandleFunc(method, pattern string, handler http.HandlerFunc) {
	rt.Handle(method, pattern, handler)
}

func parsePattern(pattern string) []patternSegment {
	trimmed := strings.TrimPrefix(pattern, "/")
	if trimmed == "" {
		return nil
	}
	parts := strings.Split(trimmed, "/")
	segments := make([]patternSegment, 0, len(parts))
	for index, part := range parts {
		switch {
		case part == "*":
			if index != len(parts)-1 {
				panic("host: wildcard must be the final route segment")
			}
			segments = append(segments, patternSegment{wildcard: true})
		case strings.HasPrefix(part, ":") && len(part) > 1:
			segments = append(segments, patternSegment{param: part[1:]})
		default:
			segments = append(segments, patternSegment{literal: part})
		}
	}
	return segments
}

func splitPath(path string) []string {
	trimmed := strings.TrimPrefix(path, "/")
	if trimmed == "" {
		return nil
	}
	return strings.Split(trimmed, "/")
}

func (rt route) match(pathSegments []string) (map[string]string, bool) {
	params := map[string]string{}
	if len(rt.segments) == 0 {
		return params, len(pathSegments) == 0
	}
	for index, segment := range rt.segments {
		if segment.wildcard {
			if index >= len(pathSegments) {
				return nil, false
			}
			for _, value := range pathSegments[index:] {
				if value == "" {
					return nil, false
				}
			}
			params["wildcard"] = strings.Join(pathSegments[index:], "/")
			return params, true
		}
		if index >= len(pathSegments) {
			return nil, false
		}
		value := pathSegments[index]
		if segment.param != "" {
			if value == "" {
				return nil, false
			}
			params[segment.param] = value
			continue
		}
		if value != segment.literal {
			return nil, false
		}
	}
	return params, len(rt.segments) == len(pathSegments)
}

type candidate struct {
	route  *route
	params map[string]string
}

// ServeHTTP dispatches one request.
func (rt *Router) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	path := r.URL.EscapedPath()
	if path == "" {
		path = r.URL.Path
	}
	pathSegments := splitPath(path)
	matches := make([]candidate, 0, 4)
	for index := range rt.routes {
		if params, ok := rt.routes[index].match(pathSegments); ok {
			matches = append(matches, candidate{route: &rt.routes[index], params: params})
		}
	}
	if len(matches) == 0 {
		WriteError(w, http.StatusNotFound, "not found")
		return
	}
	method := strings.ToUpper(r.Method)
	selected := -1
	for index, match := range matches {
		if match.route.method == AnyMethod || match.route.method == method {
			selected = index
			break
		}
	}
	headFallback := false
	if selected < 0 && method == http.MethodHead {
		for index, match := range matches {
			if match.route.method == http.MethodGet {
				selected = index
				headFallback = true
				break
			}
		}
	}
	if selected < 0 {
		if meta := RequestMetaOf(r); meta != nil {
			meta.Route = matches[0].route.pattern
			meta.Params = matches[0].params
		}
		allowed := make([]string, 0, len(matches)+1)
		seen := map[string]bool{}
		hasExplicitHead := false
		for _, match := range matches {
			methodName := match.route.method
			if methodName == AnyMethod {
				continue
			}
			if methodName == http.MethodHead {
				hasExplicitHead = true
			}
			if !seen[methodName] {
				seen[methodName] = true
				allowed = append(allowed, methodName)
			}
		}
		if seen[http.MethodGet] && !hasExplicitHead {
			withHead := make([]string, 0, len(allowed)+1)
			for _, methodName := range allowed {
				withHead = append(withHead, methodName)
				if methodName == http.MethodGet {
					withHead = append(withHead, http.MethodHead)
				}
			}
			allowed = withHead
		}
		w.Header().Set("Allow", strings.Join(allowed, ","))
		WriteError(w, http.StatusMethodNotAllowed, "method not allowed")
		return
	}
	chosen := matches[selected]
	meta := RequestMetaOf(r)
	request := r
	if meta == nil {
		meta = &RequestMeta{}
		request = withMeta(r, meta)
	}
	meta.Route = chosen.route.pattern
	meta.Params = chosen.params
	if headFallback {
		handlerRequest := request.Clone(request.Context())
		handlerRequest.Method = http.MethodGet
		serveHead(w, handlerRequest, chosen.route.handler)
		return
	}
	chosen.route.handler.ServeHTTP(w, request)
}

type headResponseWriter struct {
	header http.Header
	status int
	bytes  int
}

func (w *headResponseWriter) Header() http.Header { return w.header }

func (w *headResponseWriter) WriteHeader(status int) {
	if w.status == 0 {
		w.status = status
	}
}

func (w *headResponseWriter) Write(data []byte) (int, error) {
	if w.status == 0 {
		w.status = http.StatusOK
	}
	w.bytes += len(data)
	return len(data), nil
}

func bodyAllowed(status int) bool {
	return status >= 200 && status != http.StatusNoContent && status != http.StatusNotModified
}

func serveHead(w http.ResponseWriter, r *http.Request, handler http.Handler) {
	writer := &headResponseWriter{header: w.Header()}
	handler.ServeHTTP(writer, r)
	status := writer.status
	if status == 0 {
		status = http.StatusOK
	}
	if writer.bytes > 0 {
		if adder, ok := w.(interface{ AddBytes(int) }); ok {
			adder.AddBytes(writer.bytes)
		}
	}
	if writer.bytes > 0 && w.Header().Get("Content-Length") == "" && bodyAllowed(status) {
		w.Header().Set("Content-Length", strconv.Itoa(writer.bytes))
	}
	w.WriteHeader(status)
}
