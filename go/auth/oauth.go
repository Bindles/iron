package auth

import (
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"
)

const (
	googleAuthURL     = "https://accounts.google.com/o/oauth2/v2/auth"
	googleTokenURL    = "https://oauth2.googleapis.com/token"
	googleUserInfoURL = "https://openidconnect.googleapis.com/v1/userinfo"
)

// GoogleProfile is the verified profile returned by the exchanger.
type GoogleProfile struct {
	Subject       string `json:"sub"`
	Email         string `json:"email"`
	EmailVerified bool   `json:"email_verified"`
	Name          string `json:"name"`
}

// GoogleExchanger turns an authorization code into a Google profile. The
// built-in implementation uses Google's token and userinfo endpoints; tests
// can supply a fake without touching the network.
type GoogleExchanger interface {
	Exchange(ctx context.Context, code, verifier string) (GoogleProfile, error)
}

// GoogleEnabled reports whether one-click Google auth is configured.
func (a *Auth) GoogleEnabled() bool { return a.cfg.Google != nil && a.google != nil }

// GoogleStart creates a state/PKCE pair in the server-side session and returns
// the Google consent URL.
func (a *Auth) GoogleStart(sess *Session) (string, error) {
	if !a.GoogleEnabled() {
		return "", &Error{Status: 404, Message: "Google sign-in is not configured."}
	}
	state, err := randomToken()
	if err != nil {
		return "", internalError(err)
	}
	verifier, err := randomToken()
	if err != nil {
		return "", internalError(err)
	}
	sum := sha256.Sum256([]byte(verifier))
	sess.Set(sessionOAuthState, state)
	sess.Set(sessionOAuthVerifier, verifier)
	q := url.Values{
		"client_id":             {a.cfg.Google.ClientID},
		"redirect_uri":          {a.cfg.Google.RedirectURL},
		"response_type":         {"code"},
		"scope":                 {"openid email profile"},
		"state":                 {state},
		"code_challenge":        {base64.RawURLEncoding.EncodeToString(sum[:])},
		"code_challenge_method": {"S256"},
		"access_type":           {"online"},
		"prompt":                {"select_account"},
	}
	return googleAuthURL + "?" + q.Encode(), nil
}

// GoogleCallback verifies state, exchanges the code and starts a normal
// session. The stable subject is the identity. An anonymous callback never
// adopts an existing password account; a new address creates a confirmed
// account, and explicit linking requires a signed-in account with a matching
// address. Locked accounts are never bypassed.
func (a *Auth) GoogleCallback(ctx context.Context, code, state, ip string, sess *Session) (*SignIn, error) {
	if !a.GoogleEnabled() {
		return nil, &Error{Status: 404, Message: "Google sign-in is not configured."}
	}
	expected := sess.Get(sessionOAuthState)
	verifier := sess.Get(sessionOAuthVerifier)
	sess.Remove(sessionOAuthState)
	sess.Remove(sessionOAuthVerifier)
	if expected == "" || !constantTimeEqual(expected, state) || verifier == "" {
		return nil, &Error{Status: 400, Message: "That sign-in attempt expired. Try again."}
	}
	profile, err := a.google.Exchange(ctx, code, verifier)
	if err != nil {
		return nil, &Error{Status: 502, Message: "Google sign-in is temporarily unavailable.", Internal: err}
	}
	if !profile.EmailVerified || profile.Subject == "" {
		return nil, &Error{Status: 401, Message: "Google did not verify that email address."}
	}
	email := NormalizeEmail(profile.Email)
	if !ValidEmail(email) {
		return nil, &Error{Status: 401, Message: "Google returned an unusable email address."}
	}
	// The stable provider subject wins over the address. A Google account
	// whose address changed must land back on the same local account rather
	// than creating a duplicate.
	//
	// The email fallback is deliberately narrow: an anonymous callback must
	// never adopt a pre-existing password account. A signed-in user may
	// connect Google only to their own account when the addresses match.
	current, err := a.CurrentUser(ctx, sess)
	if err != nil {
		return nil, err
	}
	u, err := a.store.UserByOAuthSubject(ctx, "google", profile.Subject)
	if errors.Is(err, ErrNotFound) && current != nil {
		if email != current.Email {
			return nil, &Error{Status: http.StatusConflict, Message: "Connect Google from an account whose email matches the Google address."}
		}
		u, err = a.store.UserByID(ctx, current.ID)
	} else if errors.Is(err, ErrNotFound) {
		if _, lookupErr := a.store.UserByEmail(ctx, email); lookupErr == nil {
			return nil, &Error{Status: http.StatusConflict, Message: "An account with this email already exists. Sign in with your password, or reset it if you do not know it, then connect Google from that account."}
		} else if !errors.Is(lookupErr, ErrNotFound) {
			return nil, internalError(lookupErr)
		}
	}
	if err != nil && !errors.Is(err, ErrNotFound) {
		return nil, internalError(err)
	}
	if errors.Is(err, ErrNotFound) {
		suffix, serr := randomToken()
		if serr != nil {
			return nil, internalError(serr)
		}
		release := a.passwordSlot()
		hash, herr := hashPassword("oauth-" + profile.Subject + "-" + suffix)
		release()
		if herr != nil {
			return nil, internalError(herr)
		}
		u = &User{
			Email: email, PasswordHash: hash, ConfirmedAt: a.now(),
			OAuthProvider: "google", OAuthSubject: profile.Subject,
		}
		if err := a.store.CreateUser(ctx, u); err != nil {
			// Two first-time callbacks can both miss the subject and email
			// lookup. The unique index picks one winner; sign into that
			// account instead of returning a server error.
			if errors.Is(err, ErrConflict) {
				if existing, lookupErr := a.store.UserByOAuthSubject(ctx, "google", profile.Subject); lookupErr == nil {
					return a.completeSignIn(ctx, existing, false, ip, sess)
				}
				if _, lookupErr := a.store.UserByEmail(ctx, email); lookupErr == nil {
					return nil, &Error{Status: http.StatusConflict, Message: "That email is already used by another account."}
				}
			}
			return nil, internalError(err)
		}
	} else {
		if current != nil && current.ID != u.ID {
			return nil, &Error{Status: http.StatusConflict, Message: "This Google account is already linked to another account. Sign out first."}
		}
		if a.locked(u) {
			return nil, lockedError()
		}
		if u.OAuthSubject != "" && (u.OAuthProvider != "google" || u.OAuthSubject != profile.Subject) {
			return nil, &Error{Status: 401, Message: "This account is already linked to another Google account."}
		}
		emailChanged := u.Email != email
		if emailChanged {
			if other, lookupErr := a.store.UserByEmail(ctx, email); lookupErr == nil && other.ID != u.ID {
				return nil, &Error{Status: http.StatusConflict, Message: "That Google email is already used by another account."}
			} else if lookupErr != nil && !errors.Is(lookupErr, ErrNotFound) {
				return nil, internalError(lookupErr)
			}
			u.Email = email
		}
		u.OAuthProvider = "google"
		u.OAuthSubject = profile.Subject
		// Google verified this address, which is the same proof a
		// confirmation link gives; do not leave the account unconfirmed.
		if u.ConfirmedAt.IsZero() {
			u.ConfirmedAt = a.now()
		}
		if err := a.ensureCurrentCredentials(ctx, u); err != nil {
			return nil, err
		}
		if err := a.store.UpdateUserFields(ctx, u.ID, map[string]any{
			"email":          u.Email,
			"oauth_provider": u.OAuthProvider,
			"oauth_subject":  u.OAuthSubject,
			"confirmed_at":   u.ConfirmedAt,
		}); err != nil {
			if errors.Is(err, ErrConflict) {
				if other, lookupErr := a.store.UserByEmail(ctx, email); lookupErr == nil && other.ID != u.ID {
					return nil, &Error{Status: http.StatusConflict, Message: "That email is already used by another account."}
				}
				if existing, lookupErr := a.store.UserByOAuthSubject(ctx, "google", profile.Subject); lookupErr == nil && existing.ID != u.ID {
					return nil, &Error{Status: http.StatusConflict, Message: "This Google account is already linked to another account."}
				}
			}
			return nil, internalError(err)
		}
		if emailChanged {
			// Reset, magic, confirmation and unlock links sent to the old
			// address must not survive the address change.
			for _, purpose := range []string{PurposeReset, PurposeConfirmation, PurposeUnlock, PurposeMagic} {
				if err := a.store.DeleteTokens(ctx, u.ID, purpose); err != nil {
					return nil, internalError(err)
				}
			}
		}
	}
	return a.completeSignIn(ctx, u, false, ip, sess)
}

type httpGoogle struct {
	cfg    GoogleConfig
	client *http.Client
}

func newHTTPGoogle(cfg GoogleConfig) GoogleExchanger {
	return &httpGoogle{cfg: cfg, client: &http.Client{Timeout: 15 * time.Second}}
}

func (g *httpGoogle) Exchange(ctx context.Context, code, verifier string) (GoogleProfile, error) {
	form := url.Values{
		"code":          {code},
		"client_id":     {g.cfg.ClientID},
		"client_secret": {g.cfg.ClientSecret},
		"redirect_uri":  {g.cfg.RedirectURL},
		"grant_type":    {"authorization_code"},
		"code_verifier": {verifier},
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, googleTokenURL, strings.NewReader(form.Encode()))
	if err != nil {
		return GoogleProfile{}, err
	}
	req.Header.Set("Content-Type", "application/x-www-form-urlencoded")
	resp, err := g.client.Do(req)
	if err != nil {
		return GoogleProfile{}, err
	}
	defer resp.Body.Close()
	body, _ := io.ReadAll(io.LimitReader(resp.Body, 1<<20))
	if resp.StatusCode/100 != 2 {
		return GoogleProfile{}, fmt.Errorf("google token endpoint: %s: %s", resp.Status, strings.TrimSpace(string(body)))
	}
	var token struct {
		AccessToken string `json:"access_token"`
	}
	if err := json.Unmarshal(body, &token); err != nil || token.AccessToken == "" {
		return GoogleProfile{}, fmt.Errorf("google token endpoint: malformed response")
	}
	infoReq, err := http.NewRequestWithContext(ctx, http.MethodGet, googleUserInfoURL, nil)
	if err != nil {
		return GoogleProfile{}, err
	}
	infoReq.Header.Set("Authorization", "Bearer "+token.AccessToken)
	infoResp, err := g.client.Do(infoReq)
	if err != nil {
		return GoogleProfile{}, err
	}
	defer infoResp.Body.Close()
	infoBody, _ := io.ReadAll(io.LimitReader(infoResp.Body, 1<<20))
	if infoResp.StatusCode/100 != 2 {
		return GoogleProfile{}, fmt.Errorf("google userinfo: %s", infoResp.Status)
	}
	var profile GoogleProfile
	if err := json.Unmarshal(infoBody, &profile); err != nil {
		return GoogleProfile{}, err
	}
	return profile, nil
}
