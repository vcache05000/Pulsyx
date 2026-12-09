use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use base64::Engine as _;
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, SanType, PKCS_ECDSA_P256_SHA256,
};
use rustls::ServerConfig;
use rustls_pki_types::pem::PemObject as _;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use time::{Duration, OffsetDateTime};

#[derive(Clone)]
pub struct LocalTlsBundle {
    pub server_config: Arc<ServerConfig>,
    pub ca_der: Vec<u8>,
    pub ca_pem: String,
    pub ios_mobileconfig_xml: String,
}

fn certs_dir() -> Result<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA")
        .map(|p| PathBuf::from(p).join("Pulsyx"))
        .ok_or_else(|| anyhow::anyhow!("APPDATA environment variable is not set"))?;

    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|dir| dir.join("pulsyx"))
        .ok_or_else(|| anyhow::anyhow!("HOME environment variable is not set"))?;

    Ok(base.join("certs"))
}

pub fn load_or_create_local_tls(san_ips: &[IpAddr]) -> Result<LocalTlsBundle> {
    let dir = certs_dir()?;
    build_local_tls_in_dir(&dir, san_ips)
}

fn format_uuid_from_seed(seed: u64, salt: u64) -> String {
    let hi = splitmix64(seed ^ salt);
    let lo = splitmix64(seed.wrapping_add(salt.wrapping_mul(0x9E37_79B9_7F4A_7C15)));
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&hi.to_be_bytes());
    b[8..].copy_from_slice(&lo.to_be_bytes());
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        h ^= u64::from(byte);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn build_ios_mobileconfig(ca_der: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(ca_der);
    let mut wrapped = String::with_capacity(b64.len() + b64.len() / 64 + 16);
    for chunk in b64.as_bytes().chunks(64) {
        if let Ok(s) = std::str::from_utf8(chunk) {
            wrapped.push_str("\t\t\t\t");
            wrapped.push_str(s);
            wrapped.push('\n');
        }
    }
    let seed = fnv1a_64(ca_der);
    let profile_uuid = format_uuid_from_seed(seed, 1);
    let cert_uuid = format_uuid_from_seed(seed, 2);

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>PayloadContent</key>
	<array>
		<dict>
			<key>PayloadCertificateFileName</key>
			<string>pulsyx-local-ca.cer</string>
			<key>PayloadContent</key>
			<data>
{wrapped}			</data>
			<key>PayloadDescription</key>
			<string>Adds the Pulsyx Local CA root certificate so iOS Safari can stream Opus audio over Local Wi-Fi HTTPS.</string>
			<key>PayloadDisplayName</key>
			<string>Pulsyx Local CA</string>
			<key>PayloadIdentifier</key>
			<string>com.pulsyx.localca.cert.{cert_uuid}</string>
			<key>PayloadType</key>
			<string>com.apple.security.pkcs1</string>
			<key>PayloadUUID</key>
			<string>{cert_uuid}</string>
			<key>PayloadVersion</key>
			<integer>1</integer>
		</dict>
	</array>
	<key>PayloadDescription</key>
	<string>Enables Local Wi-Fi HTTPS (AudioWorklet + Opus + PulsyxUDP) for Pulsyx audio streaming.</string>
	<key>PayloadDisplayName</key>
	<string>Pulsyx Local HTTPS Certificate</string>
	<key>PayloadIdentifier</key>
	<string>com.pulsyx.localca.profile.{profile_uuid}</string>
	<key>PayloadOrganization</key>
	<string>Pulsyx</string>
	<key>PayloadRemovalDisallowed</key>
	<false/>
	<key>PayloadType</key>
	<string>Configuration</string>
	<key>PayloadUUID</key>
	<string>{profile_uuid}</string>
	<key>PayloadVersion</key>
	<integer>1</integer>
</dict>
</plist>
"#
    )
}

fn load_or_create_ca(
    dir: &Path,
) -> Result<(Vec<u8>, String, Issuer<'static, KeyPair>)> {
    let ca_cert_path = dir.join("ca-cert.pem");
    let ca_key_path = dir.join("ca-key.pem");

    if let (Ok(ca_pem), Ok(key_pem)) = (
        std::fs::read_to_string(&ca_cert_path),
        std::fs::read_to_string(&ca_key_path),
    ) {
        if let (Ok(ca_der_pki), Ok(ca_key)) = (
            CertificateDer::from_pem_slice(ca_pem.as_bytes()),
            KeyPair::from_pem(&key_pem),
        ) {
            if let Ok(issuer) = Issuer::from_ca_cert_pem(&ca_pem, ca_key) {
                return Ok((ca_der_pki.as_ref().to_vec(), ca_pem, issuer));
            }
        }
    }

    std::fs::create_dir_all(dir)
        .with_context(|| format!("failed to create certificate directory {}", dir.display()))?;

    let mut ca_params =
        CertificateParams::new(Vec::new()).context("failed to init CA params")?;
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(DnType::OrganizationName, "Pulsyx");
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "Pulsyx Local CA");
    ca_params.key_usages.push(KeyUsagePurpose::DigitalSignature);
    ca_params.key_usages.push(KeyUsagePurpose::KeyCertSign);
    ca_params.key_usages.push(KeyUsagePurpose::CrlSign);

    let now = OffsetDateTime::now_utc();
    ca_params.not_before = now - Duration::days(1);
    ca_params.not_after = now + Duration::days(3650);

    let ca_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .context("failed to generate CA keypair")?;
    let ca_cert = ca_params
        .self_signed(&ca_key)
        .context("failed to self-sign Pulsyx Local CA")?;

    let ca_der = ca_cert.der().as_ref().to_vec();
    let ca_pem = ca_cert.pem();
    let key_pem = ca_key.serialize_pem();

    std::fs::write(&ca_cert_path, &ca_pem)
        .with_context(|| format!("failed to write {}", ca_cert_path.display()))?;
    std::fs::write(&ca_key_path, &key_pem)
        .with_context(|| format!("failed to write {}", ca_key_path.display()))?;

    let issuer = Issuer::new(ca_params, ca_key);
    Ok((ca_der, ca_pem, issuer))
}

pub fn build_local_tls_in_dir(dir: &Path, san_ips: &[IpAddr]) -> Result<LocalTlsBundle> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    let (ca_der, ca_pem, issuer) = load_or_create_ca(dir)?;

    let mut dedup_ips: Vec<IpAddr> = Vec::new();
    for &ip in san_ips {
        if !ip.is_unspecified() && !dedup_ips.contains(&ip) {
            dedup_ips.push(ip);
        }
    }
    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    if !dedup_ips.contains(&loopback) {
        dedup_ips.push(loopback);
    }

    let primary_cn = dedup_ips
        .first()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "127.0.0.1".to_string());

    let mut leaf_params =
        CertificateParams::new(Vec::new()).context("failed to init leaf params")?;
    leaf_params.is_ca = IsCa::NoCa;
    for ip in &dedup_ips {
        leaf_params.subject_alt_names.push(SanType::IpAddress(*ip));
    }
    leaf_params
        .distinguished_name
        .push(DnType::CommonName, primary_cn);
    leaf_params.use_authority_key_identifier_extension = true;
    leaf_params
        .key_usages
        .push(KeyUsagePurpose::DigitalSignature);
    leaf_params
        .extended_key_usages
        .push(ExtendedKeyUsagePurpose::ServerAuth);

    // Keep leaf validity <= 365 days so iOS Safari accepts it (Apple 398-day max limit).
    let now = OffsetDateTime::now_utc();
    leaf_params.not_before = now - Duration::days(1);
    leaf_params.not_after = now + Duration::days(365);

    let leaf_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .context("failed to generate leaf keypair")?;
    let leaf_cert = leaf_params
        .signed_by(&leaf_key, &issuer)
        .context("failed to sign local TLS leaf certificate")?;

    let cert_chain = vec![
        leaf_cert.der().clone(),
        CertificateDer::from(ca_der.clone()),
    ];
    let key_der = PrivateKeyDer::try_from(leaf_key.serialize_der())
        .map_err(|e| anyhow::anyhow!("invalid generated private key DER: {e}"))?;

    let mut server_config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(cert_chain, key_der)
        .context("failed to build rustls ServerConfig")?;
    server_config.alpn_protocols = vec![b"http/1.1".to_vec()];

    let ios_mobileconfig_xml = build_ios_mobileconfig(&ca_der);

    Ok(LocalTlsBundle {
        server_config: Arc::new(server_config),
        ca_der,
        ca_pem,
        ios_mobileconfig_xml,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "pulsyx-tls-test-{name}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn local_ca_persists_across_calls_and_signs_new_lan_ips() {
        let dir = temp_test_dir("persist");
        let _ = std::fs::remove_dir_all(&dir);

        let b1 = build_local_tls_in_dir(&dir, &[IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50))])
            .expect("first local TLS generation");
        let b2 = build_local_tls_in_dir(&dir, &[IpAddr::V4(Ipv4Addr::new(10, 0, 0, 25))])
            .expect("second local TLS generation");

        assert_eq!(b1.ca_der, b2.ca_der, "CA certificate must persist across runs");
        assert_eq!(b1.ca_pem, b2.ca_pem);
        assert!(b2.ios_mobileconfig_xml.contains("com.apple.security.pkcs1"));
        assert!(b2.ios_mobileconfig_xml.contains("Pulsyx Local CA"));

        let b64 = base64::engine::general_purpose::STANDARD.encode(&b2.ca_der);
        let stripped_xml = b2.ios_mobileconfig_xml.replace(['\t', '\n', '\r', ' '], "");
        assert!(stripped_xml.contains(&b64));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
