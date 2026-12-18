//! The S3 service: store blobs in one S3-compatible bucket.
//!
//! Rails' `ActiveStorage::Service::S3Service` signs requests with AWS
//! Signature Version 4. [`S3Service`] does the same with the standard
//! `PUT`, `GET`, `HEAD` and `DELETE` object calls. It works with Amazon S3,
//! MinIO, Cloudflare R2 and other S3-compatible endpoints.
//!
//! Path-style URLs are the default (`endpoint/bucket/key`), which is what
//! local and compatible endpoints expect. Call
//! [`S3Config::with_path_style`] with `false` for a virtual-hosted
//! endpoint (`bucket.endpoint/key`).
//!
//! The service keeps no local cache and has no multipart upload. One upload
//! sends the whole blob in one `PUT` request. The signing key stays in
//! memory and [`S3Config`] redacts the secret and session token in `Debug`.
//!
//! # Examples
//!
//! ```no_run
//! use iron_storage::{Blob, S3Config, S3Service, Service};
//!
//! # #[tokio::main]
//! # async fn main() -> iron_storage::Result<()> {
//! let config = S3Config::new(
//!     "https://s3.us-east-1.amazonaws.com",
//!     "us-east-1",
//!     "my-bucket",
//!     "ACCESS_KEY_ID",
//!     "SECRET_ACCESS_KEY",
//! );
//! let service = S3Service::new(config)?;
//! let blob = Blob::new("greeting.txt", "text/plain", b"hello");
//! service.upload(&blob, b"hello").await?;
//! assert_eq!(service.download(&blob.key).await?, b"hello");
//! # Ok(())
//! # }
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::header::HeaderValue;
use reqwest::StatusCode;
use sha2::{Digest, Sha256};

use crate::blob::Blob;
use crate::service::{not_found, validate_key};
use crate::{Error, Result, Service};

type HmacSha256 = Hmac<Sha256>;

/// RFC 3986 unreserved characters plus `/` for S3 object paths.
const S3_KEY_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b'/');

/// RFC 3986 unreserved characters for one bucket path segment.
const S3_SEGMENT_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Configuration for one S3-compatible bucket.
///
/// `endpoint` is the base URL without the bucket or key. For Amazon S3 with
/// path-style access, use `https://s3.<region>.amazonaws.com`. With
/// virtual-hosted access (`path_style` set to `false`), the bucket becomes
/// the first host label.
#[derive(Clone)]
pub struct S3Config {
    endpoint: String,
    region: String,
    bucket: String,
    access_key_id: String,
    secret_access_key: String,
    session_token: Option<String>,
    path_style: bool,
}

impl fmt::Debug for S3Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3Config")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"<redacted>")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "<redacted>"),
            )
            .field("path_style", &self.path_style)
            .finish()
    }
}

impl S3Config {
    /// Create a config for one bucket with path-style access by default.
    pub fn new(
        endpoint: impl Into<String>,
        region: impl Into<String>,
        bucket: impl Into<String>,
        access_key_id: impl Into<String>,
        secret_access_key: impl Into<String>,
    ) -> S3Config {
        S3Config {
            endpoint: endpoint.into(),
            region: region.into(),
            bucket: bucket.into(),
            access_key_id: access_key_id.into(),
            secret_access_key: secret_access_key.into(),
            session_token: None,
            path_style: true,
        }
    }

    /// Set a temporary session token, signed as `x-amz-security-token`.
    pub fn with_session_token(mut self, token: impl Into<String>) -> S3Config {
        self.session_token = Some(token.into());
        self
    }

    /// Choose path-style URLs (`true`, the default) or virtual-hosted URLs.
    pub fn with_path_style(mut self, path_style: bool) -> S3Config {
        self.path_style = path_style;
        self
    }

    /// The endpoint base URL.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// The AWS region used in the SigV4 credential scope and signing key.
    pub fn region(&self) -> &str {
        &self.region
    }

    /// The bucket name.
    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    /// The access key ID sent in the authorization header.
    pub fn access_key_id(&self) -> &str {
        &self.access_key_id
    }

    /// Whether path-style URLs are used.
    pub fn uses_path_style(&self) -> bool {
        self.path_style
    }
}

/// A storage service backed by one S3-compatible bucket.
///
/// Every call signs a single object request with AWS Signature Version 4.
/// `404` responses from `download` and `delete` become the same
/// `ActiveStorage::FileNotFoundError` as the disk and memory services.
#[derive(Debug, Clone)]
pub struct S3Service {
    config: S3Config,
    client: reqwest::Client,
    base: reqwest::Url,
    base_path: String,
    host: String,
}

impl S3Service {
    /// Create a service from a validated config.
    ///
    /// The endpoint must be an `http` or `https` URL with a host and no
    /// query or fragment. The bucket may contain ASCII letters, digits,
    /// `-`, `.` and `_`.
    pub fn new(config: S3Config) -> Result<S3Service> {
        let base = reqwest::Url::parse(config.endpoint.trim())
            .map_err(|error| Error::internal(format!("S3 endpoint is not a URL: {error}")))?;
        if !matches!(base.scheme(), "http" | "https") {
            return Err(Error::internal("S3 endpoint must use http or https"));
        }
        let endpoint_host = base
            .host_str()
            .filter(|host| !host.is_empty())
            .ok_or_else(|| Error::internal("S3 endpoint has no host"))?;
        if base.query().is_some() || base.fragment().is_some() {
            return Err(Error::internal(
                "S3 endpoint must not contain a query or fragment",
            ));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(Error::internal("S3 endpoint must not contain credentials"));
        }
        if config.region.trim().is_empty() {
            return Err(Error::internal("S3 region must not be empty"));
        }
        if !valid_bucket(&config.bucket) {
            return Err(Error::internal(
                "S3 bucket must contain only ASCII letters, digits, `-`, `.` and `_`",
            ));
        }
        if config.access_key_id.trim().is_empty() || config.secret_access_key.is_empty() {
            return Err(Error::internal(
                "S3 access key ID and secret access key must not be empty",
            ));
        }

        let host = if config.path_style {
            host_header(&base)
        } else {
            let port = base
                .port()
                .map(|port| format!(":{port}"))
                .unwrap_or_default();
            format!("{}.{endpoint_host}{port}", config.bucket)
        };
        let base_path = base.path().trim_end_matches('/').to_string();
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| Error::internal(format!("S3 HTTP client failed: {error}")))?;

        Ok(S3Service {
            config,
            client,
            base,
            base_path,
            host,
        })
    }

    /// The config this service was built from.
    pub fn config(&self) -> &S3Config {
        &self.config
    }

    fn object_uri(&self, key: &str) -> Result<String> {
        validate_key(key)?;
        let mut uri = if self.base_path.is_empty() {
            "/".to_string()
        } else {
            format!("{}/", self.base_path)
        };
        if self.config.path_style {
            uri.push_str(&encode_segment(&self.config.bucket));
            uri.push('/');
        }
        uri.push_str(&utf8_percent_encode(key, S3_KEY_SET).to_string());
        Ok(uri)
    }

    fn object_url(&self, uri: &str) -> Result<reqwest::Url> {
        let url = format!("{}://{}{uri}", self.base.scheme(), self.host);
        reqwest::Url::parse(&url)
            .map_err(|error| Error::internal(format!("S3 object URL is invalid: {error}")))
    }

    fn request(
        &self,
        method: &str,
        key: &str,
        payload: Vec<u8>,
    ) -> Result<reqwest::RequestBuilder> {
        let uri = self.object_uri(key)?;
        let url = self.object_url(&uri)?;
        let payload_hash = hex(&Sha256::digest(&payload));
        let amz_date = amz_datetime(unix_seconds(SystemTime::now()));

        let mut headers = BTreeMap::new();
        headers.insert("host".to_string(), self.host.clone());
        headers.insert("x-amz-content-sha256".to_string(), payload_hash.clone());
        headers.insert("x-amz-date".to_string(), amz_date.clone());
        if let Some(token) = &self.config.session_token {
            headers.insert("x-amz-security-token".to_string(), token.clone());
        }
        let (authorization, _signature) = sign_request(
            &self.config,
            method,
            &uri,
            "",
            &amz_date,
            &headers,
            &payload_hash,
        )?;

        let reqwest_method = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|error| Error::internal(format!("S3 HTTP method is invalid: {error}")))?;
        let mut builder = self.client.request(reqwest_method, url);
        for (name, value) in &headers {
            let header_value = HeaderValue::from_str(value)
                .map_err(|_| Error::internal(format!("S3 header `{name}` is invalid")))?;
            builder = builder.header(name, header_value);
        }
        builder = builder.header("authorization", authorization);
        if method == "PUT" {
            builder = builder.body(payload);
        }
        Ok(builder)
    }

    fn transport_error(&self, operation: &str, key: &str, error: reqwest::Error) -> Error {
        Error::internal(format!(
            "S3 {operation} for `{key}` failed before a response: {error}"
        ))
    }

    async fn response_error(
        &self,
        operation: &str,
        key: &str,
        status: StatusCode,
        response: reqwest::Response,
    ) -> Error {
        let body = response.text().await.unwrap_or_default();
        let detail = body
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(200)
            .collect::<String>();
        let message = if detail.is_empty() {
            format!(
                "S3 {operation} for `{key}` failed with status {}",
                status.as_u16()
            )
        } else {
            format!(
                "S3 {operation} for `{key}` failed with status {}: {detail}",
                status.as_u16()
            )
        };
        if status == StatusCode::FORBIDDEN {
            Error::forbidden(message)
        } else {
            Error::internal(message)
        }
    }
}

#[iron::async_trait]
impl Service for S3Service {
    async fn upload(&self, blob: &Blob, bytes: &[u8]) -> Result<()> {
        validate_key(&blob.key)?;
        let response = self
            .request("PUT", &blob.key, bytes.to_vec())?
            .send()
            .await
            .map_err(|error| self.transport_error("PUT", &blob.key, error))?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else {
            Err(self
                .response_error("PUT", &blob.key, status, response)
                .await)
        }
    }

    async fn download(&self, key: &str) -> Result<Vec<u8>> {
        validate_key(key)?;
        let response = self
            .request("GET", key, Vec::new())?
            .send()
            .await
            .map_err(|error| self.transport_error("GET", key, error))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Err(not_found(key));
        }
        if !status.is_success() {
            return Err(self.response_error("GET", key, status, response).await);
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|error| self.transport_error("GET", key, error))?;
        Ok(bytes.to_vec())
    }

    async fn delete(&self, key: &str) -> Result<()> {
        validate_key(key)?;
        let response = self
            .request("DELETE", key, Vec::new())?
            .send()
            .await
            .map_err(|error| self.transport_error("DELETE", key, error))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Err(not_found(key));
        }
        if status.is_success() {
            Ok(())
        } else {
            Err(self.response_error("DELETE", key, status, response).await)
        }
    }

    async fn exists(&self, key: &str) -> Result<bool> {
        validate_key(key)?;
        let response = self
            .request("HEAD", key, Vec::new())?
            .send()
            .await
            .map_err(|error| self.transport_error("HEAD", key, error))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            Ok(false)
        } else if status.is_success() {
            Ok(true)
        } else {
            Err(self.response_error("HEAD", key, status, response).await)
        }
    }
}

fn valid_bucket(bucket: &str) -> bool {
    !bucket.is_empty()
        && bucket
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'))
}

fn encode_segment(segment: &str) -> String {
    utf8_percent_encode(segment, S3_SEGMENT_SET).to_string()
}

fn host_header(url: &reqwest::Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;

    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut encoded, "{byte:02x}");
    }
    encoded
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts a key of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn sign_request(
    config: &S3Config,
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    amz_date: &str,
    headers: &BTreeMap<String, String>,
    payload_hash: &str,
) -> Result<(String, String)> {
    let date = amz_date
        .get(..8)
        .filter(|date| date.len() == 8)
        .ok_or_else(|| Error::internal("S3 signing date is malformed"))?;
    let mut canonical_headers = String::new();
    let mut signed_names = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        let name = name.to_ascii_lowercase();
        canonical_headers.push_str(&name);
        canonical_headers.push(':');
        canonical_headers.push_str(value.trim());
        canonical_headers.push('\n');
        signed_names.push(name);
    }
    let signed_headers = signed_names.join(";");
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let scope = format!("{date}/{}/s3/aws4_request", config.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        hex(&Sha256::digest(canonical_request.as_bytes()))
    );
    let date_key = hmac_sha256(
        format!("AWS4{}", config.secret_access_key).as_bytes(),
        date.as_bytes(),
    );
    let region_key = hmac_sha256(&date_key, config.region.as_bytes());
    let service_key = hmac_sha256(&region_key, b"s3");
    let signing_key = hmac_sha256(&service_key, b"aws4_request");
    let signature = hex(&hmac_sha256(&signing_key, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        config.access_key_id
    );
    Ok((authorization, signature))
}

fn unix_seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn amz_datetime(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let seconds = unix % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = seconds / 3_600;
    let minute = (seconds % 3_600) / 60;
    let second = seconds % 60;
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
}

/// Convert days since 1970-01-01 to a proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_prime + 2) / 5 + 1) as u32;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    } as u32;
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> S3Config {
        S3Config::new(
            "https://s3.us-east-1.amazonaws.com",
            "us-east-1",
            "examplebucket",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        )
        .with_path_style(false)
    }

    #[test]
    fn debug_redacts_the_secret_and_session_token() {
        let config = config().with_session_token("temporary-token");
        let debug = format!("{config:?}");
        assert!(debug.contains("<redacted>"));
        assert!(!debug.contains("wJalrXUtnFEMI"));
        assert!(!debug.contains("temporary-token"));
    }

    #[test]
    fn timestamp_formats_known_dates() {
        assert_eq!(amz_datetime(0), "19700101T000000Z");
        assert_eq!(amz_datetime(1_369_353_600), "20130524T000000Z");
        assert_eq!(amz_datetime(1_709_210_096), "20240229T123456Z");
    }

    /// AWS Signature Version 4 example: GET Object with a range header.
    /// https://docs.aws.amazon.com/AmazonS3/latest/API/sig-v4-header-based-auth.html
    #[test]
    fn matches_the_aws_sigv4_get_object_example() {
        let config = S3Config::new(
            "https://s3.amazonaws.com",
            "us-east-1",
            "examplebucket",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        );
        let payload_hash = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let mut headers = BTreeMap::new();
        headers.insert(
            "host".to_string(),
            "examplebucket.s3.amazonaws.com".to_string(),
        );
        headers.insert("range".to_string(), "bytes=0-9".to_string());
        headers.insert("x-amz-content-sha256".to_string(), payload_hash.to_string());
        headers.insert("x-amz-date".to_string(), "20130524T000000Z".to_string());

        let (authorization, signature) = sign_request(
            &config,
            "GET",
            "/test.txt",
            "",
            "20130524T000000Z",
            &headers,
            payload_hash,
        )
        .unwrap();

        assert_eq!(
            signature,
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        assert!(authorization
            .contains("Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request"));
        assert!(authorization.contains("SignedHeaders=host;range;x-amz-content-sha256;x-amz-date"));
    }

    #[test]
    fn object_paths_encode_keys_and_choose_addressing_style() {
        let path_service = S3Service::new(S3Config::new(
            "http://127.0.0.1:9000/base/",
            "us-east-1",
            "bucket",
            "key",
            "secret",
        ))
        .unwrap();
        assert_eq!(
            path_service.object_uri("folder/a b+c.txt").unwrap(),
            "/base/bucket/folder/a%20b%2Bc.txt"
        );
        assert_eq!(
            path_service.object_url("/base/bucket/k").unwrap().as_str(),
            "http://127.0.0.1:9000/base/bucket/k"
        );

        let virtual_service = S3Service::new(config()).unwrap();
        assert_eq!(
            virtual_service.object_uri("folder/a b.txt").unwrap(),
            "/folder/a%20b.txt"
        );
        assert_eq!(
            virtual_service.host,
            "examplebucket.s3.us-east-1.amazonaws.com"
        );
        assert_eq!(
            virtual_service
                .object_url("/folder/a%20b.txt")
                .unwrap()
                .as_str(),
            "https://examplebucket.s3.us-east-1.amazonaws.com/folder/a%20b.txt"
        );
    }

    #[test]
    fn bad_configuration_and_keys_are_refused() {
        assert!(S3Service::new(S3Config::new(
            "ftp://example.com",
            "us-east-1",
            "bucket",
            "key",
            "secret"
        ))
        .is_err());
        assert!(S3Service::new(S3Config::new(
            "https://example.com?x=1",
            "us-east-1",
            "bucket",
            "key",
            "secret"
        ))
        .is_err());
        assert!(S3Service::new(S3Config::new(
            "https://example.com",
            "us-east-1",
            "bad/bucket",
            "key",
            "secret"
        ))
        .is_err());

        let service = S3Service::new(S3Config::new(
            "http://127.0.0.1:9000",
            "us-east-1",
            "bucket",
            "key",
            "secret",
        ))
        .unwrap();
        assert!(service.object_uri("").is_err());
        assert!(service.object_uri("../escape").is_err());
        assert!(service.object_uri("folder//empty").is_err());
    }
}
