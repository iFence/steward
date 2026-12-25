# Plugin Publisher And Marketplace Operations

> Status: PDX-4 and the local P0-3 publisher-onboarding control plane are
> implemented. Publisher applications, DNS TXT domain challenges, offline-root
> certificate issuance and renewal, release-key recovery, certificate revocation,
> plugin-ID ownership transfer, quarantine, root-signed revocation responses,
> release admission reports, and operator audit records are available through
> `steward-plugin`. Package submission, automated admission/quarantine, manual
> approval or rejection, publication, withdrawal, and certificate-expiry alerts
> are also available through the local control plane. A hosted self-service
> portal, separate contact verification, dispute workflow, and hosted submission
> frontend remain future work.
> Public launch remains conditioned on independent publisher evidence and
> clean-Windows-VM acceptance recorded in
> [plugin-public-admission.md](plugin-public-admission.md).

## Operating Roles

Public admission separates package trust from publishing authority.

| Role | Responsibility |
| --- | --- |
| Publisher | Owns plugin code and release keys, provides support contacts, and reports compromise or ownership changes |
| Marketplace operator | Registers publishers, verifies domain and contact evidence, rotates or suspends publisher state, and reviews release reports |
| Security incident commander | Opens quarantine incidents, coordinates root revocation, and decides when a quarantine can be released |
| Root custodian | Holds the offline NSH root key and signs revocation sequences after an independent incident decision |

One person may fill more than one role during an early beta, but a public
incident must record both the operator and the root-signing decision. Root
private keys and release private keys are never stored in the Steward data
directory or committed to the repository.

## Publisher Registration

Registration uses a package signed by the requested release key and certified
by a configured NSH trust root. The package proves key ownership; the operator
is still responsible for verifying the publisher's contact information and
claimed domains.

```powershell
steward-plugin publisher register .\publisher-release.zip `
  --id acme.plugins `
  --name "Acme Plugins" `
  --contact "plugins@acme.example" `
  --domain acme.example `
  --operator "ops:alice"
```

The publisher ID is an account identifier. The NSH release-key ID is the
cryptographic publishing identity. A release key cannot be assigned to two
publisher accounts.

Publisher state is stored in `<data-dir>/plugin-operations.json`. Public
marketplace synchronization only indexes a package when its release key belongs
to an active publisher, has `active` key status, and is authorized for the
plugin ID. Local marketplace synchronization remains available for development
and manual review.

## External Publisher Onboarding

The local onboarding flow lets an external publisher obtain a production
certificate without first producing a package that already carries a
production certificate. The publisher supplies only its release public key.
The signing private key and offline root private key are never copied into
Steward state.

1. Create a publisher application with one or more claimed domains and the
   exact app IDs or `prefix.*` patterns the release key needs:

   ```powershell
   steward-plugin publisher apply `
     --id acme.plugins `
     --name "Acme Plugins" `
     --contact "plugins@acme.example" `
     --public-key .\release.public `
     --domain acme.example `
     --app com.acme.tools
   ```

2. Read the generated DNS TXT value from the application. Publish that exact
   value at the claimed domain, then have an operator verify it:

   ```powershell
   steward-plugin publisher application <application-id> --json
   steward-plugin publisher verify <application-id> `
     --domain acme.example `
     --txt "steward-verification=<value-from-application>" `
     --operator "marketplace:alice"
   ```

   Every claimed domain must be verified. Applications expire after 30 days.
   An operator can reject an application with
   `publisher reject <application-id> --operator <identity> --reason <text>`.

3. After review, the root custodian runs certificate issuance on an offline
   environment. The root key path must be outside the Steward data directory,
   and its public key must match a configured trust root:

   ```powershell
   steward-plugin publisher issue <application-id> .\acme-release.json `
     --root-key .\offline-root.secret `
     --days 365 `
     --operator "root-custodian:dave"
   ```

   The command writes the NSH certificate JSON, activates the publisher and
   release key, and records the certificate fingerprint in the audit chain.
   Certificate validity is limited to 397 days.

Exact app IDs in a certificate are claimed automatically when no owner exists.
Wildcard patterns do not claim IDs implicitly; use `publisher claim-plugin`
after review when an exact ownership record is required.

## Certificate Renewal And Revocation

Renew the active certificate for a publisher without repeating domain
verification:

```powershell
steward-plugin publisher renew acme.plugins .\acme-release-2027.json `
  --root-key .\offline-root.secret `
  --days 365 `
  --operator "marketplace:alice" `
  --reason "annual certificate renewal"
```

The prior certificate remains cryptographically valid for packages already
signed inside its window, but its control-plane state becomes `superseded`.

Certificate revocation is a key-level response because NSH package revocation
identifies release keys, not individual certificate JSON files:

```powershell
steward-plugin publisher revoke-certificate <fingerprint> `
  --operator "security:bob" `
  --reason "INC-2026-031 release key compromise"
```

This immediately suspends the publisher and revokes its key in the publishing
control plane. Users receive local package protection only after a root-signed
NSH revocation list is distributed and applied.

To recover after a lost or compromised release key, submit a recovery
application with a new public key and `--recovery`, complete domain
verification, and issue the certificate through the same offline-root path:

```powershell
steward-plugin publisher apply `
  --id acme.plugins `
  --name "Acme Plugins" `
  --contact "plugins@acme.example" `
  --public-key .\release-recovery.public `
  --domain acme.example `
  --app com.acme.tools `
  --recovery
```

Recovery revokes all earlier keys for that publisher and marks their
certificates `revoked`.

## Plugin ID Ownership

An active publisher with a certificate covering the plugin ID can claim it:

```powershell
steward-plugin publisher claim-plugin acme.plugins com.acme.tools `
  --operator "marketplace:alice"
```

Ownership transfer is operator-mediated and requires the destination publisher
to have an active certificate covering the plugin ID:

```powershell
steward-plugin publisher transfer-plugin com.acme.tools `
  --from acme.plugins `
  --to new-owner.plugins `
  --operator "marketplace:alice" `
  --reason "approved ownership transfer; dispute case OWN-2026-007"
```

`publisher ownership <plugin-id> --json` returns the complete transfer history.
Public marketplace synchronization and resolution reject a package whose
release key does not belong to the current active plugin owner.

An ownership challenge is recorded without changing the active owner. The
claimant must be an active publisher whose certificate covers the plugin ID:

```powershell
steward-plugin publisher dispute-plugin com.acme.tools `
  --claimant new-owner.plugins `
  --operator "marketplace:alice" `
  --reason "trademark and source-transfer evidence submitted"
```

An operator resolves the case by retaining the current owner or transferring
the ID. The transfer path rechecks the claimant's active certificate and writes
both the dispute decision and plugin ownership transfer to the audit chain:

```powershell
steward-plugin publisher resolve-dispute <dispute-id> `
  --decision transfer `
  --operator "marketplace:alice" `
  --reason "claim evidence accepted"
```

Use `--decision owner-retained`, `reject-dispute`, `publisher disputes`, and
`publisher dispute <dispute-id>` for the remaining outcomes and inspection.
Only one ownership dispute can be open per plugin ID. A hosted evidence portal,
response deadline, and cross-organization notification remain future work.

## Package Submission And Publication

Package submission requires an active publisher, an active release key, and an
active owner for the package's plugin ID. The source ZIP or two-file directory
is normalized, inspected, and frozen under
`<data-dir>/publisher-submissions/<submission-id>/plugin.zip`.

```powershell
steward-plugin publisher submit .\com.acme.tools-1.2.0.zip `
  --operator "publisher:acme"
```

Submission runs the same public admission policy used by
`marketplace sync --public`. Accepted packages enter `awaiting_review`.
Packages with missing signature/trust identity are rejected before a submission
is created. Policy, capability, schema, or active-quarantine findings place the
submission in `quarantined` state with stable blocker text.

```powershell
steward-plugin publisher submissions --json
steward-plugin publisher submission <submission-id> --json
```

An operator can approve an `awaiting_review` package for publication or reject
any unpublished submission. A package with automatic blockers must be fixed and
resubmitted, or rejected; approval is not a policy override. Approval also does
not bypass a current marketplace quarantine.

```powershell
steward-plugin publisher approve-submission <submission-id> `
  --operator "marketplace:alice" `
  --reason "reviewed capability increase and release notes"

steward-plugin publisher reject-submission <submission-id> `
  --operator "marketplace:alice" `
  --reason "missing minHostVersion"
```

Publication copies the frozen artifact into the local marketplace package
directory, revalidates that the package bytes, publisher, ownership, and
quarantine state are unchanged, synchronizes the public index, and verifies the
expected entry is present:

```powershell
steward-plugin publisher publish-submission <submission-id> `
  --operator "marketplace:alice"
```

A published submission can be withdrawn. The marketplace artifact is removed,
the index is regenerated, and the immutable submission copy remains for audit
and recovery:

```powershell
steward-plugin publisher withdraw-submission <submission-id> `
  --operator "marketplace:alice" `
  --reason "release withdrawn after a documentation defect"
```

Submission creation, approval, rejection, publication, and withdrawal are all
recorded in the operator audit chain.

## Certificate Expiry Alerts

The local control plane reports active publisher certificates that expire
within a selected window:

```powershell
steward-plugin publisher certificate-alerts --days 30
steward-plugin publisher certificate-alerts --days 90 --json
```

Expired certificates are reported as `expired`. Automated renewal cannot run
without access to the offline root key; the alert path is intended to trigger
the root-custodian renewal workflow before expiry.

## Key Rotation And Recovery

Scheduled rotation retires the current key and activates a new key from a
package that passes signature, trust, host-version, archive, and capability
policy checks:

```powershell
steward-plugin publisher rotate acme.plugins `
  --package .\publisher-next-key.zip `
  --operator "ops:alice" `
  --reason "scheduled annual rotation"
```

If a release key is compromised, use recovery mode. All older, non-revoked keys
for that publisher are revoked and the replacement key becomes active:

```powershell
steward-plugin publisher rotate acme.plugins `
  --package .\publisher-recovery-key.zip `
  --operator "security:bob" `
  --reason "INC-2026-014 release key compromise" `
  --recovery
```

A single key can also be revoked without changing unrelated publishers:

```powershell
steward-plugin publisher revoke-key acme.plugins `
  --key-id <release-key-id> `
  --operator "security:bob" `
  --reason "retired key compromised"
```

The old package remains a valid signed artifact, but its key no longer
authorizes new public marketplace entries. Users only gain local revocation
protection after the corresponding root-signed NSH revocation list is
distributed and applied.

Inspect the current registry and tamper-evident audit chain with:

```powershell
steward-plugin publisher list
steward-plugin publisher show acme.plugins --json
steward-plugin publisher audit --json
```

Audit records are sequential and hash-chained. Loading the operations state
validates every record's sequence, previous hash, and content hash. The file is
atomic but is not a remote write-once store; a hosted deployment must place it
on a backed-up volume with access restricted to the operations service.

## Public Marketplace Quarantine

Quarantine prevents a target from entering or resolving through the public
marketplace. Exactly one selector is accepted per incident record.

```powershell
# Exact signed-package hash
steward-plugin marketplace quarantine `
  --package-sha256 <sha256> `
  --reason "malicious update reported by users" `
  --operator "incident:carol" `
  --incident "INC-2026-021"

# All versions, or one version, of a plugin ID
steward-plugin marketplace quarantine `
  --plugin-id com.acme.plugin `
  --version 2.1.0 `
  --reason "security review failed" `
  --operator "incident:carol"

# All packages from one release key or publisher
steward-plugin marketplace quarantine `
  --publisher-id acme.plugins `
  --reason "publisher account takeover under investigation" `
  --operator "incident:carol"
```

Every public synchronization and marketplace resolution rechecks active
quarantines. A stale index therefore cannot bypass quarantine. List and release
records with:

```powershell
steward-plugin marketplace quarantines --json
steward-plugin marketplace release-quarantine <quarantine-id> `
  --operator "incident:carol" `
  --reason "false positive confirmed with publisher and reporter"
```

Release does not erase the original incident or audit record.

## Root-Signed Revocation Response

Quarantine is a marketplace control. Root-signed NSH revocation removes local
trust and is the response for compromised publishers or known-bad packages:

```powershell
steward-plugin marketplace revoke-quarantine <quarantine-id> `
  .\revocations-2.json `
  --root-key .\offline-root.secret `
  --previous .\revocations-1.json `
  --sequence 2 `
  --operator "root-custodian:dave"
```

Package and plugin targets add exact package hashes. Release-key and publisher
targets add release-key IDs. The resulting JSON is validated by NSH before
application:

```powershell
steward-plugin revoke apply .\revocations-2.json
```

The root custodian signs after the incident commander records the scope and
reason. Publish the new sequence through the update channel, keep the prior
sequence for rollback auditing, and never reuse a sequence number.

## Release Review Evidence

Public release review writes a machine-readable admission report for every
archive:

```powershell
steward-plugin review .\plugin-2.1.0.zip `
  --previous .\plugin-2.0.0.zip `
  --output .\admission\plugin-2.1.0.json
```

The report records the policy version, package and publisher identities, host
API requirement, every stable admission check, capability groups, and added or
removed declarations compared with the previous release. Reviewers must
justify newly added sensitive declarations in the public release notes.

`scripts/check-plugin-policies.ps1 -PublicAdmission` writes reports under
`target/plugins/admission` and computes deltas between consecutive builds of
each plugin. The plugin release workflow uploads the current report beside its
immutable release assets; the catalog pipeline performs the cross-release
capability-delta review against the last admitted version.

## Support And Incidents

- Supported app and plugin versions, response targets, and the same-user
  security boundary are in [plugin-support-policy.md](plugin-support-policy.md).
- Vulnerabilities are reported through the private process in
  [SECURITY.md](../SECURITY.md), not through public issue details.
- Publishers may dispute an admission or quarantine decision with the incident
  reference, package hash, reproduction details, and requested remedy. The
  incident commander records the decision and releases or narrows quarantine
  when evidence supports it.
- User support may request plugin ID, version, publisher key ID, package hash,
  stable admission code, and support diagnostics. Request bodies, clipboard
  contents, file contents, environment secrets, and plugin-private storage are
  not collected.

## Clean-VM Acceptance

The clean-VM operator must record evidence for production-signed install,
update, crash containment, rollback, quarantine, root revocation, reinstall,
and uninstall. The lifecycle scripts provide local coverage, but they do not
replace an isolated Windows VM with a fresh user profile and production trust
root. Until that evidence exists, the public marketplace remains disabled.
