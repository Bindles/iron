package auth

import (
	"context"
	"crypto/rand"
	"crypto/subtle"
	"encoding/base64"
	"errors"
	"fmt"
	"net/http"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/crypto/argon2"
)

const (
	sessionUserID        = "auth.user_id"
	sessionVersion       = "auth.session_version"
	sessionSignedIn      = "auth.signed_in_at"
	sessionOAuthState    = "auth.oauth_state"
	sessionOAuthVerifier = "auth.oauth_verifier"
)

// Auth is the authentication service. It is safe for concurrent use.
type Auth struct {
	cfg    Config
	store  Store
	mailer Mailer
	sess   *SessionStore
	now    func() time.Time

	mu       sync.Mutex
	throttle map[string]attempt

	// passwordSlots bounds the memory and CPU used by concurrent Argon2
	// hashes. Every request-path hash or verify holds one slot.
	passwordSlots chan struct{}

	dummyHash string
	google    GoogleExchanger
}

type attempt struct {
	started time.Time
	count   int
}

// SignIn is the result of a successful password or OAuth sign-in. The remember
// token is returned exactly once; only its digest is stored.
type SignIn struct {
	User          PublicUser `json:"user"`
	RememberToken string     `json:"remember_token,omitempty"`
}

// Resumed is the result of a successful remember-token resume. The presented
// token is consumed before this is returned, and RememberToken is the only
// replacement raw token; only its digest is stored.
type Resumed struct {
	User          PublicUser `json:"user"`
	RememberToken string     `json:"remember_token,omitempty"`
}

// New validates cfg, supplies the safe defaults and returns a service.
func New(cfg Config) (*Auth, error) {
	def := DefaultConfig()
	if cfg.AppName == "" {
		cfg.AppName = def.AppName
	}
	if cfg.BaseURL == "" {
		cfg.BaseURL = def.BaseURL
	}
	cfg.BaseURL = strings.TrimRight(cfg.BaseURL, "/")
	var err error
	if cfg, err = resolveScopeFields(cfg); err != nil {
		return nil, err
	}
	if !strings.HasPrefix(cfg.PathPrefix, "/") || strings.HasSuffix(cfg.PathPrefix, "/") || cfg.PathPrefix == "/" {
		return nil, errors.New("auth: PathPrefix must start with / and must not end with /")
	}
	if cfg.ResetWithin <= 0 {
		cfg.ResetWithin = def.ResetWithin
	}
	if cfg.ConfirmationWithin <= 0 {
		cfg.ConfirmationWithin = def.ConfirmationWithin
	}
	if cfg.UnlockIn <= 0 {
		cfg.UnlockIn = def.UnlockIn
	}
	if cfg.MagicWithin <= 0 {
		cfg.MagicWithin = def.MagicWithin
	}
	if cfg.RememberFor <= 0 {
		cfg.RememberFor = def.RememberFor
	}
	if cfg.Timeout <= 0 {
		cfg.Timeout = def.Timeout
	}
	if cfg.MaxAttempts <= 0 {
		cfg.MaxAttempts = def.MaxAttempts
	}
	if cfg.MinPasswordLength <= 0 {
		cfg.MinPasswordLength = def.MinPasswordLength
	}
	if cfg.MaxPasswordLength <= 0 {
		cfg.MaxPasswordLength = def.MaxPasswordLength
	}
	if cfg.MaxPasswordLength < cfg.MinPasswordLength {
		return nil, errors.New("auth: password length range is inverted")
	}
	if cfg.ThrottleAttempts <= 0 {
		cfg.ThrottleAttempts = def.ThrottleAttempts
	}
	if cfg.ThrottleWindow <= 0 {
		cfg.ThrottleWindow = def.ThrottleWindow
	}
	if cfg.AfterSignInPath == "" {
		cfg.AfterSignInPath = def.AfterSignInPath
	}
	if cfg.AfterSignOutPath == "" {
		cfg.AfterSignOutPath = cfg.PathPrefix + "/login"
	}
	if cfg.Store == nil {
		cfg.Store = NewMemoryStore()
	}
	if cfg.Mailer == nil {
		cfg.Mailer = noopMailer{}
	}
	if cfg.Sessions == nil {
		cfg.Sessions = NewSessionStore(defaultSessionCookieName(cfg.Scope), cfg.Timeout)
	}
	// SecureCookies upgrades the shared session cookie as well as the separate
	// remember cookie. MaxAge belongs to the store the caller supplied, so an
	// application cookie policy is not overwritten here.
	if cfg.SecureCookies {
		cfg.Sessions.Secure = true
	}
	if cfg.Now == nil {
		cfg.Now = time.Now
	}
	if cfg.Google != nil {
		if cfg.Google.ClientID == "" || cfg.Google.ClientSecret == "" {
			return nil, errors.New("auth: Google.ClientID and Google.ClientSecret are required when Google is enabled")
		}
		if cfg.Google.RedirectURL == "" {
			cfg.Google.RedirectURL = cfg.BaseURL + cfg.PathPrefix + "/oauth/google/callback"
		}
	}
	slots := runtime.GOMAXPROCS(0)
	if slots < 1 {
		slots = 1
	}
	if slots > 8 {
		slots = 8
	}
	a := &Auth{
		cfg: cfg, store: cfg.Store, mailer: cfg.Mailer, sess: cfg.Sessions, now: cfg.Now,
		throttle: map[string]attempt{}, passwordSlots: make(chan struct{}, slots),
	}
	dummy, err := hashPassword("not-a-real-password")
	if err != nil {
		return nil, err
	}
	a.dummyHash = dummy
	if cfg.Google != nil {
		a.google = newHTTPGoogle(*cfg.Google)
	}
	return a, nil
}

// Config returns the effective configuration.
func (a *Auth) Config() Config { return a.cfg }

// Sessions returns the shared session store.
func (a *Auth) Sessions() *SessionStore { return a.sess }

func (a *Auth) mailLink(path, token string) string {
	return a.cfg.BaseURL + a.cfg.PathPrefix + path + "?token=" + urlEncode(token)
}

func (a *Auth) send(ctx context.Context, user *User, purpose, subject, body string) {
	_ = a.mailer.Deliver(ctx, Email{To: user.Email, Subject: subject, Body: body, Purpose: purpose})
}

func (a *Auth) issueToken(ctx context.Context, userID int64, purpose string, ttl time.Duration) (string, error) {
	raw, err := randomToken()
	if err != nil {
		return "", internalError(err)
	}
	if err := a.store.DeleteTokens(ctx, userID, purpose); err != nil {
		return "", internalError(err)
	}
	t := &Token{UserID: userID, Purpose: purpose, Digest: digestToken(raw), ExpiresAt: a.now().Add(ttl)}
	if err := a.store.CreateToken(ctx, t); err != nil {
		return "", internalError(err)
	}
	return raw, nil
}

func (a *Auth) sendLink(ctx context.Context, user *User, purpose string, ttl time.Duration, mailPurpose, subject, lead, path string) error {
	raw, err := a.issueToken(ctx, user.ID, purpose, ttl)
	if err != nil {
		return err
	}
	a.send(ctx, user, mailPurpose, subject, fmt.Sprintf("%s %s: %s", lead, a.cfg.AppName, a.mailLink(path, raw)))
	return nil
}

func (a *Auth) consumeUser(ctx context.Context, raw, purpose string) (*User, error) {
	if raw == "" {
		return nil, invalidToken()
	}
	token, err := a.store.ConsumeToken(ctx, digestToken(raw), purpose)
	if errors.Is(err, ErrNotFound) {
		return nil, invalidToken()
	}
	if err != nil {
		return nil, internalError(err)
	}
	if !token.ExpiresAt.After(a.now()) {
		return nil, invalidToken()
	}
	user, err := a.store.UserByID(ctx, token.UserID)
	if errors.Is(err, ErrNotFound) {
		return nil, invalidToken()
	}
	if err != nil {
		return nil, internalError(err)
	}
	return user, nil
}

// consumeRememberUser atomically consumes a remember token and returns its
// user. Expired tokens are consumed and ignored; unknown tokens return nil.
func (a *Auth) consumeRememberUser(ctx context.Context, raw string) (*User, error) {
	if raw == "" {
		return nil, nil
	}
	token, err := a.store.ConsumeToken(ctx, digestToken(raw), PurposeRemember)
	if errors.Is(err, ErrNotFound) {
		return nil, nil
	}
	if err != nil {
		return nil, internalError(err)
	}
	if !token.ExpiresAt.After(a.now()) {
		return nil, nil
	}
	user, err := a.store.UserByID(ctx, token.UserID)
	if errors.Is(err, ErrNotFound) {
		return nil, nil
	}
	if err != nil {
		return nil, internalError(err)
	}
	return user, nil
}

func (a *Auth) locked(user *User) bool {
	if user.LockedAt.IsZero() {
		return false
	}
	return a.now().Before(user.LockedAt.Add(a.cfg.UnlockIn))
}

func (a *Auth) grace(user *User) bool {
	if a.cfg.AllowUnconfirmedAccessFor <= 0 {
		return false
	}
	return a.now().Before(user.CreatedAt.Add(a.cfg.AllowUnconfirmedAccessFor))
}

func (a *Auth) blocked(user *User) bool {
	if a.locked(user) {
		return true
	}
	return a.cfg.Confirmable && user.ConfirmedAt.IsZero() && !a.grace(user)
}

// Register creates a confirmed account unless Confirmable is on.
func (a *Auth) Register(ctx context.Context, email, password, confirmation string) (PublicUser, error) {
	email = NormalizeEmail(email)
	if !ValidEmail(email) {
		return PublicUser{}, fieldError("email", "is invalid")
	}
	if err := a.validatePassword(password, confirmation); err != nil {
		return PublicUser{}, err
	}
	if _, err := a.store.UserByEmail(ctx, email); err == nil {
		return PublicUser{}, fieldError("email", "has already been taken")
	} else if !errors.Is(err, ErrNotFound) {
		return PublicUser{}, internalError(err)
	}
	release := a.passwordSlot()
	hash, err := hashPassword(password)
	release()
	if err != nil {
		return PublicUser{}, internalError(err)
	}
	u := &User{Email: email, PasswordHash: hash}
	if !a.cfg.Confirmable {
		u.ConfirmedAt = a.now()
	}
	if err := a.store.CreateUser(ctx, u); errors.Is(err, ErrConflict) {
		return PublicUser{}, fieldError("email", "has already been taken")
	} else if err != nil {
		return PublicUser{}, internalError(err)
	}
	if a.cfg.Confirmable {
		if err := a.sendConfirmation(ctx, u); err != nil {
			return PublicUser{}, err
		}
	}
	return u.public(), nil
}

// passwordSlot takes one bounded Argon2 slot. The returned function releases
// it; call it as soon as the hash or verify returns, not at the end of a
// request that also waits on a database.
func (a *Auth) passwordSlot() func() {
	a.passwordSlots <- struct{}{}
	return func() { <-a.passwordSlots }
}

func (a *Auth) validatePassword(password, confirmation string) error {
	if len([]rune(password)) < a.cfg.MinPasswordLength {
		return fieldError("password", fmt.Sprintf("is too short (minimum is %d characters)", a.cfg.MinPasswordLength))
	}
	if len([]rune(password)) > a.cfg.MaxPasswordLength {
		return fieldError("password", fmt.Sprintf("is too long (maximum is %d characters)", a.cfg.MaxPasswordLength))
	}
	if password != confirmation {
		return fieldError("password_confirmation", "doesn't match Password")
	}
	return nil
}

// SignIn verifies a password, regenerates the session and optionally issues a
// remember token. Credential failures are deliberately indistinguishable.
func (a *Auth) SignIn(ctx context.Context, email, password string, remember bool, ip string, sess *Session) (*SignIn, error) {
	email = NormalizeEmail(email)
	ip = strings.TrimSpace(ip)
	if !a.allowAttempt("login:" + email) {
		return nil, throttled()
	}
	// A spray spends the address budget once per failing address, not once per
	// email, so eight addresses from one host are one bucket. A shared office
	// IP keeps a budget four times the account one. An empty address (a direct
	// caller with no request) has no bucket to charge.
	if ip != "" && !a.allowAttemptN("ip:"+ip, a.ipAttempts()) {
		return nil, throttled()
	}
	u, err := a.store.UserByEmail(ctx, email)
	if errors.Is(err, ErrNotFound) {
		release := a.passwordSlot()
		verifyPassword(password, a.dummyHash)
		release()
		return nil, invalidCredentials()
	}
	if err != nil {
		return nil, internalError(err)
	}
	if a.locked(u) {
		return nil, lockedError()
	}
	if !u.LockedAt.IsZero() {
		u.LockedAt = time.Time{}
		u.FailedAttempts = 0
	}
	release := a.passwordSlot()
	verified := verifyPassword(password, u.PasswordHash)
	release()
	if !verified {
		if err := a.recordFailure(ctx, u); err != nil {
			return nil, err
		}
		return nil, invalidCredentials()
	}
	if a.cfg.Confirmable && u.ConfirmedAt.IsZero() && !a.grace(u) {
		return nil, unconfirmedError()
	}
	a.clearThrottle("login:" + email)
	return a.completeSignIn(ctx, u, remember, ip, sess)
}

func (a *Auth) recordFailure(ctx context.Context, u *User) error {
	u.FailedAttempts++
	if u.FailedAttempts >= a.cfg.MaxAttempts {
		u.LockedAt = a.now()
		u.SessionVersion++
	}
	if err := a.store.UpdateUserFields(ctx, u.ID, map[string]any{
		"failed_attempts": u.FailedAttempts,
		"locked_at":       u.LockedAt,
		"session_version": u.SessionVersion,
	}); err != nil {
		return internalError(err)
	}
	if !u.LockedAt.IsZero() {
		if err := a.store.DeleteTokens(ctx, u.ID, PurposeRemember); err != nil {
			return internalError(err)
		}
		// Mail delivery is best-effort: a mail outage must not turn a wrong
		// password into a distinguishable server error.
		_ = a.sendLink(ctx, u, PurposeUnlock, a.cfg.UnlockIn, PurposeUnlock, "Unlock your account", "Use this link to unlock your account for", "/unlock")
	}
	return nil
}

func (a *Auth) completeSignIn(ctx context.Context, u *User, remember bool, ip string, sess *Session) (*SignIn, error) {
	if err := a.ensureCurrentCredentials(ctx, u); err != nil {
		return nil, err
	}
	u.FailedAttempts = 0
	u.LockedAt = time.Time{}
	u.LastSignInAt = u.CurrentSignInAt
	u.LastSignInIP = u.CurrentSignInIP
	u.CurrentSignInAt = a.now()
	u.CurrentSignInIP = ip
	u.SignInCount++
	if err := a.store.UpdateUserFields(ctx, u.ID, map[string]any{
		"failed_attempts":    u.FailedAttempts,
		"locked_at":          u.LockedAt,
		"sign_in_count":      u.SignInCount,
		"current_sign_in_at": u.CurrentSignInAt,
		"last_sign_in_at":    u.LastSignInAt,
		"current_sign_in_ip": u.CurrentSignInIP,
		"last_sign_in_ip":    u.LastSignInIP,
	}); err != nil {
		return nil, internalError(err)
	}
	// Issue the remember token before the session starts. A token-store
	// failure must not leave an authenticated session behind for `finish` to
	// commit on an error response.
	rememberToken := ""
	if remember {
		raw, err := a.issueToken(ctx, u.ID, PurposeRemember, a.cfg.RememberFor)
		if err != nil {
			return nil, err
		}
		rememberToken = raw
	}
	if err := a.startSession(u, sess); err != nil {
		return nil, internalError(err)
	}
	return &SignIn{User: u.public(), RememberToken: rememberToken}, nil
}

// ensureCurrentCredentials refuses to overwrite a password reset or other
// credential change that landed while this request was in flight.
func (a *Auth) ensureCurrentCredentials(ctx context.Context, u *User) error {
	if u.ID == 0 {
		return nil
	}
	fresh, err := a.store.UserByID(ctx, u.ID)
	if errors.Is(err, ErrNotFound) {
		return &Error{Status: http.StatusUnauthorized, Message: "That account is no longer available."}
	}
	if err != nil {
		return internalError(err)
	}
	if fresh.PasswordHash != u.PasswordHash || fresh.SessionVersion != u.SessionVersion {
		return &Error{Status: http.StatusConflict, Message: "The account changed while you were signing in. Try again."}
	}
	return nil
}

// startSession signs the acting scope in. The envelope is snapshotted before
// the session rotates, only the acting scope's entry is replaced, and every
// other scope keeps its entry and CSRF token.
func (a *Auth) startSession(u *User, sess *Session) error {
	if sess == nil {
		return errors.New("auth: nil session")
	}
	snapshot := readScopeEnvelope(sess)
	sess.Regenerate()
	version := u.SessionVersion
	if version < 0 {
		version = 0
	}
	csrf := sess.CSRF()
	if csrf == "" {
		csrf = newID()
	}
	snapshot.Scopes[a.cfg.Scope] = ScopeSession{
		UserID:         strconv.FormatInt(u.ID, 10),
		SessionVersion: uint64(version),
		CSRF:           csrf,
		StartedAt:      a.now().Unix(),
	}
	return writeScopeEnvelope(sess, snapshot)
}

// CurrentUser returns the acting scope's user, or nil, nil for an anonymous,
// expired, stale or malformed session.
func (a *Auth) CurrentUser(ctx context.Context, sess *Session) (*PublicUser, error) {
	entry, ok := a.scopeEntry(sess)
	if !ok {
		return nil, nil
	}
	id, err := strconv.ParseInt(entry.UserID, 10, 64)
	if err != nil || id <= 0 {
		return nil, nil
	}
	u, err := a.store.UserByID(ctx, id)
	if errors.Is(err, ErrNotFound) {
		return nil, nil
	}
	if err != nil {
		return nil, internalError(err)
	}
	if u.SessionVersion < 0 || uint64(u.SessionVersion) != entry.SessionVersion {
		return nil, nil
	}
	if a.blocked(u) {
		return nil, nil
	}
	if a.cfg.Timeout > 0 && a.now().Sub(time.Unix(entry.StartedAt, 0)) >= a.cfg.Timeout {
		return nil, nil
	}
	p := u.public()
	return &p, nil
}

// ClearStale removes the legacy flat authentication keys and rotates a
// session whose user is no longer valid, so a stale authenticated cookie is
// not retained. An auth.v2 envelope is cleared by the acting Auth service,
// which knows its scope.
func ClearStale(sess *Session) {
	if sess == nil || sess.Get(sessionUserID) == "" {
		return
	}
	sess.Remove(sessionUserID)
	sess.Remove(sessionVersion)
	sess.Remove(sessionSignedIn)
	sess.Remove(legacyCSRFKey)
	sess.Regenerate()
}

// Resume consumes a remember token, rotates it to a single replacement token,
// and starts a normal session. The presented token can no longer resume. A
// missing, expired, unknown or blocked account returns nil, nil.
func (a *Auth) Resume(ctx context.Context, raw string, sess *Session) (*Resumed, error) {
	u, err := a.consumeRememberUser(ctx, raw)
	if err != nil || u == nil {
		return nil, err
	}
	if a.blocked(u) {
		return nil, nil
	}
	// Issue the replacement before mutating the session, as sign-in does, so a
	// token-store failure never leaves an authenticated session behind.
	renewed, err := a.issueToken(ctx, u.ID, PurposeRemember, a.cfg.RememberFor)
	if err != nil {
		return nil, err
	}
	if err := a.startSession(u, sess); err != nil {
		_ = a.store.DeleteToken(ctx, digestToken(renewed))
		return nil, err
	}
	return &Resumed{User: u.public(), RememberToken: renewed}, nil
}

// RevokeRemember deletes a remember token supplied by the browser. It is
// exported so a handler can dispose of a stale cookie before replacing it with
// a new sign-in. Unknown or already-used tokens are ignored.
func (a *Auth) RevokeRemember(ctx context.Context, raw string) error {
	if raw == "" {
		return nil
	}
	_, err := a.store.ConsumeToken(ctx, digestToken(raw), PurposeRemember)
	if errors.Is(err, ErrNotFound) {
		return nil
	}
	if err != nil {
		return internalError(err)
	}
	return nil
}

// SignOut removes only the acting scope's session entry and revokes remember
// tokens for that account in this scope. Other scopes in the same session
// stay signed in.
func (a *Auth) SignOut(ctx context.Context, user *PublicUser, sess *Session) error {
	id := int64(0)
	if user != nil {
		id = user.ID
	} else if entry, ok := a.scopeEntry(sess); ok {
		if parsed, err := strconv.ParseInt(entry.UserID, 10, 64); err == nil {
			id = parsed
		}
	}
	if id != 0 {
		if err := a.store.DeleteTokens(ctx, id, PurposeRemember); err != nil {
			return internalError(err)
		}
	}
	if err := a.clearScope(sess); err != nil {
		return internalError(err)
	}
	return nil
}

// RequestPasswordReset emails a single-use reset link when the address has an
// account. It answers the same way for an unknown address.
func (a *Auth) RequestPasswordReset(ctx context.Context, email string) error {
	email = NormalizeEmail(email)
	if !a.allowAttempt("reset:" + email) {
		return nil
	}
	u, err := a.store.UserByEmail(ctx, email)
	if errors.Is(err, ErrNotFound) {
		return nil
	}
	if err != nil {
		return internalError(err)
	}
	return a.sendLink(ctx, u, PurposeReset, a.cfg.ResetWithin, PurposeReset, "Reset your password", "Use this link to choose a new password for", "/password/reset")
}

// ResetPassword consumes a reset token, changes the password, revokes every
// older session and remember token, and optionally starts a new session.
func (a *Auth) ResetPassword(ctx context.Context, raw, password, confirmation string, sess *Session) (PublicUser, error) {
	if err := a.validatePassword(password, confirmation); err != nil {
		return PublicUser{}, err
	}
	u, err := a.consumeUser(ctx, raw, PurposeReset)
	if err != nil {
		return PublicUser{}, err
	}
	// Fail closed: a reset must not report success while an old remember
	// cookie can still authenticate. Delete those tokens before the password
	// changes, so a failed delete leaves the old password in place.
	if err := a.store.DeleteTokens(ctx, u.ID, PurposeRemember); err != nil {
		return PublicUser{}, internalError(err)
	}
	release := a.passwordSlot()
	hash, err := hashPassword(password)
	release()
	if err != nil {
		return PublicUser{}, internalError(err)
	}
	u.PasswordHash = hash
	u.SessionVersion++
	u.FailedAttempts = 0
	u.LockedAt = time.Time{}
	if err := a.store.UpdateUserFields(ctx, u.ID, map[string]any{
		"password_hash":   u.PasswordHash,
		"session_version": u.SessionVersion,
		"failed_attempts": u.FailedAttempts,
		"locked_at":       u.LockedAt,
	}); err != nil {
		return PublicUser{}, internalError(err)
	}
	if sess != nil {
		if a.cfg.SignInAfterReset {
			if err := a.startSession(u, sess); err != nil {
				return PublicUser{}, internalError(err)
			}
		} else {
			if err := a.clearScope(sess); err != nil {
				return PublicUser{}, internalError(err)
			}
			sess.Regenerate()
		}
	}
	return u.public(), nil
}

func (a *Auth) sendConfirmation(ctx context.Context, u *User) error {
	return a.sendLink(ctx, u, PurposeConfirmation, a.cfg.ConfirmationWithin, PurposeConfirmation, "Confirm your email", "Confirm your email with this link for", "/confirmation")
}

// Confirm consumes a confirmation token and marks the address confirmed.
func (a *Auth) Confirm(ctx context.Context, raw string) (PublicUser, error) {
	u, err := a.consumeUser(ctx, raw, PurposeConfirmation)
	if err != nil {
		return PublicUser{}, err
	}
	u.ConfirmedAt = a.now()
	if err := a.store.UpdateUserFields(ctx, u.ID, map[string]any{"confirmed_at": u.ConfirmedAt}); err != nil {
		return PublicUser{}, internalError(err)
	}
	return u.public(), nil
}

// ResendConfirmation sends another confirmation link to an unconfirmed
// account. A confirmed or unknown address is a silent no-op.
func (a *Auth) ResendConfirmation(ctx context.Context, email string) error {
	email = NormalizeEmail(email)
	if !a.allowAttempt("confirmation:" + email) {
		return nil
	}
	u, err := a.store.UserByEmail(ctx, email)
	if errors.Is(err, ErrNotFound) {
		return nil
	}
	if err != nil {
		return internalError(err)
	}
	if !u.ConfirmedAt.IsZero() {
		return nil
	}
	return a.sendConfirmation(ctx, u)
}

// RequestUnlock emails an unlock link for a locked account. An unknown or
// unlocked address is a silent no-op.
func (a *Auth) RequestUnlock(ctx context.Context, email string) error {
	email = NormalizeEmail(email)
	if !a.allowAttempt("unlock:" + email) {
		return nil
	}
	u, err := a.store.UserByEmail(ctx, email)
	if errors.Is(err, ErrNotFound) {
		return nil
	}
	if err != nil {
		return internalError(err)
	}
	if !a.locked(u) {
		return nil
	}
	return a.sendLink(ctx, u, PurposeUnlock, a.cfg.UnlockIn, PurposeUnlock, "Unlock your account", "Use this link to unlock your account for", "/unlock")
}

// Unlock consumes an unlock token and clears the lockout counters.
func (a *Auth) Unlock(ctx context.Context, raw string) (PublicUser, error) {
	u, err := a.consumeUser(ctx, raw, PurposeUnlock)
	if err != nil {
		return PublicUser{}, err
	}
	u.FailedAttempts = 0
	u.LockedAt = time.Time{}
	if err := a.store.UpdateUserFields(ctx, u.ID, map[string]any{
		"failed_attempts": u.FailedAttempts,
		"locked_at":       u.LockedAt,
	}); err != nil {
		return PublicUser{}, internalError(err)
	}
	// Unlocking restores sign-in: clear the per-account login throttle so the
	// next correct password is not blocked by the failed attempts that caused
	// the lockout.
	a.clearThrottle("login:" + u.Email)
	return u.public(), nil
}

// RequestMagicLink emails a single-use passwordless sign-in link.
func (a *Auth) RequestMagicLink(ctx context.Context, email string) error {
	email = NormalizeEmail(email)
	if !a.allowAttempt("magic:" + email) {
		return nil
	}
	u, err := a.store.UserByEmail(ctx, email)
	if errors.Is(err, ErrNotFound) {
		return nil
	}
	if err != nil {
		return internalError(err)
	}
	if a.cfg.Confirmable && u.ConfirmedAt.IsZero() && !a.grace(u) {
		return nil
	}
	return a.sendLink(ctx, u, PurposeMagic, a.cfg.MagicWithin, PurposeMagic, "Sign in to your account", "Use this link to sign in to", "/magic")
}

// MagicSignIn consumes a magic-link token and starts a session.
func (a *Auth) MagicSignIn(ctx context.Context, raw string, sess *Session) (*SignIn, error) {
	u, err := a.consumeUser(ctx, raw, PurposeMagic)
	if err != nil {
		return nil, err
	}
	if a.locked(u) {
		return nil, lockedError()
	}
	if a.cfg.Confirmable && u.ConfirmedAt.IsZero() && !a.grace(u) {
		return nil, unconfirmedError()
	}
	return a.completeSignIn(ctx, u, false, "", sess)
}

func (a *Auth) allowAttempt(key string) bool {
	return a.allowAttemptN(key, a.cfg.ThrottleAttempts)
}

// ipAttempts is the per-address budget: four times the per-account budget. A
// shared address therefore tolerates several accounts, while a spray across
// many addresses is still stopped.
func (a *Auth) ipAttempts() int { return 4 * a.cfg.ThrottleAttempts }

func (a *Auth) allowAttemptN(key string, limit int) bool {
	now := a.now()
	a.mu.Lock()
	defer a.mu.Unlock()
	for k, v := range a.throttle {
		if now.Sub(v.started) > a.cfg.ThrottleWindow {
			delete(a.throttle, k)
		}
	}
	if len(a.throttle) >= 4096 {
		if _, exists := a.throttle[key]; !exists {
			// Fail closed rather than clearing the map: otherwise an attacker
			// could reset every victim's cool-down with 4,096 distinct keys.
			return false
		}
	}
	v := a.throttle[key]
	if v.started.IsZero() || now.Sub(v.started) > a.cfg.ThrottleWindow {
		v = attempt{started: now}
	}
	if v.count >= limit {
		return false
	}
	v.count++
	a.throttle[key] = v
	return true
}

func (a *Auth) clearThrottle(key string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	delete(a.throttle, key)
}

const (
	argonMemory  = 19 * 1024
	argonTime    = 2
	argonThreads = 1
	argonKeyLen  = 32
)

func hashPassword(password string) (string, error) {
	salt := make([]byte, 16)
	if _, err := rand.Read(salt); err != nil {
		return "", err
	}
	key := argon2.IDKey([]byte(password), salt, argonTime, argonMemory, argonThreads, argonKeyLen)
	return fmt.Sprintf("$argon2id$v=19$m=%d,t=%d,p=%d$%s$%s",
		argonMemory, argonTime, argonThreads,
		base64.RawStdEncoding.EncodeToString(salt),
		base64.RawStdEncoding.EncodeToString(key)), nil
}

func verifyPassword(password, encoded string) bool {
	parts := strings.Split(encoded, "$")
	if len(parts) != 6 || parts[1] != "argon2id" {
		return false
	}
	var m, t uint32
	var p uint8
	if _, err := fmt.Sscanf(parts[3], "m=%d,t=%d,p=%d", &m, &t, &p); err != nil {
		return false
	}
	salt, err := base64.RawStdEncoding.DecodeString(parts[4])
	if err != nil {
		return false
	}
	want, err := base64.RawStdEncoding.DecodeString(parts[5])
	if err != nil {
		return false
	}
	got := argon2.IDKey([]byte(password), salt, t, m, p, uint32(len(want)))
	return subtle.ConstantTimeCompare(got, want) == 1
}
