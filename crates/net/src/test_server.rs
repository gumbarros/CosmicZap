//! An HTTPS server on localhost, signed by an authority of its own, for tests
//! here and in the crates above.
use std::sync::Arc;

use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;

/// Signed `SERVER`, a certificate for localhost.
pub const SERVER_AUTHORITY: &str = "-----BEGIN CERTIFICATE-----\n\
MIIBajCCAQ+gAwIBAgIBAzAKBggqhkjOPQQDAjAjMSEwHwYDVQQDDBhaYXBGYXN0\n\
IHRlc3QgYXV0aG9yaXR5IDMwIBcNMjYxMjI0MTM1ODQ4WhgPMjEyNjExMzAxMzU4\n\
NDhaMCMxITAfBgNVBAMMGFphcEZhc3QgdGVzdCBhdXRob3JpdHkgMzBZMBMGByqG\n\
SM49AgEGCCqGSM49AwEHA0IABNeCOlB8Ghmr3ds2UetOt3HiifkyqhIrXh3DbKLG\n\
T3+FauUCnxYhZbu4jFqGfs7U1jqncfpgOSUqNCgXg5J3hBajMjAwMB0GA1UdDgQW\n\
BBRane1mFvlyahhFdHbOLSil75RnBDAPBgNVHRMBAf8EBTADAQH/MAoGCCqGSM49\n\
BAMCA0kAMEYCIQDws8AuVLrFmSs4v05wIjv32ukXzGQ6Za3lUzyDU7UIGQIhAOjz\n\
i8rPWgkqRPnFrk9s+zUaqnleJHITwRzGckjZkm7g\n\
-----END CERTIFICATE-----\n";

const SERVER: &str = "-----BEGIN CERTIFICATE-----\n\
MIIBcjCCARmgAwIBAgIBBDAKBggqhkjOPQQDAjAjMSEwHwYDVQQDDBhaYXBGYXN0\n\
IHRlc3QgYXV0aG9yaXR5IDMwIBcNMjYxMjI0MTM1ODQ4WhgPMjEyNjExMzAxMzU4\n\
NDhaMBQxEjAQBgNVBAMMCWxvY2FsaG9zdDBZMBMGByqGSM49AgEGCCqGSM49AwEH\n\
A0IABMcx+d30P2/4sZu8qkI3zu27/GVEVRKJukq4BIC60Fyoi1z1TgbeIDq0AneL\n\
YDBU9P0+MzfR3Jf+jzyQW9PrN1+jSzBJMBQGA1UdEQQNMAuCCWxvY2FsaG9zdDAM\n\
BgNVHRMBAf8EAjAAMA4GA1UdDwEB/wQEAwIHgDATBgNVHSUEDDAKBggrBgEFBQcD\n\
ATAKBggqhkjOPQQDAgNHADBEAiA8Td8+aFkk6su/jVQAcesqwXHLk3EKitj7FyCV\n\
g+LD0gIgBZ3PLOcVTsVGnOYyWUcRGJDdwvhW9A7APkH2poJN9wI=\n\
-----END CERTIFICATE-----\n";

/// `SERVER`'s key, in PKCS#8. It opens nothing but this test's server.
const SERVER_KEY: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgoqD3taCd49CcBBgV\
    wRZKxWV3W0f/c4XOlYKYnLww54ehRANCAATHMfnd9D9v+LGbvKpCN87tu/xlRFUS\
    ibpKuASAutBcqItc9U4G3iA6tAJ3i2AwVPT9PjM30dyX/o88kFvT6zdf";

/// Answers every connection to a port of its own on localhost with
/// `SERVER`'s certificate, and returns its address.
pub fn https_server() -> String {
    use base64::Engine as _;
    use std::io::{Read as _, Write as _};
    let key = base64::engine::general_purpose::STANDARD
        .decode(SERVER_KEY)
        .unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from_pem_slice(SERVER.as_bytes()).unwrap()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(key).into(),
        )
        .unwrap();
    let config = Arc::new(config);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let session = rustls::ServerConnection::new(config.clone()).unwrap();
            let mut tls = rustls::StreamOwned::new(session, stream.unwrap());
            // A client that trusts another authority hangs up here.
            if tls.read(&mut [0; 4096]).is_ok() {
                let _ = tls.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok",
                );
                let _ = tls.flush();
            }
        }
    });
    format!("https://localhost:{port}/")
}
