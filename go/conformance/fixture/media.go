package fixture

import (
	"bytes"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"unicode"
)

const (
	mediaDefaultMaxBytes = 20 * 1024 * 1024
	mediaMaxVariantEdge  = 8192
	mediaMaxVariants     = 16
	mediaMaxFileName     = 255
	mediaMaxKeyBytes     = 512
	mediaMaxKeyStem      = 48
	mediaMaxVariantName  = 40
	mediaMaxChecksum     = 128
	mediaSigningSecret   = "iron-media-conformance-secret"
	mediaSigningBaseURL  = "https://media.conformance.test/"
)

type mediaPolicy struct {
	maxBytes uint64
	allowed  []string
}

func defaultMediaAllowed() []string {
	return []string{
		"application/pdf",
		"image/avif",
		"image/gif",
		"image/jpeg",
		"image/png",
		"image/webp",
		"text/csv",
		"text/plain",
	}
}

func defaultMediaPolicy() mediaPolicy {
	return mediaPolicy{maxBytes: mediaDefaultMaxBytes, allowed: defaultMediaAllowed()}
}

type mediaMetadata struct {
	key         string
	fileName    string
	contentType string
	size        uint64
	kind        string
	checksum    *string
}

func (m mediaMetadata) equal(other mediaMetadata) bool {
	if m.key != other.key || m.fileName != other.fileName || m.contentType != other.contentType ||
		m.size != other.size || m.kind != other.kind {
		return false
	}
	if (m.checksum == nil) != (other.checksum == nil) {
		return false
	}
	return m.checksum == nil || *m.checksum == *other.checksum
}

type mediaVariant struct {
	name   string
	width  uint32
	height uint32
	mode   string
}

func (v mediaVariant) public() map[string]any {
	return map[string]any{
		"name":   v.name,
		"width":  v.width,
		"height": v.height,
		"mode":   v.mode,
	}
}

type mediaAsset struct {
	metadata mediaMetadata
	bytes    []byte
	variants []mediaVariant
}

func (a *mediaAsset) public() map[string]any {
	variants := make([]any, 0, len(a.variants))
	for _, variant := range a.variants {
		variants = append(variants, variant.public())
	}
	public := map[string]any{
		"key":          a.metadata.key,
		"file_name":    a.metadata.fileName,
		"content_type": a.metadata.contentType,
		"size":         a.metadata.size,
		"kind":         a.metadata.kind,
		"variants":     variants,
	}
	if a.metadata.checksum != nil {
		public["checksum"] = *a.metadata.checksum
	}
	return public
}

type mediaState struct {
	policy mediaPolicy
	assets map[string]*mediaAsset
}

func (m *mediaState) reset() {
	m.policy = defaultMediaPolicy()
	m.assets = map[string]*mediaAsset{}
}

func mediaPolicyPublic(policy mediaPolicy) map[string]any {
	allowed := make([]string, len(policy.allowed))
	copy(allowed, policy.allowed)
	return map[string]any{
		"max_bytes": policy.maxBytes,
		"allowed":   allowed,
	}
}

func mediaObject(raw []byte) (map[string]any, *apiError) {
	value, err := decodeJSON(raw)
	if err != nil {
		return nil, bad("invalid JSON")
	}
	object, ok := value.(map[string]any)
	if !ok {
		return nil, bad("body must be a JSON object")
	}
	return object, nil
}

func mediaCheckFields(object map[string]any, allowed ...string) *apiError {
	keys := make([]string, 0, len(object))
	for key := range object {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	for _, key := range keys {
		found := false
		for _, name := range allowed {
			if key == name {
				found = true
				break
			}
		}
		if !found {
			return bad("unknown field `" + key + "`")
		}
	}
	return nil
}

func mediaRequiredString(object map[string]any, name string) (string, *apiError) {
	value, ok := object[name]
	if !ok {
		return "", bad("`" + name + "` is required")
	}
	text, ok := value.(string)
	if !ok {
		return "", bad("`" + name + "` must be a string")
	}
	return text, nil
}

func mediaOptionalString(object map[string]any, name string) (*string, *apiError) {
	value, ok := object[name]
	if !ok || value == nil {
		return nil, nil
	}
	text, ok := value.(string)
	if !ok {
		return nil, bad("`" + name + "` must be a string")
	}
	return &text, nil
}

func mediaRequiredUint(object map[string]any, name string) (uint64, *apiError) {
	value, ok := object[name]
	if !ok {
		return 0, bad("`" + name + "` is required")
	}
	number, ok := webhookUintValue(value)
	if !ok {
		return 0, bad("`" + name + "` must be a non-negative integer")
	}
	return number, nil
}

func mediaRequiredU32(object map[string]any, name string) (uint32, *apiError) {
	number, apiErr := mediaRequiredUint(object, name)
	if apiErr != nil {
		return 0, apiErr
	}
	if number > uint64(^uint32(0)) {
		return 0, bad("`" + name + "` is out of range")
	}
	return uint32(number), nil
}

func mediaAsciiLower(input string) string {
	output := []byte(input)
	for index, character := range output {
		if character >= 'A' && character <= 'Z' {
			output[index] = character + ('a' - 'A')
		}
	}
	return string(output)
}

func mediaIsMimeToken(character byte) bool {
	return character >= 'a' && character <= 'z' ||
		character >= 'A' && character <= 'Z' ||
		character >= '0' && character <= '9' ||
		strings.IndexByte("!#$&^_.+-", character) >= 0
}

func mediaParseContentType(input string) (string, *apiError) {
	invalid := bad("`" + input + "` is not a valid content type")
	base := input
	if index := strings.IndexByte(base, ';'); index >= 0 {
		base = base[:index]
	}
	base = mediaAsciiLower(strings.TrimSpace(base))
	top, sub, ok := strings.Cut(base, "/")
	if !ok || top == "" || sub == "" || strings.Contains(sub, "/") {
		return "", invalid
	}
	for index := 0; index < len(top); index++ {
		if !mediaIsMimeToken(top[index]) {
			return "", invalid
		}
	}
	for index := 0; index < len(sub); index++ {
		if !mediaIsMimeToken(sub[index]) {
			return "", invalid
		}
	}
	return base, nil
}

func mediaKindForContentType(contentType string) string {
	switch {
	case strings.HasPrefix(contentType, "image/"):
		return "image"
	case strings.HasPrefix(contentType, "video/"):
		return "video"
	case strings.HasPrefix(contentType, "audio/"):
		return "audio"
	default:
		return "document"
	}
}

func mediaContentExtension(contentType string) string {
	switch contentType {
	case "image/jpeg":
		return "jpg"
	case "image/png":
		return "png"
	case "image/webp":
		return "webp"
	case "image/gif":
		return "gif"
	case "image/avif":
		return "avif"
	case "image/svg+xml":
		return "svg"
	case "application/pdf":
		return "pdf"
	case "application/json":
		return "json"
	case "application/zip":
		return "zip"
	case "text/plain":
		return "txt"
	case "text/csv":
		return "csv"
	case "video/mp4":
		return "mp4"
	case "video/webm":
		return "webm"
	case "audio/mpeg":
		return "mp3"
	case "audio/wav":
		return "wav"
	case "audio/ogg":
		return "ogg"
	default:
		return ""
	}
}

func mediaOriginalExtension(fileName string) string {
	index := strings.LastIndexByte(fileName, '.')
	if index < 0 {
		return ""
	}
	extension := fileName[index+1:]
	if extension == "" || len(extension) > 10 {
		return ""
	}
	for index := 0; index < len(extension); index++ {
		character := extension[index]
		if !(character >= 'a' && character <= 'z' || character >= 'A' && character <= 'Z' || character >= '0' && character <= '9') {
			return ""
		}
	}
	return mediaAsciiLower(extension)
}

func mediaDisplayFileName(input string) (string, *apiError) {
	index := strings.LastIndexAny(input, "/\\")
	base := input
	if index >= 0 {
		base = input[index+1:]
	}
	base = strings.TrimSpace(base)
	if base == "" || base == "." || base == ".." || len(base) > mediaMaxFileName {
		return "", bad("the file name is empty or unsafe")
	}
	for _, character := range base {
		if unicode.IsControl(character) {
			return "", bad("the file name is empty or unsafe")
		}
	}
	return base, nil
}

func mediaKeyStem(fileName string) string {
	stem := fileName
	if index := strings.LastIndexByte(fileName, '.'); index >= 0 {
		stem = fileName[:index]
	}
	output := make([]byte, 0, len(stem))
	for _, character := range stem {
		if character >= 'a' && character <= 'z' ||
			character >= 'A' && character <= 'Z' ||
			character >= '0' && character <= '9' {
			if character >= 'A' && character <= 'Z' {
				character += 'a' - 'A'
			}
			output = append(output, byte(character))
		} else if len(output) == 0 || output[len(output)-1] != '-' {
			output = append(output, '-')
		}
		if len(output) >= mediaMaxKeyStem {
			break
		}
	}
	trimmed := strings.Trim(string(output), "-")
	if trimmed == "" {
		return "file"
	}
	return trimmed
}

func mediaNormalizeChecksum(input string) (string, *apiError) {
	value := strings.TrimSpace(input)
	if value == "" || len(value) > mediaMaxChecksum {
		return "", bad("`" + value + "` is not a 1 to 128 character hex checksum")
	}
	for index := 0; index < len(value); index++ {
		character := value[index]
		if !(character >= '0' && character <= '9' || character >= 'a' && character <= 'f' || character >= 'A' && character <= 'F') {
			return "", bad("`" + value + "` is not a 1 to 128 character hex checksum")
		}
	}
	return mediaAsciiLower(value), nil
}

func mediaFnv1a(data []byte) uint64 {
	hash := uint64(0xcbf29ce484222325)
	for _, character := range data {
		hash ^= uint64(character)
		hash *= 0x100000001b3
	}
	return hash
}

func mediaStorageKey(fileName, contentType, kind string, size uint64, checksum *string) string {
	fingerprint := fileName + "\x00" + contentType + "\x00" + strconv.FormatUint(size, 10)
	if checksum != nil {
		fingerprint += "\x00" + *checksum
	}
	digest := mediaFnv1a([]byte(fingerprint))
	extension := mediaContentExtension(contentType)
	if extension == "" {
		extension = mediaOriginalExtension(fileName)
	}
	if extension == "" {
		extension = "bin"
	}
	stem := mediaKeyStem(fileName)
	return fmt.Sprintf("media/%s/%016x-%s.%s", kind, digest, stem, extension)
}

func mediaStorageKeyNew(value string) (string, *apiError) {
	invalid := bad("`" + value + "` is not a safe relative storage key")
	if value == "" || len(value) > mediaMaxKeyBytes || strings.HasPrefix(value, "/") ||
		strings.Contains(value, "\\") || strings.HasSuffix(value, "/") || strings.Contains(value, "//") {
		return "", invalid
	}
	for _, segment := range strings.Split(value, "/") {
		if segment == "" || segment == "." || segment == ".." {
			return "", invalid
		}
		for index := 0; index < len(segment); index++ {
			character := segment[index]
			if !(character >= 'a' && character <= 'z' ||
				character >= 'A' && character <= 'Z' ||
				character >= '0' && character <= '9' ||
				character == '.' || character == '-' || character == '_') {
				return "", invalid
			}
		}
	}
	return value, nil
}

func mediaPolicyAllows(policy mediaPolicy, contentType string) bool {
	for _, allowed := range policy.allowed {
		if allowed == contentType {
			return true
		}
	}
	return false
}

func mediaBuild(policy mediaPolicy, fileName, rawContentType string, size uint64, checksum *string) (mediaMetadata, *apiError) {
	contentType, apiErr := mediaParseContentType(rawContentType)
	if apiErr != nil {
		return mediaMetadata{}, apiErr
	}
	if size == 0 {
		return mediaMetadata{}, bad("the upload is empty")
	}
	if size > policy.maxBytes {
		return mediaMetadata{}, bad(fmt.Sprintf("the upload is %d bytes; the limit is %d", size, policy.maxBytes))
	}
	if !mediaPolicyAllows(policy, contentType) {
		return mediaMetadata{}, bad("the content type `" + contentType + "` is not allowed")
	}
	kind := mediaKindForContentType(contentType)
	displayName, apiErr := mediaDisplayFileName(fileName)
	if apiErr != nil {
		return mediaMetadata{}, apiErr
	}
	key := mediaStorageKey(displayName, contentType, kind, size, checksum)
	return mediaMetadata{
		key:         key,
		fileName:    displayName,
		contentType: contentType,
		size:        size,
		kind:        kind,
		checksum:    checksum,
	}, nil
}

func mediaValidVariantName(name string) bool {
	if name == "" || len(name) > mediaMaxVariantName {
		return false
	}
	if name[0] == '-' || name[len(name)-1] == '-' || strings.Contains(name, "--") {
		return false
	}
	for index := 0; index < len(name); index++ {
		character := name[index]
		if !(character >= 'a' && character <= 'z' || character >= '0' && character <= '9' || character == '-') {
			return false
		}
	}
	return true
}

func mediaVariantNew(name string, width, height uint32, mode string) (mediaVariant, *apiError) {
	if !mediaValidVariantName(name) {
		return mediaVariant{}, bad("`" + name + "` is not a valid variant name")
	}
	if width == 0 || height == 0 || width > mediaMaxVariantEdge || height > mediaMaxVariantEdge {
		return mediaVariant{}, bad(fmt.Sprintf("the variant size %dx%d is outside 1..=%d", width, height, mediaMaxVariantEdge))
	}
	return mediaVariant{name: name, width: width, height: height, mode: mode}, nil
}

func mediaParseMode(raw string) (string, *apiError) {
	switch raw {
	case "fit", "fill", "crop":
		return raw, nil
	default:
		return "", bad("`mode` must be fit, fill or crop")
	}
}

func mediaMissingAsset(key string) *apiError {
	return &apiError{status: http.StatusNotFound, message: "asset `" + key + "` does not exist"}
}

func mediaHmacHex(input string) string {
	mac := hmac.New(sha256.New, []byte(mediaSigningSecret))
	_, _ = mac.Write([]byte(input))
	return hex.EncodeToString(mac.Sum(nil))
}

type mediaSignedPayload struct {
	Key        string  `json:"key"`
	ExpiresAt  uint64  `json:"expires_at"`
	Variant    *string `json:"variant"`
}

func mediaEncodeSignedPayload(payload mediaSignedPayload) string {
	raw, _ := json.Marshal(payload)
	return "v1." + hex.EncodeToString(raw)
}

func mediaIsLowerHex(input string) bool {
	for index := 0; index < len(input); index++ {
		character := input[index]
		if !(character >= '0' && character <= '9' || character >= 'a' && character <= 'f') {
			return false
		}
	}
	return true
}

func mediaDecodeSignedPayload(input string) (mediaSignedPayload, *apiError) {
	rest, ok := strings.CutPrefix(input, "v1.")
	if !ok {
		return mediaSignedPayload{}, bad("bad media payload: the payload must start with `v1.`")
	}
	if len(rest)%2 != 0 || !mediaIsLowerHex(rest) {
		return mediaSignedPayload{}, bad("bad media payload: invalid hex")
	}
	raw, err := hex.DecodeString(rest)
	if err != nil {
		return mediaSignedPayload{}, bad("bad media payload: invalid hex")
	}
	var fields map[string]json.RawMessage
	if err := json.Unmarshal(raw, &fields); err != nil {
		return mediaSignedPayload{}, bad("bad media payload: invalid JSON")
	}
	if _, ok := fields["key"]; !ok {
		return mediaSignedPayload{}, bad("bad media payload: missing key")
	}
	if _, ok := fields["expires_at"]; !ok {
		return mediaSignedPayload{}, bad("bad media payload: missing expires_at")
	}
	var payload mediaSignedPayload
	if err := json.Unmarshal(raw, &payload); err != nil {
		return mediaSignedPayload{}, bad("bad media payload: invalid payload")
	}
	key, apiErr := mediaStorageKeyNew(payload.Key)
	if apiErr != nil {
		return mediaSignedPayload{}, bad("bad media payload: " + apiErr.message)
	}
	payload.Key = key
	if payload.Variant != nil && !mediaValidVariantName(*payload.Variant) {
		return mediaSignedPayload{}, bad("`" + *payload.Variant + "` is not a valid variant name")
	}
	return payload, nil
}

func mediaVariantValue(variant *string) any {
	if variant == nil {
		return nil
	}
	return *variant
}

// MediaHTTP handles the /media/* host adapter routes against the fixture.
func (f *Fixture) MediaHTTP(r *http.Request, body []byte) (int, any) {
	f.mu.Lock()
	defer f.mu.Unlock()
	path := r.URL.Path
	switch path {
	case "/media/policy":
		switch r.Method {
		case http.MethodGet:
			return http.StatusOK, map[string]any{"policy": mediaPolicyPublic(f.media.policy)}
		case http.MethodPut:
			return f.mediaPolicyPut(body)
		}
	case "/media/assets":
		switch r.Method {
		case http.MethodGet:
			return f.mediaAssetsList()
		case http.MethodPost:
			return f.mediaAssetUpload(body)
		}
	case "/media/variants":
		if r.Method == http.MethodPost {
			return f.mediaVariantAdd(body)
		}
	case "/media/signed-urls":
		if r.Method == http.MethodPost {
			return f.mediaSignedURLCreate(body)
		}
	case "/media/signed-urls/verify":
		if r.Method == http.MethodPost {
			return f.mediaSignedURLVerify(body)
		}
	}
	if strings.HasPrefix(path, "/media/assets/") {
		key := strings.TrimPrefix(path, "/media/assets/")
		switch r.Method {
		case http.MethodGet:
			validKey, apiErr := mediaStorageKeyNew(key)
			if apiErr != nil {
				return apiErrorResponse(apiErr)
			}
			asset, ok := f.media.assets[validKey]
			if !ok {
				return apiErrorResponse(mediaMissingAsset(validKey))
			}
			return http.StatusOK, map[string]any{"asset": asset.public()}
		case http.MethodDelete:
			validKey, apiErr := mediaStorageKeyNew(key)
			if apiErr != nil {
				return apiErrorResponse(apiErr)
			}
			if _, ok := f.media.assets[validKey]; !ok {
				return apiErrorResponse(mediaMissingAsset(validKey))
			}
			delete(f.media.assets, validKey)
			return http.StatusOK, map[string]any{"removed": true}
		}
	}
	return http.StatusNotFound, map[string]any{"error": "not found"}
}

func (f *Fixture) mediaPolicyPut(raw []byte) (int, any) {
	object, apiErr := mediaObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := mediaCheckFields(object, "max_bytes", "allowed"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	maxBytes, apiErr := mediaRequiredUint(object, "max_bytes")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if maxBytes == 0 {
		return apiErrorResponse(bad("the upload limit must be positive"))
	}
	value, ok := object["allowed"]
	if !ok {
		return apiErrorResponse(bad("`allowed` is required"))
	}
	items, ok := value.([]any)
	if !ok {
		return apiErrorResponse(bad("`allowed` must be an array of strings"))
	}
	allowedSet := map[string]bool{}
	for _, item := range items {
		text, ok := item.(string)
		if !ok {
			return apiErrorResponse(bad("`allowed` must be an array of strings"))
		}
		normalized, parseErr := mediaParseContentType(text)
		if parseErr != nil {
			return apiErrorResponse(parseErr)
		}
		allowedSet[normalized] = true
	}
	allowed := make([]string, 0, len(allowedSet))
	for entry := range allowedSet {
		allowed = append(allowed, entry)
	}
	sort.Strings(allowed)
	f.media.policy = mediaPolicy{maxBytes: maxBytes, allowed: allowed}
	return http.StatusOK, map[string]any{"policy": mediaPolicyPublic(f.media.policy)}
}

func (f *Fixture) mediaAssetsList() (int, any) {
	keys := make([]string, 0, len(f.media.assets))
	for key := range f.media.assets {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	assets := make([]any, 0, len(keys))
	for _, key := range keys {
		assets = append(assets, f.media.assets[key].public())
	}
	return http.StatusOK, map[string]any{"assets": assets}
}

func (f *Fixture) mediaAssetUpload(raw []byte) (int, any) {
	object, apiErr := mediaObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := mediaCheckFields(object, "file_name", "content_type", "size", "data", "checksum"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	fileName, apiErr := mediaRequiredString(object, "file_name")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	contentType, apiErr := mediaRequiredString(object, "content_type")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	size, apiErr := mediaRequiredUint(object, "size")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	data, apiErr := mediaRequiredString(object, "data")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	checksumValue, apiErr := mediaOptionalString(object, "checksum")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	var checksum *string
	if checksumValue != nil {
		normalized, normalizeErr := mediaNormalizeChecksum(*checksumValue)
		if normalizeErr != nil {
			return apiErrorResponse(normalizeErr)
		}
		checksum = &normalized
	}
	metadata, buildErr := mediaBuild(f.media.policy, fileName, contentType, size, checksum)
	if buildErr != nil {
		return apiErrorResponse(buildErr)
	}
	payload := []byte(data)
	if uint64(len(payload)) != metadata.size {
		return apiErrorResponse(bad(fmt.Sprintf("the media says %d bytes; got %d", metadata.size, len(payload))))
	}
	if existing, ok := f.media.assets[metadata.key]; ok {
		if existing.metadata.equal(metadata) && bytes.Equal(existing.bytes, payload) {
			return http.StatusOK, map[string]any{"asset": existing.public()}
		}
		return apiErrorResponse(&apiError{
			status:  http.StatusConflict,
			message: "a different object already uses `" + metadata.key + "`",
		})
	}
	asset := &mediaAsset{
		metadata: metadata,
		bytes:    append([]byte(nil), payload...),
		variants: []mediaVariant{},
	}
	f.media.assets[metadata.key] = asset
	return http.StatusCreated, map[string]any{"asset": asset.public()}
}

func (f *Fixture) mediaVariantAdd(raw []byte) (int, any) {
	object, apiErr := mediaObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := mediaCheckFields(object, "key", "name", "width", "height", "mode"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	rawKey, apiErr := mediaRequiredString(object, "key")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	key, apiErr := mediaStorageKeyNew(rawKey)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	name, apiErr := mediaRequiredString(object, "name")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	width, apiErr := mediaRequiredU32(object, "width")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	height, apiErr := mediaRequiredU32(object, "height")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	rawMode, apiErr := mediaRequiredString(object, "mode")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	mode, apiErr := mediaParseMode(rawMode)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	asset, ok := f.media.assets[key]
	if !ok {
		return apiErrorResponse(mediaMissingAsset(key))
	}
	variant, variantErr := mediaVariantNew(name, width, height, mode)
	if variantErr != nil {
		return apiErrorResponse(variantErr)
	}
	if len(asset.variants) >= mediaMaxVariants {
		return apiErrorResponse(&apiError{
			status:  http.StatusConflict,
			message: fmt.Sprintf("a media record may have at most %d variants", mediaMaxVariants),
		})
	}
	for _, existing := range asset.variants {
		if existing.name == variant.name {
			return apiErrorResponse(&apiError{
				status:  http.StatusConflict,
				message: "the variant `" + variant.name + "` is already present",
			})
		}
	}
	asset.variants = append(asset.variants, variant)
	return http.StatusCreated, map[string]any{"asset": asset.public()}
}

func (f *Fixture) mediaSignedURLCreate(raw []byte) (int, any) {
	object, apiErr := mediaObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := mediaCheckFields(object, "key", "expires_at", "variant"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	rawKey, apiErr := mediaRequiredString(object, "key")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	key, apiErr := mediaStorageKeyNew(rawKey)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	expiresAt, apiErr := mediaRequiredUint(object, "expires_at")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	variant, apiErr := mediaOptionalString(object, "variant")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	asset, ok := f.media.assets[key]
	if !ok {
		return apiErrorResponse(mediaMissingAsset(key))
	}
	if variant != nil {
		if !mediaValidVariantName(*variant) {
			return apiErrorResponse(bad("`" + *variant + "` is not a valid variant name"))
		}
		declared := false
		for _, existing := range asset.variants {
			if existing.name == *variant {
				declared = true
				break
			}
		}
		if !declared {
			return apiErrorResponse(&apiError{
				status:  http.StatusNotFound,
				message: "variant `" + *variant + "` does not exist",
			})
		}
	}
	payload := mediaSignedPayload{Key: key, ExpiresAt: expiresAt, Variant: variant}
	encoded := mediaEncodeSignedPayload(payload)
	signature := mediaHmacHex(encoded)
	return http.StatusOK, map[string]any{
		"signed_url": map[string]any{
			"url":        mediaSigningBaseURL + encoded + "?signature=" + signature,
			"payload":    encoded,
			"signature":  signature,
			"key":        key,
			"expires_at": expiresAt,
			"variant":    mediaVariantValue(variant),
		},
	}
}

func (f *Fixture) mediaSignedURLVerify(raw []byte) (int, any) {
	object, apiErr := mediaObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := mediaCheckFields(object, "payload", "signature"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	payloadText, apiErr := mediaRequiredString(object, "payload")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	signature, apiErr := mediaRequiredString(object, "signature")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	payload, apiErr := mediaDecodeSignedPayload(payloadText)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	canonical := mediaEncodeSignedPayload(payload)
	expected := mediaHmacHex(canonical)
	if !hmac.Equal([]byte(expected), []byte(signature)) {
		return apiErrorResponse(bad("the media signature is invalid"))
	}
	if f.clock < 0 {
		return apiErrorResponse(internal("test clock is out of media time range"))
	}
	now := uint64(f.clock)
	if now >= payload.ExpiresAt {
		return apiErrorResponse(bad(fmt.Sprintf("the payload expired at %d; now is %d", payload.ExpiresAt, now)))
	}
	return http.StatusOK, map[string]any{
		"verified":   true,
		"key":        payload.Key,
		"expires_at": payload.ExpiresAt,
		"variant":    mediaVariantValue(payload.Variant),
	}
}
