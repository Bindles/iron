package fixture

import (
	"net/http"

	"github.com/Bindles/iron/go/host"
)

type routeHandler func(*server, http.ResponseWriter, *http.Request)

// routeSpec is one fixture route. The same registry owns the router method
// and pattern, the handler, and the trace metadata used for matched requests.
// An empty traceRoute keeps the route field null, matching the Rust fixture's
// trace labels for routes outside its trace table.
type routeSpec struct {
	method     string
	pattern    string
	serve      routeHandler
	controller string
	query      string
	traceRoute string
}

// tracedRoute sets the route label to the route pattern.
func tracedRoute(method, pattern string, serve routeHandler, controller, query string) routeSpec {
	return routeSpec{
		method:     method,
		pattern:    pattern,
		serve:      serve,
		controller: controller,
		query:      query,
		traceRoute: pattern,
	}
}

// authRoute is an AnyMethod auth route whose label uses the wildcard form.
func authRoute(method, pattern string, serve routeHandler, controller, traceRoute string) routeSpec {
	return routeSpec{
		method:     method,
		pattern:    pattern,
		serve:      serve,
		controller: controller,
		query:      "select",
		traceRoute: traceRoute,
	}
}

// defaultRoute keeps router fallback trace labels and a null route field.
func defaultRoute(method, pattern string, serve routeHandler) routeSpec {
	return routeSpec{
		method:     method,
		pattern:    pattern,
		serve:      serve,
		controller: "Router#dispatch",
		query:      "select",
	}
}

type routeRegistry struct {
	specs     []routeSpec
	byPattern map[string][]int
}

func newRouteRegistry(specs []routeSpec) routeRegistry {
	registry := routeRegistry{specs: specs, byPattern: make(map[string][]int)}
	for index, spec := range specs {
		registry.byPattern[spec.pattern] = append(registry.byPattern[spec.pattern], index)
	}
	return registry
}

// featureRouteSpecs returns a copy of the fixture route registry. Specific
// feature routes keep their allowed methods; the router turns a known path
// with an unsupported method into 405 and an unknown path into 404, both with
// the shared JSON error shape.
func featureRouteSpecs() []routeSpec {
	return append([]routeSpec(nil), fixtureRoutes.specs...)
}

// fixtureRoutes is built once so request dispatch and trace lookup do not
// allocate a route table per call.
var fixtureRoutes = newRouteRegistry([]routeSpec{
	authRoute(host.AnyMethod, "/auth", serveAuthFeature, "AuthController#dispatch", "/auth/*"),
	authRoute(host.AnyMethod, "/auth/*", serveAuthFeature, "AuthController#dispatch", "/auth/*"),
	authRoute(host.AnyMethod, "/admin/auth", serveAuthFeature, "AdminAuthController#dispatch", "/admin/auth/*"),
	authRoute(host.AnyMethod, "/admin/auth/*", serveAuthFeature, "AdminAuthController#dispatch", "/admin/auth/*"),
	tracedRoute(http.MethodGet, "/audit", serveAuditFeature, "AuditController#index", "select audit_events"),
	tracedRoute(http.MethodPost, "/audit", serveAuditFeature, "AuditController#record", "insert audit_events"),
	tracedRoute(http.MethodPost, "/audit/:id/restore", serveAuditFeature, "AuditController#restore", "select audit_events"),
	tracedRoute(http.MethodPost, "/audit/:id/replay", serveAuditFeature, "AuditController#replay", "select audit_events"),
	tracedRoute(http.MethodGet, "/flags", serveFlagsFeature, "FlagsController#index", "select flags"),
	tracedRoute(http.MethodPut, "/flags/:name", serveFlagsFeature, "FlagsController#upsert", "upsert flags"),
	tracedRoute(http.MethodGet, "/flags/:name/evaluate", serveFlagsFeature, "FlagsController#evaluate", "select flags"),
	tracedRoute(http.MethodGet, "/tenants", serveTenancyFeature, "TenancyController#index", "select tenants"),
	tracedRoute(http.MethodPost, "/tenants", serveTenancyFeature, "TenancyController#create", "insert tenants"),
	tracedRoute(http.MethodGet, "/tenants/:id", serveTenancyFeature, "TenancyController#show", "select tenants"),
	tracedRoute(http.MethodDelete, "/tenants/:id", serveTenancyFeature, "TenancyController#destroy", "delete tenants"),
	tracedRoute(http.MethodGet, "/tenancy/items", serveTenancyFeature, "TenancyItemsController#index", "select tenant_items"),
	tracedRoute(http.MethodGet, "/tenancy/items/:key", serveTenancyFeature, "TenancyItemsController#show", "select tenant_items"),
	tracedRoute(http.MethodPut, "/tenancy/items/:key", serveTenancyFeature, "TenancyItemsController#upsert", "upsert tenant_items"),
	tracedRoute(http.MethodGet, "/t/:tenant/tenancy/items", serveTenancyFeature, "TenancyItemsController#index", "select tenant_items"),
	tracedRoute(http.MethodGet, "/t/:tenant/tenancy/items/:key", serveTenancyFeature, "TenancyItemsController#show", "select tenant_items"),
	tracedRoute(http.MethodPut, "/t/:tenant/tenancy/items/:key", serveTenancyFeature, "TenancyItemsController#upsert", "upsert tenant_items"),
	tracedRoute(http.MethodGet, "/posts", servePostsFeature, "PostsController#index", "select posts"),
	tracedRoute(http.MethodPost, "/posts", servePostsFeature, "PostsController#create", "insert posts"),
	tracedRoute(http.MethodGet, "/posts/:id", servePostsFeature, "PostsController#show", "select posts"),
	tracedRoute(http.MethodPatch, "/posts/:id", servePostsFeature, "PostsController#update", "update posts"),
	tracedRoute(http.MethodDelete, "/posts/:id", servePostsFeature, "PostsController#destroy", "delete posts"),
	tracedRoute(http.MethodPost, "/files", serveFilesUploadFeature, "FilesController#create", "insert files"),
	tracedRoute(http.MethodGet, "/files/:id", serveFilesDownloadFeature, "FilesController#show", "select files"),
	tracedRoute(http.MethodPost, "/webhooks/test", serveWebhooksTestFeature, "WebhooksController#create", "select"),
	tracedRoute(http.MethodPost, "/jobs/run", serveJobsRunFeature, "JobsController#run", "update jobs"),
	defaultRoute(http.MethodGet, "/webhooks/endpoints", serveWebhooksFeature),
	defaultRoute(http.MethodPost, "/webhooks/endpoints", serveWebhooksFeature),
	defaultRoute(http.MethodGet, "/webhooks/endpoints/:id", serveWebhooksFeature),
	defaultRoute(http.MethodGet, "/webhooks/events", serveWebhooksFeature),
	defaultRoute(http.MethodPost, "/webhooks/events", serveWebhooksFeature),
	defaultRoute(http.MethodGet, "/webhooks/events/:id", serveWebhooksFeature),
	defaultRoute(http.MethodPost, "/webhooks/sign", serveWebhooksFeature),
	defaultRoute(http.MethodPost, "/webhooks/verify", serveWebhooksFeature),
	defaultRoute(http.MethodGet, "/webhooks/guard", serveWebhooksFeature),
	defaultRoute(http.MethodPut, "/webhooks/guard", serveWebhooksFeature),
	defaultRoute(http.MethodPost, "/webhooks/guard/check", serveWebhooksFeature),
	defaultRoute(http.MethodGet, "/webhooks/log", serveWebhooksFeature),
	defaultRoute(http.MethodPut, "/webhooks/log", serveWebhooksFeature),
	defaultRoute(http.MethodPost, "/webhooks/retry", serveWebhooksFeature),
	defaultRoute(http.MethodGet, "/webhooks/deliveries", serveWebhooksFeature),
	defaultRoute(http.MethodPost, "/webhooks/deliveries", serveWebhooksFeature),
	defaultRoute(http.MethodGet, "/webhooks/deliveries/:id", serveWebhooksFeature),
	defaultRoute(http.MethodPost, "/webhooks/deliveries/:id/in-flight", serveWebhooksFeature),
	defaultRoute(http.MethodPost, "/webhooks/deliveries/:id/attempts", serveWebhooksFeature),
	defaultRoute(http.MethodPost, "/webhooks/deliveries/:id/replay", serveWebhooksFeature),
	defaultRoute(http.MethodGet, "/jobs/queue", serveJobsFeature),
	defaultRoute(http.MethodPost, "/jobs/queue/enqueue", serveJobsFeature),
	defaultRoute(http.MethodPost, "/jobs/queue/run", serveJobsFeature),
	defaultRoute(http.MethodPost, "/jobs/queue/reopen", serveJobsFeature),
	defaultRoute(http.MethodPost, "/scheduler/next", serveJobsFeature),
	defaultRoute(http.MethodGet, "/scheduler/jobs", serveJobsFeature),
	defaultRoute(http.MethodPost, "/scheduler/jobs", serveJobsFeature),
	defaultRoute(http.MethodPost, "/scheduler/tick", serveJobsFeature),
	defaultRoute(http.MethodPut, "/scheduler/leader", serveJobsFeature),
	defaultRoute(http.MethodDelete, "/scheduler/leader", serveJobsFeature),
	defaultRoute(http.MethodPost, "/scheduler/lease/acquire", serveJobsFeature),
	defaultRoute(http.MethodDelete, "/scheduler/lease", serveJobsFeature),
	defaultRoute(http.MethodGet, "/media/policy", serveMediaFeature),
	defaultRoute(http.MethodPut, "/media/policy", serveMediaFeature),
	defaultRoute(http.MethodGet, "/media/assets", serveMediaFeature),
	defaultRoute(http.MethodPost, "/media/assets", serveMediaFeature),
	defaultRoute(http.MethodPost, "/media/variants", serveMediaFeature),
	defaultRoute(http.MethodPost, "/media/signed-urls", serveMediaFeature),
	defaultRoute(http.MethodPost, "/media/signed-urls/verify", serveMediaFeature),
	defaultRoute(http.MethodGet, "/media/assets/*", serveMediaFeature),
	defaultRoute(http.MethodDelete, "/media/assets/*", serveMediaFeature),
	defaultRoute(http.MethodGet, "/storage/info", serveStorageFeature),
	defaultRoute(http.MethodPost, "/storage/signed-urls", serveStorageFeature),
	defaultRoute(http.MethodPost, "/storage/signed-urls/verify", serveStorageFeature),
	defaultRoute(http.MethodPut, "/storage/blobs/*", serveStorageFeature),
	defaultRoute(http.MethodGet, "/storage/blobs/*", serveStorageFeature),
	defaultRoute(http.MethodDelete, "/storage/blobs/*", serveStorageFeature),
})

// featureRouter registers every fixture route with its own handler on the
// shared host router.
func featureRouter(f *Fixture) *host.Router {
	s := &server{fixture: f}
	router := host.NewRouter()
	for _, spec := range fixtureRoutes.specs {
		route := spec
		router.Handle(route.method, route.pattern, http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			route.serve(s, w, r)
		}))
	}
	return router
}
