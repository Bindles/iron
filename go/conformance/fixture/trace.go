package fixture

import (
	"fmt"

	"github.com/Bindles/iron/go/host"
	"github.com/Bindles/iron/go/trace"
)

// traceDescription resolves trace metadata from the same route registry used
// for router registration and dispatch. A matched path whose method is not
// allowed keeps its route label when the table sets one, with the router
// controller and select query; an unmatched path has no route label.
func traceDescription(method string, meta host.RequestMeta) host.TraceDescription {
	description := host.TraceDescription{
		Controller:   "Router#dispatch",
		Query:        "select",
		Render:       "json",
		RenderFormat: "json",
	}
	if meta.Route == "" {
		return description
	}
	indices, ok := fixtureRoutes.byPattern[meta.Route]
	if !ok {
		route := meta.Route
		description.Route = &route
		return description
	}
	for _, index := range indices {
		spec := fixtureRoutes.specs[index]
		if spec.method == host.AnyMethod || spec.method == method {
			setRouteDescription(&description, spec)
			return description
		}
	}
	setRouteDescription(&description, fixtureRoutes.specs[indices[0]])
	description.Controller = "Router#dispatch"
	description.Query = "select"
	return description
}

func setRouteDescription(description *host.TraceDescription, spec routeSpec) {
	if spec.traceRoute != "" {
		route := spec.traceRoute
		description.Route = &route
	}
	description.Controller = spec.controller
	description.Query = spec.query
}

func (f *Fixture) nextRequestID() string {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.traceSeq++
	return fmt.Sprintf("req-%d", f.traceSeq)
}

func (f *Fixture) tracesList() []trace.Trace {
	return f.traces.List()
}

func (f *Fixture) clearTraces() int {
	return f.traces.Clear()
}
