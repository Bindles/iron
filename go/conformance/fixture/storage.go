package fixture

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
)

const (
	storageSigningSecret = "iron-storage-conformance-secret"
	storageSigningBase   = "/storage/blobs"
)

type storageBlobMeta struct {
	filename    string
	contentType string
	byteSize    uint64
	checksum    string
}

type storageState struct {
	root  string
	blobs map[string]storageBlobMeta
}

func (s *storageState) reset() error {
	if s.root != "" {
		if err := os.RemoveAll(s.root); err != nil && !os.IsNotExist(err) {
			return fmt.Errorf("could not clear storage dir: %v", err)
		}
	}
	root, err := os.MkdirTemp("", "iron-conformance-storage-go-")
	if err != nil {
		return fmt.Errorf("could not create storage temp dir: %v", err)
	}
	s.root = root
	s.blobs = map[string]storageBlobMeta{}
	return nil
}

func (s *storageState) path(key string) string {
	return filepath.Join(s.root, filepath.FromSlash(key))
}

func storageValidateKey(key string) *apiError {
	if key == "" || strings.ContainsRune(key, 0) {
		return bad("invalid ActiveStorage key `" + key + "`")
	}
	for _, segment := range strings.Split(key, "/") {
		if segment == "" || segment == "." || segment == ".." || strings.ContainsAny(segment, "\\:") {
			return bad("invalid ActiveStorage key `" + key + "`")
		}
	}
	return nil
}

func storageNotFound(key string) *apiError {
	return &apiError{
		status:  http.StatusNotFound,
		message: "ActiveStorage::FileNotFoundError: no blob is stored under `" + key + "`",
	}
}

func storageChecksum(data []byte) string {
	return fmt.Sprintf("%016x", mediaFnv1a(data))
}

func storageFilename(key string) string {
	if index := strings.LastIndexByte(key, '/'); index >= 0 {
		return key[index+1:]
	}
	return key
}

func storageSigningPayload(key string, expiresAt uint64, method string) string {
	return key + "\n" + strconv.FormatUint(expiresAt, 10) + "\n" + strings.ToUpper(method)
}

func storageHmacHex(payload string) string {
	mac := hmac.New(sha256.New, []byte(storageSigningSecret))
	_, _ = mac.Write([]byte(payload))
	return hex.EncodeToString(mac.Sum(nil))
}

func storageEncodeSegment(segment string) string {
	const hexDigits = "0123456789ABCDEF"
	var encoded strings.Builder
	for index := 0; index < len(segment); index++ {
		character := segment[index]
		if character >= 'a' && character <= 'z' ||
			character >= 'A' && character <= 'Z' ||
			character >= '0' && character <= '9' ||
			character == '-' || character == '_' || character == '.' || character == '~' {
			encoded.WriteByte(character)
			continue
		}
		encoded.WriteByte('%')
		encoded.WriteByte(hexDigits[character>>4])
		encoded.WriteByte(hexDigits[character&0x0f])
	}
	return encoded.String()
}

func storageEncodePath(key string) string {
	segments := strings.Split(key, "/")
	for index := range segments {
		segments[index] = storageEncodeSegment(segments[index])
	}
	return strings.Join(segments, "/")
}

func (f *Fixture) storageSignedURLCreate(raw []byte) (int, any) {
	object, apiErr := mediaObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := mediaCheckFields(object, "key", "expires_at"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	key, apiErr := mediaRequiredString(object, "key")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	expiresAt, apiErr := mediaRequiredUint(object, "expires_at")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := storageValidateKey(key); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	signature := storageHmacHex(storageSigningPayload(key, expiresAt, http.MethodGet))
	url := storageSigningBase + "/" + storageEncodePath(key) +
		"?expires=" + strconv.FormatUint(expiresAt, 10) + "&signature=" + signature
	return http.StatusOK, map[string]any{
		"signed_url": map[string]any{
			"url":        url,
			"key":        key,
			"method":     http.MethodGet,
			"expires_at": expiresAt,
			"signature":  signature,
		},
	}
}

func (f *Fixture) storageSignedURLVerify(raw []byte) (int, any) {
	object, apiErr := mediaObject(raw)
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	if apiErr := mediaCheckFields(object, "key", "expires_at", "signature", "method"); apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	key, apiErr := mediaRequiredString(object, "key")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	expiresAt, apiErr := mediaRequiredUint(object, "expires_at")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	signature, apiErr := mediaRequiredString(object, "signature")
	if apiErr != nil {
		return apiErrorResponse(apiErr)
	}
	method := http.MethodGet
	if value, ok := object["method"]; ok {
		text, ok := value.(string)
		if !ok {
			return apiErrorResponse(bad("`method` must be a string"))
		}
		method = text
	}
	if f.clock < 0 {
		return apiErrorResponse(internal("test clock is out of storage time range"))
	}
	now := uint64(f.clock)
	if key == "" {
		return apiErrorResponse(bad("the signed request is missing `key`"))
	}
	if apiErr := storageValidateKey(key); apiErr != nil {
		return apiErrorResponse(bad("the signed request's `key` is malformed"))
	}
	if method == "" {
		return apiErrorResponse(bad("the signed request is missing `method`"))
	}
	if signature == "" {
		return apiErrorResponse(bad("the signed request is missing `signature`"))
	}
	requestedMethod := strings.ToUpper(method)
	if requestedMethod != http.MethodGet {
		return apiErrorResponse(&apiError{
			status:  http.StatusForbidden,
			message: "the signed request is for GET, not " + requestedMethod,
		})
	}
	if now > expiresAt {
		return apiErrorResponse(&apiError{
			status: http.StatusForbidden,
			message: fmt.Sprintf(
				"the signed request expired at %d (now %d)",
				expiresAt, now,
			),
		})
	}
	expected := storageHmacHex(storageSigningPayload(key, expiresAt, http.MethodGet))
	if !hmac.Equal([]byte(expected), []byte(signature)) {
		return apiErrorResponse(&apiError{
			status:  http.StatusForbidden,
			message: "the signed request's signature does not match",
		})
	}
	return http.StatusOK, map[string]any{
		"verified":   true,
		"key":        key,
		"method":     requestedMethod,
		"expires_at": expiresAt,
	}
}

// StorageHTTP handles the /storage/* local disk storage adapter routes.
func (f *Fixture) StorageHTTP(w http.ResponseWriter, r *http.Request, body []byte) {
	f.mu.Lock()
	defer f.mu.Unlock()
	path := r.URL.Path
	switch {
	case path == "/storage/info" && r.Method == http.MethodGet:
		writeJSON(w, http.StatusOK, map[string]any{"adapter": "disk"})
		return
	case path == "/storage/signed-urls" && r.Method == http.MethodPost:
		status, payload := f.storageSignedURLCreate(body)
		writeJSON(w, status, payload)
		return
	case path == "/storage/signed-urls/verify" && r.Method == http.MethodPost:
		status, payload := f.storageSignedURLVerify(body)
		writeJSON(w, status, payload)
		return
	case strings.HasPrefix(path, "/storage/blobs/"):
		key := strings.TrimPrefix(path, "/storage/blobs/")
		switch r.Method {
		case http.MethodPut:
			if apiErr := storageValidateKey(key); apiErr != nil {
				writeJSON(w, apiErr.status, map[string]any{"error": apiErr.message})
				return
			}
			contentType := r.Header.Get("Content-Type")
			if contentType == "" {
				contentType = "application/octet-stream"
			}
			storedPath := f.storage.path(key)
			if err := os.MkdirAll(filepath.Dir(storedPath), 0o755); err != nil {
				writeJSON(w, http.StatusInternalServerError, map[string]any{"error": err.Error()})
				return
			}
			if err := os.WriteFile(storedPath, body, 0o644); err != nil {
				writeJSON(w, http.StatusInternalServerError, map[string]any{"error": err.Error()})
				return
			}
			meta := storageBlobMeta{
				filename:    storageFilename(key),
				contentType: contentType,
				byteSize:    uint64(len(body)),
				checksum:    storageChecksum(body),
			}
			f.storage.blobs[key] = meta
			writeJSON(w, http.StatusOK, map[string]any{
				"adapter": "disk",
				"blob": map[string]any{
					"key":          key,
					"filename":     meta.filename,
					"content_type": meta.contentType,
					"byte_size":    meta.byteSize,
					"checksum":     meta.checksum,
				},
			})
			return
		case http.MethodGet:
			if apiErr := storageValidateKey(key); apiErr != nil {
				writeJSON(w, apiErr.status, map[string]any{"error": apiErr.message})
				return
			}
			meta, ok := f.storage.blobs[key]
			if !ok {
				missing := storageNotFound(key)
				writeJSON(w, missing.status, map[string]any{"error": missing.message})
				return
			}
			data, err := os.ReadFile(f.storage.path(key))
			if err != nil {
				missing := storageNotFound(key)
				writeJSON(w, missing.status, map[string]any{"error": missing.message})
				return
			}
			w.Header().Set("Content-Type", meta.contentType)
			w.WriteHeader(http.StatusOK)
			_, _ = w.Write(data)
			return
		case http.MethodDelete:
			if apiErr := storageValidateKey(key); apiErr != nil {
				writeJSON(w, apiErr.status, map[string]any{"error": apiErr.message})
				return
			}
			if _, ok := f.storage.blobs[key]; !ok {
				missing := storageNotFound(key)
				writeJSON(w, missing.status, map[string]any{"error": missing.message})
				return
			}
			if err := os.Remove(f.storage.path(key)); err != nil {
				if os.IsNotExist(err) {
					missing := storageNotFound(key)
					writeJSON(w, missing.status, map[string]any{"error": missing.message})
				} else {
					writeJSON(w, http.StatusInternalServerError, map[string]any{"error": err.Error()})
				}
				return
			}
			delete(f.storage.blobs, key)
			writeJSON(w, http.StatusOK, map[string]any{"removed": true, "key": key})
			return
		}
	}
	writeJSON(w, http.StatusNotFound, map[string]any{"error": "not found"})
}
