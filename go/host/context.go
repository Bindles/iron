package host

import (
	"context"
	"net/http"
)

// RequestMeta is the per-request host metadata stored in the request context.
type RequestMeta struct {
	RequestID         string
	SuppliedRequestID bool
	Route             string
	Params            map[string]string
}

type metaKey struct{}

func withMeta(r *http.Request, meta *RequestMeta) *http.Request {
	return r.WithContext(context.WithValue(r.Context(), metaKey{}, meta))
}

// MetaFromContext returns the host metadata attached to ctx, or nil.
func MetaFromContext(ctx context.Context) *RequestMeta {
	meta, _ := ctx.Value(metaKey{}).(*RequestMeta)
	return meta
}

// RequestMetaOf returns the host metadata attached to the request, or nil.
func RequestMetaOf(r *http.Request) *RequestMeta {
	return MetaFromContext(r.Context())
}

// RequestIDFromContext returns the effective request id, or an empty string.
func RequestIDFromContext(ctx context.Context) string {
	if meta := MetaFromContext(ctx); meta != nil {
		return meta.RequestID
	}
	return ""
}

// RoutePatternFromContext returns the matched route pattern, or an empty
// string when no route matched.
func RoutePatternFromContext(ctx context.Context) string {
	if meta := MetaFromContext(ctx); meta != nil {
		return meta.Route
	}
	return ""
}

// RequestID returns the effective request id for r, or an empty string.
func RequestID(r *http.Request) string {
	return RequestIDFromContext(r.Context())
}

// RoutePattern returns the matched route pattern for r, or an empty string.
func RoutePattern(r *http.Request) string {
	return RoutePatternFromContext(r.Context())
}

// Param returns one matched path parameter, or an empty string.
func Param(r *http.Request, name string) string {
	if meta := MetaFromContext(r.Context()); meta != nil {
		return meta.Params[name]
	}
	return ""
}
