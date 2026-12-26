package fixture

import (
	"fmt"
	"net/http"
	"sort"
	"strings"
)

const (
	tenancyBaseDomain   = "example.test"
	tenancyPathPrefix   = "t"
	maxTenantIDLen      = 63
	maxTenantNameLen    = 200
	maxTenantItemKeyLen = 128
)

type tenantDef struct {
	id     string
	name   string
	active bool
}

func (t tenantDef) public() map[string]any {
	return map[string]any{
		"id":     t.id,
		"name":   t.name,
		"active": t.active,
	}
}

func asciiLower(input string) string {
	bytes := []byte(input)
	for index, value := range bytes {
		if value >= 'A' && value <= 'Z' {
			bytes[index] = value + ('a' - 'A')
		}
	}
	return string(bytes)
}

func normalizeTenantID(raw string) (string, *apiError) {
	normalized := asciiLower(strings.TrimSpace(raw))
	if normalized == "" {
		return "", bad("a tenant id is required")
	}
	if len(normalized) > maxTenantIDLen {
		return "", bad(fmt.Sprintf("a tenant id must be at most %d bytes", maxTenantIDLen))
	}
	if strings.HasPrefix(normalized, "-") || strings.HasSuffix(normalized, "-") {
		return "", bad("a tenant id cannot start or end with a hyphen")
	}
	previousHyphen := false
	for _, character := range normalized {
		if character == '-' {
			if previousHyphen {
				return "", bad("a tenant id cannot contain two hyphens in a row")
			}
			previousHyphen = true
			continue
		}
		if (character >= 'a' && character <= 'z') || (character >= '0' && character <= '9') {
			previousHyphen = false
			continue
		}
		return "", bad(fmt.Sprintf("a tenant id cannot contain '%c'; use lowercase letters, digits or a single hyphen", character))
	}
	return normalized, nil
}

func normalizeTenantName(raw string) (string, *apiError) {
	name := strings.TrimSpace(raw)
	if name == "" {
		return "", bad("a tenant display name is required")
	}
	if len(name) > maxTenantNameLen {
		return "", bad(fmt.Sprintf("a tenant display name must be at most %d bytes", maxTenantNameLen))
	}
	return name, nil
}

func stripHostPort(host string) (string, bool) {
	host = strings.TrimSpace(host)
	if host == "" || strings.HasPrefix(host, "[") {
		return "", false
	}
	if index := strings.LastIndex(host, ":"); index > 0 && index < len(host)-1 {
		port := host[index+1:]
		digits := true
		for _, character := range port {
			if character < '0' || character > '9' {
				digits = false
				break
			}
		}
		if digits {
			host = host[:index]
		}
	}
	host = strings.TrimRight(host, ".")
	if host == "" {
		return "", false
	}
	return host, true
}

func resolveTenantHost(host string) (string, bool, *apiError) {
	host, ok := stripHostPort(host)
	if !ok {
		return "", false, nil
	}
	if strings.EqualFold(host, tenancyBaseDomain) {
		return "", false, nil
	}
	suffix := "." + tenancyBaseDomain
	if len(host) <= len(suffix) || !strings.EqualFold(host[len(host)-len(suffix):], suffix) {
		return "", false, nil
	}
	label := host[:len(host)-len(suffix)]
	if label == "" || strings.Contains(label, ".") {
		return "", false, nil
	}
	id, apiErr := normalizeTenantID(label)
	if apiErr != nil {
		return "", false, apiErr
	}
	return id, true, nil
}

func resolveTenantPath(path string) (string, bool, *apiError) {
	if index := strings.IndexAny(path, "?#"); index >= 0 {
		path = path[:index]
	}
	segments := make([]string, 0)
	for _, segment := range strings.Split(path, "/") {
		if segment != "" {
			segments = append(segments, segment)
		}
	}
	if len(segments) == 0 || segments[0] != tenancyPathPrefix {
		return "", false, nil
	}
	if len(segments) < 2 {
		return "", false, nil
	}
	id, apiErr := normalizeTenantID(segments[1])
	if apiErr != nil {
		return "", false, apiErr
	}
	return id, true, nil
}

func resolveTenantID(host, path string) (string, *apiError) {
	if id, ok, apiErr := resolveTenantHost(host); apiErr != nil {
		return "", apiErr
	} else if ok {
		return id, nil
	}
	if id, ok, apiErr := resolveTenantPath(path); apiErr != nil {
		return "", apiErr
	} else if ok {
		return id, nil
	}
	return "", bad("a tenant is required")
}

func (f *Fixture) resolveTenant(r *http.Request) (string, *apiError) {
	id, apiErr := resolveTenantID(r.Host, r.URL.EscapedPath())
	if apiErr != nil {
		return "", apiErr
	}
	f.mu.Lock()
	tenant, ok := f.tenants[id]
	f.mu.Unlock()
	if !ok {
		return "", &apiError{status: http.StatusNotFound, message: fmt.Sprintf("tenant `%s` does not exist", id)}
	}
	if !tenant.active {
		return "", &apiError{status: http.StatusForbidden, message: fmt.Sprintf("tenant `%s` is disabled", id)}
	}
	return id, nil
}

func parseTenantCreate(raw []byte) (tenantDef, *apiError) {
	value, err := decodeJSON(raw)
	if err != nil {
		return tenantDef{}, bad("invalid JSON")
	}
	object, ok := value.(map[string]any)
	if !ok {
		return tenantDef{}, bad("body must be a JSON object")
	}
	for key := range object {
		switch key {
		case "id", "name", "active":
		default:
			return tenantDef{}, bad("unknown field `" + key + "`")
		}
	}
	rawID, ok := object["id"]
	if !ok {
		return tenantDef{}, bad("`id` is required")
	}
	idText, ok := rawID.(string)
	if !ok {
		return tenantDef{}, bad("`id` must be a string")
	}
	rawName, ok := object["name"]
	if !ok {
		return tenantDef{}, bad("`name` is required")
	}
	nameText, ok := rawName.(string)
	if !ok {
		return tenantDef{}, bad("`name` must be a string")
	}
	active := true
	if rawActive, ok := object["active"]; ok {
		parsed, ok := rawActive.(bool)
		if !ok {
			return tenantDef{}, bad("`active` must be a boolean")
		}
		active = parsed
	}
	id, apiErr := normalizeTenantID(idText)
	if apiErr != nil {
		return tenantDef{}, apiErr
	}
	name, apiErr := normalizeTenantName(nameText)
	if apiErr != nil {
		return tenantDef{}, apiErr
	}
	return tenantDef{id: id, name: name, active: active}, nil
}

func parseTenantItem(raw []byte) (string, *apiError) {
	value, err := decodeJSON(raw)
	if err != nil {
		return "", bad("invalid JSON")
	}
	object, ok := value.(map[string]any)
	if !ok {
		return "", bad("body must be a JSON object")
	}
	for key := range object {
		if key != "value" {
			return "", bad("unknown field `" + key + "`")
		}
	}
	rawValue, ok := object["value"]
	if !ok {
		return "", bad("`value` is required")
	}
	text, ok := rawValue.(string)
	if !ok {
		return "", bad("`value` must be a string")
	}
	return text, nil
}

func parseTenancyItemPath(path string) (key string, hasKey bool, ok bool) {
	segments := make([]string, 0)
	for _, segment := range strings.Split(strings.Trim(path, "/"), "/") {
		if segment != "" {
			segments = append(segments, segment)
		}
	}
	switch {
	case len(segments) == 2 && segments[0] == "tenancy" && segments[1] == "items":
		return "", false, true
	case len(segments) == 3 && segments[0] == "tenancy" && segments[1] == "items":
		return segments[2], true, true
	case len(segments) == 4 && segments[0] == "t" && segments[2] == "tenancy" && segments[3] == "items":
		return "", false, true
	case len(segments) == 5 && segments[0] == "t" && segments[2] == "tenancy" && segments[3] == "items":
		return segments[4], true, true
	default:
		return "", false, false
	}
}

func validateTenantItemKey(key string) *apiError {
	if key == "" {
		return bad("an item key is required")
	}
	if len(key) > maxTenantItemKeyLen {
		return bad(fmt.Sprintf("an item key must be at most %d bytes", maxTenantItemKeyLen))
	}
	return nil
}

// TenancyHTTP handles the /tenants and tenant item routes.
func (f *Fixture) TenancyHTTP(r *http.Request, body []byte) (int, any) {
	path := r.URL.Path
	rawPath := r.URL.EscapedPath()
	if path == "/tenants" {
		switch r.Method {
		case http.MethodGet:
			return f.tenantsList()
		case http.MethodPost:
			return f.tenantsCreate(body)
		default:
			return http.StatusNotFound, map[string]any{"error": "not found"}
		}
	}
	if strings.HasPrefix(path, "/tenants/") {
		idText := strings.TrimPrefix(path, "/tenants/")
		if idText == "" || strings.Contains(idText, "/") {
			return http.StatusNotFound, map[string]any{"error": "not found"}
		}
		switch r.Method {
		case http.MethodGet:
			return f.tenantShow(idText)
		case http.MethodDelete:
			return f.tenantRemove(idText)
		default:
			return http.StatusNotFound, map[string]any{"error": "not found"}
		}
	}
	key, hasKey, ok := parseTenancyItemPath(rawPath)
	if !ok {
		return http.StatusNotFound, map[string]any{"error": "not found"}
	}
	if !hasKey {
		if r.Method != http.MethodGet {
			return http.StatusNotFound, map[string]any{"error": "not found"}
		}
		return f.tenantItemsList(r)
	}
	switch r.Method {
	case http.MethodGet:
		return f.tenantItemShow(r, key)
	case http.MethodPut:
		return f.tenantItemPut(r, key, body)
	default:
		return http.StatusNotFound, map[string]any{"error": "not found"}
	}
}

func (f *Fixture) tenantsList() (int, any) {
	f.mu.Lock()
	ids := make([]string, 0, len(f.tenants))
	for id := range f.tenants {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	tenants := make([]any, 0, len(ids))
	for _, id := range ids {
		tenants = append(tenants, f.tenants[id].public())
	}
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"tenants": tenants}
}

func (f *Fixture) tenantsCreate(body []byte) (int, any) {
	tenant, apiErr := parseTenantCreate(body)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	f.mu.Lock()
	if f.tenants == nil {
		f.tenants = map[string]tenantDef{}
	}
	if _, exists := f.tenants[tenant.id]; exists {
		f.mu.Unlock()
		return http.StatusConflict, map[string]any{"error": fmt.Sprintf("tenant `%s` already exists", tenant.id)}
	}
	f.tenants[tenant.id] = tenant
	f.mu.Unlock()
	return http.StatusCreated, map[string]any{"tenant": tenant.public()}
}

func (f *Fixture) tenantShow(idText string) (int, any) {
	id, apiErr := normalizeTenantID(idText)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	f.mu.Lock()
	tenant, ok := f.tenants[id]
	f.mu.Unlock()
	if !ok {
		return http.StatusNotFound, map[string]any{"error": fmt.Sprintf("tenant `%s` does not exist", id)}
	}
	return http.StatusOK, map[string]any{"tenant": tenant.public()}
}

func (f *Fixture) tenantRemove(idText string) (int, any) {
	id, apiErr := normalizeTenantID(idText)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	f.mu.Lock()
	_, removed := f.tenants[id]
	if removed {
		delete(f.tenants, id)
		delete(f.tenantItems, id)
	}
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"removed": removed}
}

func (f *Fixture) tenantItemsList(r *http.Request) (int, any) {
	tenant, apiErr := f.resolveTenant(r)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	f.mu.Lock()
	itemsMap := f.tenantItems[tenant]
	keys := make([]string, 0, len(itemsMap))
	for key := range itemsMap {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	items := make([]any, 0, len(keys))
	for _, key := range keys {
		items = append(items, map[string]any{"tenant": tenant, "key": key, "value": itemsMap[key]})
	}
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"items": items}
}

func (f *Fixture) tenantItemShow(r *http.Request, key string) (int, any) {
	tenant, apiErr := f.resolveTenant(r)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := validateTenantItemKey(key); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	f.mu.Lock()
	value, ok := f.tenantItems[tenant][key]
	f.mu.Unlock()
	if !ok {
		return http.StatusNotFound, map[string]any{"error": fmt.Sprintf("item `%s` not found", key)}
	}
	return http.StatusOK, map[string]any{"item": map[string]any{"tenant": tenant, "key": key, "value": value}}
}

func (f *Fixture) tenantItemPut(r *http.Request, key string, body []byte) (int, any) {
	tenant, apiErr := f.resolveTenant(r)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := validateTenantItemKey(key); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	value, apiErr := parseTenantItem(body)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	f.mu.Lock()
	if f.tenantItems == nil {
		f.tenantItems = map[string]map[string]string{}
	}
	if f.tenantItems[tenant] == nil {
		f.tenantItems[tenant] = map[string]string{}
	}
	f.tenantItems[tenant][key] = value
	f.mu.Unlock()
	return http.StatusOK, map[string]any{"item": map[string]any{"tenant": tenant, "key": key, "value": value}}
}
