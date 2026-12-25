use anyhow::{Context as _, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

pub(crate) const MAX_SIGNATURE_BYTES: u64 = 64 * 1024;
const SIGNATURE_SCHEMA_VERSION: u16 = 1;
const SIGNATURE_CONTEXT: &[u8] = b"steward-plugin-catalog-v1\0";
const MAX_SIGNATURES: usize = 8;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CatalogSignatureDocument {
    schema_version: u16,
    signatures: Vec<CatalogSignature>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CatalogSignature {
    key_id: String,
    signature: String,
}

pub(crate) fn verify(
    catalog_bytes: &[u8],
    signature_bytes: &[u8],
    trust_roots: &[String],
) -> Result<()> {
    if trust_roots.is_empty() {
        anyhow::bail!("remote catalog signature verification has no trust roots");
    }
    if signature_bytes.len() as u64 > MAX_SIGNATURE_BYTES {
        anyhow::bail!("remote marketplace catalog signature exceeds the size limit");
    }
    let roots = trust_roots
        .iter()
        .map(|root| parse_public_key(root).context("parse catalog trust root"))
        .collect::<Result<Vec<_>>>()?;
    let document: CatalogSignatureDocument = serde_json::from_slice(signature_bytes)
        .context("parse remote marketplace catalog signature")?;
    if document.schema_version != SIGNATURE_SCHEMA_VERSION {
        anyhow::bail!(
            "remote marketplace catalog signature schema {} is unsupported; expected {}",
            document.schema_version,
            SIGNATURE_SCHEMA_VERSION
        );
    }
    if document.signatures.is_empty() || document.signatures.len() > MAX_SIGNATURES {
        anyhow::bail!(
            "remote marketplace catalog signature document must contain 1 to {MAX_SIGNATURES} signatures"
        );
    }

    let mut signed_message =
        Vec::with_capacity(SIGNATURE_CONTEXT.len().saturating_add(catalog_bytes.len()));
    signed_message.extend_from_slice(SIGNATURE_CONTEXT);
    signed_message.extend_from_slice(catalog_bytes);

    for signature in document.signatures {
        let Some((_key_id, verifying_key)) = roots
            .iter()
            .find(|(root_id, _)| root_id.eq_ignore_ascii_case(&signature.key_id))
        else {
            continue;
        };
        let Ok(signature) = BASE64.decode(signature.signature.trim()) else {
            continue;
        };
        let Ok(signature) = Signature::from_slice(&signature) else {
            continue;
        };
        if verifying_key
            .verify_strict(&signed_message, &signature)
            .is_ok()
        {
            return Ok(());
        }
    }
    anyhow::bail!("remote marketplace catalog has no valid signature from a trusted key")
}

fn parse_public_key(value: &str) -> Result<(String, VerifyingKey)> {
    let bytes = BASE64
        .decode(value.trim())
        .context("catalog trust root is not base64")?;
    let bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("catalog trust root must decode to 32 bytes"))?;
    let verifying_key =
        VerifyingKey::from_bytes(&bytes).context("catalog trust root is not Ed25519")?;
    let digest = Sha256::digest(bytes);
    let key_id = digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((key_id, verifying_key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer as _, SigningKey};
    use std::collections::BTreeSet;

    fn signed_catalog(catalog: &[u8], seed: u8) -> (String, Vec<u8>) {
        let signing_key = SigningKey::from_bytes(&[seed; 32]);
        let root = BASE64.encode(signing_key.verifying_key().to_bytes());
        let mut message = SIGNATURE_CONTEXT.to_vec();
        message.extend_from_slice(catalog);
        let signature = signing_key.sign(&message).to_bytes();
        let key_id = parse_public_key(&root).unwrap().0;
        let document = serde_json::json!({
            "schemaVersion": 1,
            "signatures": [{
                "keyId": key_id,
                "signature": BASE64.encode(signature),
            }]
        });
        (root, serde_json::to_vec(&document).unwrap())
    }

    #[test]
    fn exact_catalog_bytes_require_a_pinned_key() {
        let catalog = br#"{"schemaVersion":1,"generatedAt":"2026-12-25","entries":[]}"#;
        let (root, signature) = signed_catalog(catalog, 7);
        verify(catalog, &signature, std::slice::from_ref(&root)).unwrap();

        let mut changed = catalog.to_vec();
        changed.push(b' ');
        let unrelated = BASE64.encode([9_u8; 32]);
        assert!(verify(&changed, &signature, &[unrelated]).is_err());
        assert!(verify(&changed, &signature, &[]).is_err());
    }

    #[test]
    fn key_rotation_accepts_either_pinned_key() {
        let catalog = br#"{"schemaVersion":1,"entries":[]}"#;
        let (old_root, old_signature) = signed_catalog(catalog, 11);
        let (new_root, new_signature) = signed_catalog(catalog, 12);
        let roots = vec![old_root, new_root];
        verify(catalog, &old_signature, &roots).unwrap();
        verify(catalog, &new_signature, &roots).unwrap();
        assert!(verify(catalog, &new_signature, &roots[..1]).is_err());
    }

    #[test]
    fn committed_catalog_trust_roots_are_valid_and_unique() {
        let roots: Vec<String> = serde_json::from_str(include_str!(
            "../../../assets/plugins/catalog-trust-roots.json"
        ))
        .unwrap();
        let mut key_ids = BTreeSet::new();
        for root in &roots {
            let (key_id, _) = parse_public_key(root).unwrap();
            assert!(key_ids.insert(key_id), "duplicate catalog trust root");
        }
    }
}
