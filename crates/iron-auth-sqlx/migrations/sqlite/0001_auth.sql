CREATE TABLE users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    email VARCHAR(254),
    encrypted_password VARCHAR(255),
    confirmed_at DATETIME,
    failed_attempts INTEGER,
    locked_at DATETIME,
    sign_in_count INTEGER,
    current_sign_in_at DATETIME,
    last_sign_in_at DATETIME,
    current_sign_in_ip VARCHAR(64),
    last_sign_in_ip VARCHAR(64),
    session_version INTEGER,
    oauth_provider VARCHAR(32),
    oauth_subject VARCHAR(255),
    created_at DATETIME NOT NULL,
    updated_at DATETIME NOT NULL
);
CREATE UNIQUE INDEX index_users_on_email ON users (email);
CREATE UNIQUE INDEX index_users_on_oauth_subject ON users (oauth_subject);

CREATE TABLE auth_tokens (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id BIGINT,
    purpose VARCHAR(32),
    digest VARCHAR(64),
    expires_at DATETIME,
    created_at DATETIME NOT NULL,
    updated_at DATETIME NOT NULL
);
CREATE UNIQUE INDEX index_auth_tokens_on_digest ON auth_tokens (digest);
CREATE INDEX index_auth_tokens_on_user_id_and_purpose ON auth_tokens (user_id, purpose);

CREATE TABLE auth_api_tokens (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id BIGINT,
    name VARCHAR(100),
    digest VARCHAR(64),
    expires_at DATETIME,
    last_used_at DATETIME,
    created_at DATETIME NOT NULL,
    updated_at DATETIME NOT NULL,
    scopes TEXT
);
CREATE UNIQUE INDEX index_auth_api_tokens_on_digest ON auth_api_tokens (digest);
CREATE INDEX index_auth_api_tokens_on_user_id ON auth_api_tokens (user_id);

CREATE TABLE auth_totp (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id BIGINT,
    secret VARCHAR(64),
    enabled_at DATETIME,
    created_at DATETIME NOT NULL,
    updated_at DATETIME NOT NULL
);
CREATE UNIQUE INDEX index_auth_totp_on_user_id ON auth_totp (user_id);

CREATE TABLE audit_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id BIGINT,
    action VARCHAR(255) NOT NULL,
    result VARCHAR(255) NOT NULL,
    ip VARCHAR(64),
    user_agent VARCHAR(512),
    metadata TEXT,
    created_at DATETIME NOT NULL,
    updated_at DATETIME NOT NULL
);
CREATE INDEX index_audit_events_on_user_id_and_created_at ON audit_events (user_id, created_at);
CREATE INDEX index_audit_events_on_action_and_created_at ON audit_events (action, created_at);
CREATE INDEX index_audit_events_on_created_at ON audit_events (created_at);
