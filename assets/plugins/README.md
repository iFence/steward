# Plugin Catalog Trust Roots

`catalog-trust-roots.json` pins the raw 32-byte Ed25519 public keys that may
authenticate remote marketplace catalogs. Values are standard base64 strings.
The list may contain multiple keys during planned rotation.

The committed list pins the production catalog key ID `d2aed5b5dd913e51`.
During rotation, add the next public key before publishing signatures from the
new key, then remove the retired key only after all supported clients have
updated. Never remove the only key while a production client build still uses
it.

`scripts/sign-catalog.mjs` signs exact catalog bytes with a domain-separated
Ed25519 key and prints no key material by default. Repeat `--key` to emit
rotation signatures for up to eight pinned keys. `--print-public-key` is
intended only for provisioning a new public trust root from an isolated signing
environment. The matching private seed lives only in the catalog repository's
`STEWARD_PLUGIN_CATALOG_SIGNING_KEY` Actions Secret.
