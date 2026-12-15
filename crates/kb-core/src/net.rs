//! HTTPS that trusts what the computer trusts: the system's certificates
//! (the macOS keychain, Windows' store, or Linux's bundle and
//! `SSL_CERT_FILE`), so kb works behind a company proxy as the browser does.

use std::time::Duration;

/// TLS settings for every request kb makes.
pub fn tls() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build()
}

/// An agent for plain requests, such as a release or a pull request.
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(tls())
        .timeout_connect(Some(Duration::from_secs(15)))
        .build()
        .new_agent()
}
