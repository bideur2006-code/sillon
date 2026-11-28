//! Appels réseau (HTTPS), avec délai maximal et taille limitée.

use serde::de::DeserializeOwned;
use std::sync::OnceLock;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    RateLimit,
    NotFound,
    Auth,
    Network,
}

const MAX_BYTES: u64 = 40 * 1024 * 1024;
// volontairement générique : aucune information sur l'utilisateur
const USER_AGENT: &str = concat!("Sillon/", env!("CARGO_PKG_VERSION"), " (application de bureau)");

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(USER_AGENT)
            .build()
            .into()
    })
}

fn convert(e: ureq::Error) -> NetError {
    match e {
        ureq::Error::StatusCode(429 | 503) => NetError::RateLimit,
        ureq::Error::StatusCode(404) => NetError::NotFound,
        ureq::Error::StatusCode(401 | 403) => NetError::Auth,
        _ => NetError::Network,
    }
}

pub fn bytes(url: &str) -> Result<Vec<u8>, NetError> {
    let mut response = agent().get(url).call().map_err(convert)?;
    response.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(convert)
}

pub fn json<T: DeserializeOwned>(url: &str, authorization: Option<&str>) -> Result<T, NetError> {
    let mut request = agent().get(url).header("Accept", "application/json");
    if let Some(value) = authorization {
        request = request.header("Authorization", value);
    }
    let mut response = request.call().map_err(convert)?;
    let data = response.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(convert)?;
    serde_json::from_slice(&data).map_err(|_| NetError::Network)
}

/// Encodage d'une valeur placée dans une adresse.
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
