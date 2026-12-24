//! Downloads for resources and inputs given by URL.

use panoxide_core::Env;
use std::io::Read;
use std::sync::Arc;
use ureq::rustls;

/// Accepts any certificate (`--no-check-certificate`).
#[derive(Debug)]
struct NoVerification(rustls::crypto::CryptoProvider);

impl rustls::client::danger::ServerCertVerifier for NoVerification {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Downloads `url`: contents and MIME type.
pub fn get(url: &str, env: &Env) -> Result<(Vec<u8>, Option<String>), String> {
    let mut builder = ureq::AgentBuilder::new().try_proxy_from_env(true);
    if env.no_check_certificate {
        // The provider that ureq itself uses.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider.clone()))
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoVerification(provider)))
            .with_no_client_auth();
        builder = builder.tls_config(Arc::new(config));
    }
    let mut request = builder.build().get(url);
    for (k, v) in &env.request_headers {
        request = request.set(k, v);
    }
    let response = request.call().map_err(|e| e.to_string())?;
    let mime = response.header("Content-Type").map(str::to_string);
    let mut data = Vec::new();
    response.into_reader().read_to_end(&mut data).map_err(|e| e.to_string())?;
    Ok((data, mime))
}
