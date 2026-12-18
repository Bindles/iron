//! Adapter from `iron-auth-passkey` to the neutral core's passkey seam.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use iron_auth_core::{PasskeyBackend, PasskeyChallenge, PasskeyFactorSummary, PasskeySummary};
use iron_auth_passkey::{
    FactorSummary, MemoryPasskeyStore, PasskeyError, PasskeyRecord, PasskeyService, PasskeyStore,
    PasskeyUser, PublicKeyCredential, RegisterPublicKeyCredential, Uuid,
};

use crate::auth::config::PasskeySettings;
use crate::error::{Error, Result};

/// The passkey backend the iron adapter registers with the core.
#[derive(Clone)]
pub(crate) struct IronPasskeyBackend {
    service: PasskeyService,
}

impl IronPasskeyBackend {
    pub(crate) fn from_settings(scope: &str, settings: &PasskeySettings) -> Result<Self> {
        Self::with_store(scope, settings, Arc::new(MemoryPasskeyStore::new()))
    }

    pub(crate) fn with_store(
        scope: &str,
        settings: &PasskeySettings,
        store: Arc<dyn PasskeyStore>,
    ) -> Result<Self> {
        let config = settings.to_config()?;
        let service = PasskeyService::new(config, store).map_err(|error| {
            Error::internal(format!("passkey service configuration failed: {error}"))
        })?;
        Self::with_service(scope, service)
    }

    pub(crate) fn with_service(scope: &str, service: PasskeyService) -> Result<Self> {
        Ok(IronPasskeyBackend {
            service: service.with_scope(scope),
        })
    }

    fn summary(record: PasskeyRecord) -> PasskeySummary {
        PasskeySummary {
            credential_id: record.credential_id,
            name: record.name,
            created_at: record.created_at,
            last_used_at: record.last_used_at,
        }
    }

    fn unique_id(scope: &str, user_id: i64) -> Uuid {
        // Stable per scope and account without storing a second mapping. The
        // handle is not secret; it only keeps credentials from two scopes
        // sharing one external passkey store apart.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in scope.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        let value = (u128::from(hash) << 64) | (user_id as u64 as u128);
        Uuid::from_u128(value)
    }

    fn challenge(
        state_id: Uuid,
        challenge: impl serde::Serialize,
    ) -> iron_auth_core::AuthResult<PasskeyChallenge> {
        let challenge = serde_json::to_value(challenge).map_err(|_| {
            iron_auth_core::AuthError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Passkey service unavailable.",
            )
        })?;
        Ok(PasskeyChallenge {
            state_id: state_id.to_string(),
            challenge,
        })
    }

    fn parse_state(state_id: &str) -> iron_auth_core::AuthResult<Uuid> {
        Uuid::parse_str(state_id).map_err(|_| Self::error(PasskeyError::UnknownChallenge))
    }

    fn error(error: PasskeyError) -> iron_auth_core::AuthError {
        let make = |status: StatusCode, message: &'static str| {
            iron_auth_core::AuthError::new(status, message)
        };
        match error {
            PasskeyError::Configuration(_) | PasskeyError::Store(_) => make(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Passkey service unavailable.",
            ),
            PasskeyError::UnknownChallenge
            | PasskeyError::ExpiredChallenge
            | PasskeyError::WrongCeremony => make(
                StatusCode::UNAUTHORIZED,
                "That passkey challenge is invalid or expired.",
            ),
            PasskeyError::TooManyChallenges => make(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many passkey attempts. Try again later.",
            ),
            PasskeyError::NoCredentials => make(
                StatusCode::UNAUTHORIZED,
                "Passkey sign-in is not available for that account.",
            ),
            PasskeyError::UnknownCredential => make(StatusCode::NOT_FOUND, "Passkey not found."),
            PasskeyError::WrongAccount => make(
                StatusCode::FORBIDDEN,
                "That passkey belongs to another account.",
            ),
            PasskeyError::LastFactor => make(
                StatusCode::CONFLICT,
                "The last sign-in factor cannot be removed.",
            ),
            PasskeyError::StepUpRequired => make(
                StatusCode::FORBIDDEN,
                "Sign in again before changing passkeys.",
            ),
            PasskeyError::Webauthn(_) => make(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Passkey verification failed.",
            ),
        }
    }
}

#[async_trait::async_trait]
impl PasskeyBackend for IronPasskeyBackend {
    async fn list(&self, user_id: i64) -> iron_auth_core::AuthResult<Vec<PasskeySummary>> {
        self.service
            .list(user_id)
            .await
            .map(|records| records.into_iter().map(Self::summary).collect())
            .map_err(Self::error)
    }

    async fn start_registration(
        &self,
        scope: &str,
        user_id: i64,
        email: &str,
        display_name: &str,
        last_auth_at: i64,
        now: i64,
        maximum_age: Duration,
    ) -> iron_auth_core::AuthResult<PasskeyChallenge> {
        let user = PasskeyUser::new(
            user_id,
            Self::unique_id(scope, user_id),
            email.to_string(),
            display_name.to_string(),
        );
        let start = self
            .service
            .start_registration_with_step_up(&user, last_auth_at, now, maximum_age)
            .await
            .map_err(Self::error)?;
        Self::challenge(start.state_id, start.challenge)
    }

    async fn finish_registration(
        &self,
        state_id: &str,
        credential: serde_json::Value,
        name: &str,
    ) -> iron_auth_core::AuthResult<PasskeySummary> {
        let state_id = Self::parse_state(state_id)?;
        let response: RegisterPublicKeyCredential =
            serde_json::from_value(credential).map_err(|_| {
                iron_auth_core::AuthError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Passkey verification failed.",
                )
            })?;
        self.service
            .finish_registration(state_id, &response, name)
            .await
            .map(Self::summary)
            .map_err(Self::error)
    }

    async fn start_authentication(
        &self,
        user_id: i64,
    ) -> iron_auth_core::AuthResult<PasskeyChallenge> {
        let start = self
            .service
            .start_authentication(user_id)
            .await
            .map_err(Self::error)?;
        Self::challenge(start.state_id, start.challenge)
    }

    async fn finish_authentication(
        &self,
        state_id: &str,
        credential: serde_json::Value,
    ) -> iron_auth_core::AuthResult<i64> {
        let state_id = Self::parse_state(state_id)?;
        let response: PublicKeyCredential = serde_json::from_value(credential).map_err(|_| {
            iron_auth_core::AuthError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Passkey verification failed.",
            )
        })?;
        self.service
            .finish_authentication(state_id, &response)
            .await
            .map(|authenticated| authenticated.user_id)
            .map_err(Self::error)
    }

    async fn rename(
        &self,
        user_id: i64,
        credential_id: &str,
        name: &str,
    ) -> iron_auth_core::AuthResult<PasskeySummary> {
        self.service
            .rename(user_id, credential_id, name)
            .await
            .map(Self::summary)
            .map_err(Self::error)
    }

    async fn remove_with_step_up(
        &self,
        user_id: i64,
        credential_id: &str,
        summary: PasskeyFactorSummary,
        last_auth_at: i64,
        now: i64,
        maximum_age: Duration,
    ) -> iron_auth_core::AuthResult<bool> {
        let summary = FactorSummary {
            has_password: summary.has_password,
            totp_enabled: summary.totp_enabled,
            passkey_count: summary.passkey_count,
        };
        self.service
            .remove_with_step_up(
                user_id,
                credential_id,
                summary,
                last_auth_at,
                now,
                maximum_age,
            )
            .await
            .map_err(Self::error)
    }

    async fn delete_all(&self, user_id: i64) -> iron_auth_core::AuthResult<()> {
        let records = self.service.list(user_id).await.map_err(Self::error)?;
        for record in records {
            self.service
                .remove(user_id, &record.credential_id)
                .await
                .map_err(Self::error)?;
        }
        Ok(())
    }
}
