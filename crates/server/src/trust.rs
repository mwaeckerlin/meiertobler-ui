//! Verification of the SmartGuard certificate.
//!
//! The device certificate is issued by a private CA and names the device only in its subject
//! common name (CN=6151), without a subject alternative name. A pin replaces the chain and name
//! check by an exact comparison of the certificate; with a CA file the chain is verified and the
//! name is compared with the common name or a DNS alternative name. Verification is never off.

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, Error, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug)]
pub struct DeviceTrust {
    chain: Option<Arc<WebPkiServerVerifier>>,
    pin: Option<[u8; 32]>,
    name: String,
    provider: Arc<CryptoProvider>,
}

pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

pub fn fingerprint(der: &[u8]) -> [u8; 32] {
    Sha256::digest(der).into()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The names a certificate carries: its subject common names and DNS alternative names.
pub fn certificate_names(der: &[u8]) -> Vec<String> {
    let Ok((_, cert)) = x509_parser::parse_x509_certificate(der) else {
        return Vec::new();
    };
    let mut names: Vec<String> =
        cert.subject().iter_common_name().filter_map(|cn| cn.as_str().ok().map(str::to_owned)).collect();
    if let Ok(Some(san)) = cert.subject_alternative_name() {
        for name in &san.value.general_names {
            if let x509_parser::extensions::GeneralName::DNSName(dns) = name {
                names.push((*dns).to_owned());
            }
        }
    }
    names
}

impl DeviceTrust {
    pub fn new(ca_pem: Option<&[u8]>, pin: Option<[u8; 32]>, name: &str) -> Result<DeviceTrust, String> {
        let provider = provider();
        let chain = match ca_pem {
            None => None,
            Some(pem) => {
                let mut roots = RootCertStore::empty();
                for cert in CertificateDer::pem_slice_iter(pem) {
                    let cert = cert.map_err(|e| format!("the CA file is no PEM certificate list: {e}"))?;
                    roots.add(cert).map_err(|e| format!("the CA file holds an unusable certificate: {e}"))?;
                }
                if roots.is_empty() {
                    return Err("the CA file holds no certificate".into());
                }
                Some(
                    WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                        .build()
                        .map_err(|e| format!("the CA file cannot verify certificates: {e}"))?,
                )
            }
        };
        if chain.is_none() && pin.is_none() {
            return Err("neither a CA nor a certificate fingerprint is given".into());
        }
        Ok(DeviceTrust { chain, pin, name: name.to_owned(), provider })
    }

    pub fn from_files(ca_file: Option<&Path>, pin: Option<[u8; 32]>, name: &str) -> Result<DeviceTrust, String> {
        let pem = match ca_file {
            None => None,
            Some(path) => {
                Some(std::fs::read(path).map_err(|e| format!("SMARTGUARD_CA_FILE {} cannot be read: {e}", path.display()))?)
            }
        };
        DeviceTrust::new(pem.as_deref(), pin, name)
    }

    pub fn client_config(self: Arc<Self>) -> Result<rustls::ClientConfig, String> {
        let config = rustls::ClientConfig::builder_with_provider(self.provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| format!("TLS 1.3 is not available: {e}"))?
            .dangerous()
            .with_custom_certificate_verifier(self)
            .with_no_client_auth();
        Ok(config)
    }

    fn name_matches(&self, der: &[u8]) -> bool {
        certificate_names(der).iter().any(|n| n.eq_ignore_ascii_case(&self.name))
    }
}

fn name_mismatch(error: &Error) -> bool {
    matches!(
        error,
        Error::InvalidCertificate(CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. })
    )
}

impl ServerCertVerifier for DeviceTrust {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if let Some(pin) = self.pin {
            if fingerprint(end_entity) != pin {
                return Err(Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure));
            }
        }
        if let Some(chain) = &self.chain {
            // rustls checks the name only after the chain; a name mismatch therefore means a valid chain
            match chain.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now) {
                Ok(_) => {}
                Err(error) if name_mismatch(&error) && self.name_matches(end_entity) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}
