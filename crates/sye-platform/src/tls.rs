use ureq::tls::{RootCerts, TlsConfig};

// The bundled root certificates reject a TLS inspection proxy that the OS trusts.
pub(crate) fn platform_tls_config() -> TlsConfig {
    TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .build()
}
