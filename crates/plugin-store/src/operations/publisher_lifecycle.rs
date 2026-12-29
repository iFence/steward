//! Publisher application, package submission, ownership, and dispute workflows.

use super::*;

pub(crate) fn create_publisher_application(
    store: &PluginStore,
    request: PublisherApplicationRequest,
) -> Result<PublisherApplicationRecord> {
    validate_publisher_application_request(&request)?;
    let public_key =
        PublicKey::from_base64(request.public_key.trim()).context("parse publisher public key")?;
    let key_id = public_key.id();
    let mut state = load(store)?;
    let existing_publisher = state.publishers.get(&request.publisher_id);
    if request.recovery {
        let publisher = existing_publisher.with_context(|| {
            format!(
                "publisher '{}' must already be registered before key recovery",
                request.publisher_id
            )
        })?;
        if publisher.status == PublisherStatus::Revoked {
            anyhow::bail!(
                "publisher '{}' is permanently revoked and cannot recover a key",
                request.publisher_id
            );
        }
        if publisher.keys.iter().any(|key| key.key_id == key_id) {
            anyhow::bail!(
                "recovery key '{key_id}' is already registered to publisher '{}'",
                request.publisher_id
            );
        }
    } else {
        if existing_publisher.is_some() {
            anyhow::bail!(
                "publisher '{}' already exists; use certificate renewal or key recovery",
                request.publisher_id
            );
        }
    }
    if let Some(existing) = publisher_for_key(&state, &key_id) {
        if existing.id != request.publisher_id {
            anyhow::bail!(
                "release key '{key_id}' is already registered to publisher '{}'",
                existing.id
            );
        }
    }

    let now = unix_seconds();
    let id = format!("publisher-app-{now}-{}", crate::unique_suffix());
    let domains = normalize_domains(request.domains.clone())?;
    let domains = domains
        .into_iter()
        .map(|domain| {
            let dns_txt = domain_challenge(&id, &request.publisher_id, &key_id, &domain);
            PublisherDomainChallenge {
                domain,
                dns_txt,
                verified_at: None,
            }
        })
        .collect();
    let application = PublisherApplicationRecord {
        id: id.clone(),
        publisher_id: request.publisher_id.clone(),
        display_name: request.display_name.trim().to_owned(),
        contact: request.contact.trim().to_owned(),
        public_key: public_key.to_base64(),
        key_id,
        app_patterns: normalize_app_patterns(request.app_patterns)?,
        recovery: request.recovery,
        status: PublisherApplicationStatus::PendingVerification,
        domains,
        created_at: now,
        updated_at: now,
        issued_at: None,
        rejection_reason: None,
    };
    state
        .publisher_applications
        .insert(id.clone(), application.clone());
    append_audit(
        &mut state,
        &request.contact,
        "publisher_application_created",
        &id,
        &format!(
            "publisher {} requested {} certificate for key {}",
            request.publisher_id,
            if request.recovery { "recovery" } else { "new" },
            application.key_id
        ),
    );
    save(store, &state)?;
    Ok(application)
}

pub(crate) fn verify_publisher_domain(
    store: &PluginStore,
    application_id: &str,
    domain: &str,
    dns_txt: &str,
    actor: &str,
) -> Result<PublisherApplicationRecord> {
    validate_actor(actor)?;
    let domain = normalize_domain(domain)?;
    let mut state = load(store)?;
    let application = state
        .publisher_applications
        .get_mut(application_id)
        .with_context(|| format!("publisher application '{application_id}' does not exist"))?;
    if matches!(
        application.status,
        PublisherApplicationStatus::Issued | PublisherApplicationStatus::Rejected
    ) {
        anyhow::bail!(
            "publisher application '{application_id}' is already {}",
            application_status_name(application.status)
        );
    }
    ensure_application_age(application)?;
    let challenge = application
        .domains
        .iter_mut()
        .find(|challenge| challenge.domain == domain)
        .with_context(|| {
            format!("domain '{domain}' is not part of publisher application '{application_id}'")
        })?;
    if dns_txt.trim() != challenge.dns_txt {
        anyhow::bail!("DNS TXT proof for '{domain}' does not match the application challenge");
    }
    let now = unix_seconds();
    challenge.verified_at.get_or_insert(now);
    application.updated_at = now;
    if application
        .domains
        .iter()
        .all(|challenge| challenge.verified_at.is_some())
    {
        application.status = PublisherApplicationStatus::ReadyForReview;
    }
    let application = application.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_domain_verified",
        application_id,
        &format!("verified DNS TXT control of {domain}"),
    );
    save(store, &state)?;
    Ok(application)
}

pub(crate) fn reject_publisher_application(
    store: &PluginStore,
    application_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherApplicationRecord> {
    validate_actor(actor)?;
    validate_reason("application rejection reason", reason)?;
    let mut state = load(store)?;
    let application = state
        .publisher_applications
        .get_mut(application_id)
        .with_context(|| format!("publisher application '{application_id}' does not exist"))?;
    if application.status == PublisherApplicationStatus::Issued {
        anyhow::bail!("publisher application '{application_id}' has already issued a certificate");
    }
    let now = unix_seconds();
    application.status = PublisherApplicationStatus::Rejected;
    application.updated_at = now;
    application.rejection_reason = Some(reason.trim().to_owned());
    let application = application.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_application_rejected",
        application_id,
        reason,
    );
    save(store, &state)?;
    Ok(application)
}

pub(crate) fn issue_publisher_certificate(
    store: &PluginStore,
    application_id: &str,
    root_key_path: &Path,
    days: u64,
    output: &Path,
    actor: &str,
) -> Result<IssuedPublisherCertificate> {
    validate_actor(actor)?;
    validate_certificate_validity(days)?;
    let root = load_offline_root(store, root_key_path)?;
    ensure_certificate_output_is_not_root(root_key_path, output)?;
    let mut state = load(store)?;
    let application = state
        .publisher_applications
        .get(application_id)
        .cloned()
        .with_context(|| format!("publisher application '{application_id}' does not exist"))?;
    if application.status != PublisherApplicationStatus::ReadyForReview {
        anyhow::bail!(
            "publisher application '{application_id}' is {}, not ready for certificate issuance",
            application_status_name(application.status)
        );
    }
    ensure_application_age(&application)?;
    if application
        .domains
        .iter()
        .any(|challenge| challenge.verified_at.is_none())
    {
        anyhow::bail!("every publisher domain must be verified before certificate issuance");
    }
    let public_key =
        PublicKey::from_base64(&application.public_key).context("parse application public key")?;
    if public_key.id() != application.key_id {
        anyhow::bail!("publisher application key identity changed");
    }
    if let Some(existing) = publisher_for_key(&state, &application.key_id) {
        if existing.id != application.publisher_id {
            anyhow::bail!(
                "release key '{}' is already registered to publisher '{}'",
                application.key_id,
                existing.id
            );
        }
    }
    let existing_publisher = state.publishers.get(&application.publisher_id).cloned();
    if application.recovery {
        let publisher = existing_publisher.as_ref().with_context(|| {
            format!("publisher '{}' is not registered", application.publisher_id)
        })?;
        if publisher.status == PublisherStatus::Revoked {
            anyhow::bail!(
                "publisher '{}' is permanently revoked",
                application.publisher_id
            );
        }
    } else if let Some(publisher) = &existing_publisher {
        if publisher.active_key_id() != Some(application.key_id.as_str()) {
            anyhow::bail!(
                "application key '{}' is not the active key for publisher '{}'; use recovery",
                application.key_id,
                application.publisher_id
            );
        }
    }
    let now = unix_seconds();
    let not_before = now.saturating_sub(300);
    let not_after = now.saturating_add((days * 24 * 60 * 60) as i64);
    let certificate = nsh_package::certify(
        &root,
        &public_key,
        &application.app_patterns,
        u64::try_from(not_before).unwrap_or(0),
        u64::try_from(not_after).unwrap_or(u64::MAX),
    );
    let certificate_json = certificate.to_json();
    let fingerprint = sha256_text(&certificate_json);
    if state.publisher_certificates.contains_key(&fingerprint) {
        anyhow::bail!("certificate fingerprint '{fingerprint}' already exists");
    }
    atomic_write(output, certificate_json.as_bytes())
        .with_context(|| format!("write publisher certificate {}", output.display()))?;

    let reason = if application.recovery {
        Some("release-key recovery".to_owned())
    } else {
        None
    };
    let publisher = apply_issued_key(
        &mut state,
        &application,
        &fingerprint,
        not_after,
        now,
        reason,
    )?;
    state.publisher_certificates.insert(
        fingerprint.clone(),
        PublisherCertificateRecord {
            fingerprint: fingerprint.clone(),
            application_id: application.id.clone(),
            publisher_id: application.publisher_id.clone(),
            key_id: application.key_id.clone(),
            app_patterns: application.app_patterns.clone(),
            domains: application
                .domains
                .iter()
                .map(|item| item.domain.clone())
                .collect(),
            not_before,
            not_after,
            issued_at: now,
            status: PublisherCertificateStatus::Active,
            reason: None,
        },
    );
    let stored_application = state
        .publisher_applications
        .get_mut(application_id)
        .expect("application checked above");
    stored_application.status = PublisherApplicationStatus::Issued;
    stored_application.updated_at = now;
    stored_application.issued_at = Some(now);
    let stored_application = stored_application.clone();
    claim_exact_patterns(
        &mut state,
        &application.publisher_id,
        &application.app_patterns,
        actor,
        &format!("certificate {fingerprint} issued"),
        now,
    );
    append_audit(
        &mut state,
        actor,
        if application.recovery {
            "publisher_certificate_recovered"
        } else {
            "publisher_certificate_issued"
        },
        application_id,
        &format!(
            "issued certificate {fingerprint} for key {} until {not_after}",
            application.key_id
        ),
    );
    save(store, &state)?;
    Ok(IssuedPublisherCertificate {
        application: stored_application,
        publisher,
        certificate: state
            .publisher_certificates
            .get(&fingerprint)
            .expect("certificate inserted above")
            .clone(),
        output: output.to_path_buf(),
    })
}

pub(crate) fn renew_publisher_certificate(
    store: &PluginStore,
    publisher_id: &str,
    root_key_path: &Path,
    days: u64,
    output: &Path,
    actor: &str,
    reason: &str,
) -> Result<IssuedPublisherCertificate> {
    validate_actor(actor)?;
    validate_reason("certificate renewal reason", reason)?;
    validate_certificate_validity(days)?;
    let root = load_offline_root(store, root_key_path)?;
    ensure_certificate_output_is_not_root(root_key_path, output)?;
    let mut state = load(store)?;
    let publisher = state
        .publishers
        .get(publisher_id)
        .cloned()
        .with_context(|| format!("publisher '{publisher_id}' is not registered"))?;
    if publisher.status != PublisherStatus::Active {
        anyhow::bail!("publisher '{publisher_id}' must be active before certificate renewal");
    }
    let key_id = publisher
        .active_key_id()
        .context("publisher has no active release key")?
        .to_owned();
    let previous = state
        .publisher_certificates
        .values()
        .filter(|certificate| {
            certificate.publisher_id == publisher_id
                && certificate.key_id == key_id
                && certificate.status == PublisherCertificateStatus::Active
        })
        .max_by_key(|certificate| certificate.issued_at)
        .cloned()
        .context("publisher has no active certificate to renew")?;
    let public_key = PublicKey::from_base64(
        &state
            .publisher_applications
            .get(&previous.application_id)
            .context("certificate application record is missing")?
            .public_key,
    )
    .context("parse active publisher key")?;
    let now = unix_seconds();
    let not_before = now.saturating_sub(300);
    let mut not_after = now.saturating_add((days * 24 * 60 * 60) as i64);
    let (certificate_json, fingerprint) = loop {
        let certificate = nsh_package::certify(
            &root,
            &public_key,
            &previous.app_patterns,
            u64::try_from(not_before).unwrap_or(0),
            u64::try_from(not_after).unwrap_or(u64::MAX),
        );
        let certificate_json = certificate.to_json();
        let fingerprint = sha256_text(&certificate_json);
        if !state.publisher_certificates.contains_key(&fingerprint) {
            break (certificate_json, fingerprint);
        }
        not_after = not_after.saturating_add(1);
    };
    atomic_write(output, certificate_json.as_bytes())
        .with_context(|| format!("write publisher certificate {}", output.display()))?;
    if let Some(active) = state.publisher_certificates.get_mut(&previous.fingerprint) {
        active.status = PublisherCertificateStatus::Superseded;
        active.reason = Some(format!("renewed as {fingerprint}"));
    }
    let renewal = PublisherCertificateRecord {
        fingerprint: fingerprint.clone(),
        application_id: previous.application_id.clone(),
        publisher_id: publisher_id.to_owned(),
        key_id,
        app_patterns: previous.app_patterns,
        domains: previous.domains,
        not_before,
        not_after,
        issued_at: now,
        status: PublisherCertificateStatus::Active,
        reason: Some(reason.trim().to_owned()),
    };
    state
        .publisher_certificates
        .insert(fingerprint.clone(), renewal.clone());
    append_audit(
        &mut state,
        actor,
        "publisher_certificate_renewed",
        publisher_id,
        &format!(
            "renewed certificate {} as {} until {not_after}: {reason}",
            previous.fingerprint, fingerprint
        ),
    );
    save(store, &state)?;
    Ok(IssuedPublisherCertificate {
        application: state
            .publisher_applications
            .get(&previous.application_id)
            .expect("application checked above")
            .clone(),
        publisher: state
            .publishers
            .get(publisher_id)
            .expect("publisher checked above")
            .clone(),
        certificate: renewal,
        output: output.to_path_buf(),
    })
}

pub(crate) fn revoke_publisher_certificate(
    store: &PluginStore,
    fingerprint: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherCertificateRecord> {
    validate_actor(actor)?;
    validate_reason("certificate revocation reason", reason)?;
    let mut state = load(store)?;
    let certificate = state
        .publisher_certificates
        .get(fingerprint)
        .cloned()
        .with_context(|| format!("publisher certificate '{fingerprint}' does not exist"))?;
    if certificate.status == PublisherCertificateStatus::Revoked {
        anyhow::bail!("publisher certificate '{fingerprint}' is already revoked");
    }
    let now = unix_seconds();
    for record in state.publisher_certificates.values_mut() {
        if record.publisher_id == certificate.publisher_id && record.key_id == certificate.key_id {
            record.status = PublisherCertificateStatus::Revoked;
            record.reason = Some(reason.trim().to_owned());
        }
    }
    let publisher = state
        .publishers
        .get_mut(&certificate.publisher_id)
        .with_context(|| format!("publisher '{}' is not registered", certificate.publisher_id))?;
    let key = publisher
        .keys
        .iter_mut()
        .find(|key| key.key_id == certificate.key_id)
        .context("certificate release key is not registered")?;
    key.status = PublisherKeyStatus::Revoked;
    key.changed_at = now;
    key.reason = Some(reason.trim().to_owned());
    publisher.status = PublisherStatus::Suspended;
    publisher.updated_at = now;
    let record = state
        .publisher_certificates
        .get(fingerprint)
        .expect("certificate checked above")
        .clone();
    append_audit(
        &mut state,
        actor,
        "publisher_certificate_revoked",
        &certificate.publisher_id,
        &format!(
            "revoked certificate {fingerprint} and release key {}: {reason}",
            certificate.key_id
        ),
    );
    save(store, &state)?;
    Ok(record)
}

pub(crate) fn publisher_applications(
    store: &PluginStore,
) -> Result<Vec<PublisherApplicationRecord>> {
    Ok(load(store)?.publisher_applications.into_values().collect())
}

pub(crate) fn publisher_application(
    store: &PluginStore,
    application_id: &str,
) -> Result<PublisherApplicationRecord> {
    load(store)?
        .publisher_applications
        .remove(application_id)
        .with_context(|| format!("publisher application '{application_id}' does not exist"))
}

pub(crate) fn publisher_certificates(
    store: &PluginStore,
) -> Result<Vec<PublisherCertificateRecord>> {
    Ok(load(store)?.publisher_certificates.into_values().collect())
}

pub(crate) fn publisher_certificate_alerts(
    store: &PluginStore,
    warning_days: u64,
) -> Result<Vec<PublisherCertificateAlert>> {
    if warning_days > 3_650 {
        anyhow::bail!("certificate alert window must be at most 3650 days");
    }
    let now = unix_seconds();
    let threshold = now.saturating_add((warning_days * 24 * 60 * 60) as i64);
    let mut alerts = load(store)?
        .publisher_certificates
        .into_values()
        .filter(|certificate| {
            certificate.status == PublisherCertificateStatus::Active
                && certificate.not_after <= threshold
        })
        .map(|certificate| PublisherCertificateAlert {
            days_remaining: (certificate.not_after - now).div_euclid(24 * 60 * 60),
            expired: certificate.not_after < now,
            certificate,
        })
        .collect::<Vec<_>>();
    alerts.sort_by_key(|alert| alert.certificate.not_after);
    Ok(alerts)
}

pub(crate) fn submit_publisher_package(
    store: &PluginStore,
    source: &Path,
    actor: &str,
) -> Result<PublisherSubmissionRecord> {
    validate_actor(actor)?;
    let prepared = archive::prepare_source(source)?;
    let inspection = store.inspect_prepared(&prepared)?;
    if !inspection.signature_valid || !inspection.trusted {
        anyhow::bail!("submission package must have a valid trusted NSH signature");
    }
    let key_id = inspection
        .publisher_key_id
        .as_deref()
        .context("submission package has no publisher identity")?;
    let mut state = load(store)?;
    let publisher_id = submission_publisher_id(&state, key_id, &inspection.app_id)?;
    if state
        .publisher_submissions
        .values()
        .any(|submission| submission.package_sha256 == inspection.package_sha256)
    {
        anyhow::bail!(
            "package {} has already been submitted",
            inspection.package_sha256
        );
    }
    let admission = crate::admission::review(&inspection);
    let mut automatic_blockers = admission
        .checks
        .iter()
        .filter(|check| !check.passed)
        .map(|check| format!("{}: {}", check.code, check.detail))
        .collect::<Vec<_>>();
    if let Some(quarantine) = package_quarantined(store, &inspection)? {
        automatic_blockers.push(format!(
            "active marketplace quarantine '{}': {}",
            quarantine.id, quarantine.reason
        ));
    }
    automatic_blockers.sort();
    automatic_blockers.dedup();

    let now = unix_seconds();
    let id = format!("submission-{now}-{}", crate::unique_suffix());
    let artifact_path = submission_artifact_path(store, &id);
    archive::write_distribution_zip(&prepared, &artifact_path)?;
    let artifact_sha256 = archive::sha256_file(&artifact_path)?;
    let status = if automatic_blockers.is_empty() {
        PublisherSubmissionStatus::AwaitingReview
    } else {
        PublisherSubmissionStatus::Quarantined
    };
    let submission = PublisherSubmissionRecord {
        id: id.clone(),
        publisher_id,
        publisher_key_id: key_id.to_owned(),
        plugin_id: inspection.app_id,
        name: inspection.name,
        version: inspection.version,
        build: inspection.build,
        package_sha256: inspection.package_sha256,
        artifact_sha256,
        status,
        admission,
        automatic_blockers: automatic_blockers.clone(),
        submitted_at: now,
        updated_at: now,
        decided_at: None,
        decision_operator: None,
        decision_reason: None,
        published_at: None,
        published_artifact: None,
    };
    state
        .publisher_submissions
        .insert(id.clone(), submission.clone());
    let detail = if automatic_blockers.is_empty() {
        format!(
            "{} {} passed automated review",
            submission.plugin_id, submission.version
        )
    } else {
        format!(
            "{} {} was quarantined: {}",
            submission.plugin_id,
            submission.version,
            automatic_blockers.join("; ")
        )
    };
    append_audit(
        &mut state,
        actor,
        "publisher_submission_created",
        &id,
        &detail,
    );
    save(store, &state)?;
    Ok(submission)
}

pub(crate) fn publisher_submissions(store: &PluginStore) -> Result<Vec<PublisherSubmissionRecord>> {
    Ok(load(store)?.publisher_submissions.into_values().collect())
}

pub(crate) fn publisher_submission(
    store: &PluginStore,
    submission_id: &str,
) -> Result<PublisherSubmissionRecord> {
    load(store)?
        .publisher_submissions
        .remove(submission_id)
        .with_context(|| format!("publisher submission '{submission_id}' does not exist"))
}

pub(crate) fn approve_publisher_submission(
    store: &PluginStore,
    submission_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherSubmissionRecord> {
    validate_actor(actor)?;
    validate_reason("submission approval reason", reason)?;
    let mut state = load(store)?;
    let current = state
        .publisher_submissions
        .get(submission_id)
        .cloned()
        .with_context(|| format!("publisher submission '{submission_id}' does not exist"))?;
    if current.status != PublisherSubmissionStatus::AwaitingReview {
        if current.status == PublisherSubmissionStatus::Quarantined {
            anyhow::bail!(
                "quarantined publisher submission '{submission_id}' must be fixed and resubmitted, or rejected; automatic blockers are not a manual-policy override"
            );
        }
        anyhow::bail!(
            "publisher submission '{submission_id}' is {}, not awaiting review",
            submission_status_name(current.status)
        );
    }
    let inspection = revalidate_submission(store, &state, &current)?;
    if let Some(quarantine) = package_quarantined(store, &inspection)? {
        anyhow::bail!(
            "publisher submission '{submission_id}' is under marketplace quarantine '{}': {}",
            quarantine.id,
            quarantine.reason
        );
    }
    let now = unix_seconds();
    let submission = state
        .publisher_submissions
        .get_mut(submission_id)
        .expect("submission checked above");
    submission.status = PublisherSubmissionStatus::Approved;
    submission.updated_at = now;
    submission.decided_at = Some(now);
    submission.decision_operator = Some(actor.trim().to_owned());
    submission.decision_reason = Some(reason.trim().to_owned());
    let submission = submission.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_submission_approved",
        submission_id,
        reason,
    );
    save(store, &state)?;
    Ok(submission)
}

pub(crate) fn reject_publisher_submission(
    store: &PluginStore,
    submission_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherSubmissionRecord> {
    validate_actor(actor)?;
    validate_reason("submission rejection reason", reason)?;
    let mut state = load(store)?;
    let submission = state
        .publisher_submissions
        .get_mut(submission_id)
        .with_context(|| format!("publisher submission '{submission_id}' does not exist"))?;
    if matches!(
        submission.status,
        PublisherSubmissionStatus::Published | PublisherSubmissionStatus::Withdrawn
    ) {
        anyhow::bail!("published or withdrawn submission '{submission_id}' cannot be rejected");
    }
    let now = unix_seconds();
    submission.status = PublisherSubmissionStatus::Rejected;
    submission.updated_at = now;
    submission.decided_at = Some(now);
    submission.decision_operator = Some(actor.trim().to_owned());
    submission.decision_reason = Some(reason.trim().to_owned());
    let submission = submission.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_submission_rejected",
        submission_id,
        reason,
    );
    save(store, &state)?;
    Ok(submission)
}

pub(crate) fn publish_publisher_submission(
    store: &PluginStore,
    submission_id: &str,
    actor: &str,
) -> Result<PublishedPublisherSubmission> {
    validate_actor(actor)?;
    let mut state = load(store)?;
    let current = state
        .publisher_submissions
        .get(submission_id)
        .cloned()
        .with_context(|| format!("publisher submission '{submission_id}' does not exist"))?;
    if current.status != PublisherSubmissionStatus::Approved {
        anyhow::bail!(
            "publisher submission '{submission_id}' is {}, not approved",
            submission_status_name(current.status)
        );
    }
    if state.publisher_submissions.values().any(|submission| {
        submission.id != current.id
            && submission.plugin_id == current.plugin_id
            && submission.version == current.version
            && submission.build == current.build
            && submission.status == PublisherSubmissionStatus::Published
    }) {
        anyhow::bail!(
            "another submission already publishes {} {} build {}",
            current.plugin_id,
            current.version,
            current.build
        );
    }
    let inspection = revalidate_submission(store, &state, &current)?;
    if let Some(quarantine) = package_quarantined(store, &inspection)? {
        anyhow::bail!(
            "publisher submission '{submission_id}' is under marketplace quarantine '{}': {}",
            quarantine.id,
            quarantine.reason
        );
    }
    let artifact_filename = format!(
        "{}-{}-{}.zip",
        current.plugin_id, current.build, current.version
    );
    let source = submission_artifact_path(store, submission_id);
    let destination = store
        .marketplace_dir()
        .join("packages")
        .join(&artifact_filename);
    let created_destination = !destination.exists();
    if destination.exists() {
        if archive::sha256_file(&destination)? != current.artifact_sha256 {
            anyhow::bail!(
                "marketplace artifact {} already exists with different bytes",
                destination.display()
            );
        }
    } else {
        archive::atomic_copy_new(&source, &destination)?;
    }
    let sync = store.sync_public_marketplace()?;
    let published = store.marketplace()?.entries.iter().any(|entry| {
        entry.id == current.plugin_id
            && entry.version == current.version
            && entry.package_sha256 == current.package_sha256
            && entry.publisher_key_id == current.publisher_key_id
    });
    if !published {
        if created_destination {
            remove_marketplace_artifact(store, &destination);
        }
        anyhow::bail!(
            "public marketplace synchronization did not admit submission '{submission_id}': {}",
            sync.errors.join("; ")
        );
    }
    state = load(store)?;
    let now = unix_seconds();
    let submission = state
        .publisher_submissions
        .get_mut(submission_id)
        .with_context(|| format!("publisher submission '{submission_id}' disappeared"))?;
    submission.status = PublisherSubmissionStatus::Published;
    submission.updated_at = now;
    submission.published_at = Some(now);
    submission.published_artifact = Some(artifact_filename);
    let submission = submission.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_submission_published",
        submission_id,
        &format!(
            "published {} {} build {}",
            submission.plugin_id, submission.version, submission.build
        ),
    );
    save(store, &state)?;
    Ok(PublishedPublisherSubmission { submission, sync })
}

pub(crate) fn withdraw_publisher_submission(
    store: &PluginStore,
    submission_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PublisherSubmissionRecord> {
    validate_actor(actor)?;
    validate_reason("submission withdrawal reason", reason)?;
    let mut state = load(store)?;
    let current = state
        .publisher_submissions
        .get(submission_id)
        .cloned()
        .with_context(|| format!("publisher submission '{submission_id}' does not exist"))?;
    if current.status != PublisherSubmissionStatus::Published {
        anyhow::bail!(
            "publisher submission '{submission_id}' is {}, not published",
            submission_status_name(current.status)
        );
    }
    let artifact = current
        .published_artifact
        .as_deref()
        .context("published submission has no marketplace artifact")?;
    if !safe_relative_path(Path::new(artifact)) {
        anyhow::bail!("published submission artifact path is unsafe");
    }
    let destination = store.marketplace_dir().join("packages").join(artifact);
    let source = submission_artifact_path(store, submission_id);
    if destination.exists() {
        std::fs::remove_file(&destination)
            .with_context(|| format!("remove {}", destination.display()))?;
    }
    let sync = store.sync_public_marketplace();
    let still_published = sync.is_ok()
        && store.marketplace().is_ok_and(|index| {
            index.entries.iter().any(|entry| {
                entry.id == current.plugin_id
                    && entry.version == current.version
                    && entry.package_sha256 == current.package_sha256
            })
        });
    if sync.is_err() || still_published {
        restore_marketplace_artifact(store, &source, &destination);
        match sync {
            Ok(_) => anyhow::bail!(
                "public marketplace index still contains withdrawn submission '{submission_id}'"
            ),
            Err(error) => return Err(error).context("refresh public marketplace after withdrawal"),
        }
    }
    state = load(store)?;
    let now = unix_seconds();
    let submission = state
        .publisher_submissions
        .get_mut(submission_id)
        .with_context(|| format!("publisher submission '{submission_id}' disappeared"))?;
    submission.status = PublisherSubmissionStatus::Withdrawn;
    submission.updated_at = now;
    submission.decision_operator = Some(actor.trim().to_owned());
    submission.decision_reason = Some(reason.trim().to_owned());
    let submission = submission.clone();
    append_audit(
        &mut state,
        actor,
        "publisher_submission_withdrawn",
        submission_id,
        reason,
    );
    save(store, &state)?;
    Ok(submission)
}

pub(crate) fn plugin_owner(
    store: &PluginStore,
    plugin_id: &str,
) -> Result<Option<PluginOwnershipRecord>> {
    Ok(load(store)?
        .plugin_ownership
        .into_iter()
        .rev()
        .find(|record| {
            record.plugin_id == plugin_id && record.status == PluginOwnershipStatus::Active
        }))
}

pub(crate) fn plugin_ownership_history(
    store: &PluginStore,
    plugin_id: &str,
) -> Result<Vec<PluginOwnershipRecord>> {
    Ok(load(store)?
        .plugin_ownership
        .into_iter()
        .filter(|record| record.plugin_id == plugin_id)
        .collect())
}

pub(crate) fn claim_plugin_id(
    store: &PluginStore,
    publisher_id: &str,
    plugin_id: &str,
    actor: &str,
) -> Result<PluginOwnershipRecord> {
    validate_actor(actor)?;
    validate_plugin_id(plugin_id)?;
    let mut state = load(store)?;
    ensure_publisher_can_own_plugin(&state, publisher_id, plugin_id)?;
    if state.plugin_ownership.iter().any(|record| {
        record.plugin_id == plugin_id && record.status == PluginOwnershipStatus::Active
    }) {
        anyhow::bail!("plugin id '{plugin_id}' already has an active owner");
    }
    let record = PluginOwnershipRecord {
        plugin_id: plugin_id.to_owned(),
        publisher_id: publisher_id.to_owned(),
        status: PluginOwnershipStatus::Active,
        changed_at: unix_seconds(),
        actor: actor.trim().to_owned(),
        reason: None,
    };
    state.plugin_ownership.push(record.clone());
    append_audit(
        &mut state,
        actor,
        "plugin_id_claimed",
        plugin_id,
        &format!("owned by publisher {publisher_id}"),
    );
    save(store, &state)?;
    Ok(record)
}

pub(crate) fn transfer_plugin_id(
    store: &PluginStore,
    plugin_id: &str,
    from_publisher: &str,
    to_publisher: &str,
    actor: &str,
    reason: &str,
) -> Result<PluginOwnershipRecord> {
    validate_actor(actor)?;
    validate_plugin_id(plugin_id)?;
    validate_reason("plugin id transfer reason", reason)?;
    let mut state = load(store)?;
    let record = transfer_plugin_id_in_state(
        &mut state,
        plugin_id,
        from_publisher,
        to_publisher,
        actor,
        reason,
    )?;
    save(store, &state)?;
    Ok(record)
}

fn transfer_plugin_id_in_state(
    state: &mut OperationsState,
    plugin_id: &str,
    from_publisher: &str,
    to_publisher: &str,
    actor: &str,
    reason: &str,
) -> Result<PluginOwnershipRecord> {
    let current = state
        .plugin_ownership
        .iter()
        .rposition(|record| {
            record.plugin_id == plugin_id && record.status == PluginOwnershipStatus::Active
        })
        .with_context(|| format!("plugin id '{plugin_id}' has no active owner"))?;
    if state.plugin_ownership[current].publisher_id != from_publisher {
        anyhow::bail!(
            "plugin id '{plugin_id}' is owned by '{}', not '{from_publisher}'",
            state.plugin_ownership[current].publisher_id
        );
    }
    ensure_publisher_can_own_plugin(state, to_publisher, plugin_id)?;
    let now = unix_seconds();
    state.plugin_ownership[current].status = PluginOwnershipStatus::Transferred;
    state.plugin_ownership[current].changed_at = now;
    state.plugin_ownership[current].actor = actor.trim().to_owned();
    state.plugin_ownership[current].reason =
        Some(format!("transferred to {to_publisher}: {reason}"));
    let record = PluginOwnershipRecord {
        plugin_id: plugin_id.to_owned(),
        publisher_id: to_publisher.to_owned(),
        status: PluginOwnershipStatus::Active,
        changed_at: now,
        actor: actor.trim().to_owned(),
        reason: Some(reason.trim().to_owned()),
    };
    state.plugin_ownership.push(record.clone());
    append_audit(
        state,
        actor,
        "plugin_id_transferred",
        plugin_id,
        &format!("transferred from {from_publisher} to {to_publisher}: {reason}"),
    );
    Ok(record)
}

pub(crate) fn open_plugin_dispute(
    store: &PluginStore,
    plugin_id: &str,
    claimant_publisher_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PluginOwnershipDisputeRecord> {
    validate_actor(actor)?;
    validate_plugin_id(plugin_id)?;
    validate_reason("plugin ownership dispute reason", reason)?;
    let mut state = load(store)?;
    let current = state
        .plugin_ownership
        .iter()
        .rev()
        .find(|record| {
            record.plugin_id == plugin_id && record.status == PluginOwnershipStatus::Active
        })
        .with_context(|| format!("plugin id '{plugin_id}' has no active owner"))?;
    if current.publisher_id == claimant_publisher_id {
        anyhow::bail!(
            "publisher '{}' already owns plugin id '{plugin_id}'",
            claimant_publisher_id
        );
    }
    let current_publisher_id = current.publisher_id.clone();
    if state.plugin_disputes.iter().any(|dispute| {
        dispute.plugin_id == plugin_id && dispute.status == PluginDisputeStatus::Open
    }) {
        anyhow::bail!("plugin id '{plugin_id}' already has an open ownership dispute");
    }
    ensure_publisher_can_own_plugin(&state, claimant_publisher_id, plugin_id)?;
    let now = unix_seconds();
    let dispute = PluginOwnershipDisputeRecord {
        id: format!("dispute-{now}-{}", crate::unique_suffix()),
        plugin_id: plugin_id.to_owned(),
        claimant_publisher_id: claimant_publisher_id.to_owned(),
        current_publisher_id: current_publisher_id.clone(),
        status: PluginDisputeStatus::Open,
        reason: reason.trim().to_owned(),
        operator: actor.trim().to_owned(),
        opened_at: now,
        resolved_at: None,
        decision: None,
        resolution_operator: None,
        resolution_reason: None,
    };
    state.plugin_disputes.push(dispute.clone());
    append_audit(
        &mut state,
        actor,
        "plugin_ownership_dispute_opened",
        &dispute.id,
        &format!(
            "{} claims {} from {}: {reason}",
            claimant_publisher_id, plugin_id, current_publisher_id
        ),
    );
    save(store, &state)?;
    Ok(dispute)
}

pub(crate) fn plugin_disputes(store: &PluginStore) -> Result<Vec<PluginOwnershipDisputeRecord>> {
    Ok(load(store)?.plugin_disputes)
}

pub(crate) fn plugin_dispute(
    store: &PluginStore,
    dispute_id: &str,
) -> Result<PluginOwnershipDisputeRecord> {
    load(store)?
        .plugin_disputes
        .into_iter()
        .find(|dispute| dispute.id == dispute_id)
        .with_context(|| format!("plugin ownership dispute '{dispute_id}' does not exist"))
}

pub(crate) fn resolve_plugin_dispute(
    store: &PluginStore,
    dispute_id: &str,
    decision: PluginDisputeDecision,
    actor: &str,
    reason: &str,
) -> Result<PluginOwnershipDisputeRecord> {
    validate_actor(actor)?;
    validate_reason("plugin ownership dispute resolution reason", reason)?;
    let mut state = load(store)?;
    let current = state
        .plugin_disputes
        .iter()
        .find(|dispute| dispute.id == dispute_id)
        .cloned()
        .with_context(|| format!("plugin ownership dispute '{dispute_id}' does not exist"))?;
    if current.status != PluginDisputeStatus::Open {
        anyhow::bail!("plugin ownership dispute '{dispute_id}' is not open");
    }
    let active_owner = state
        .plugin_ownership
        .iter()
        .rev()
        .find(|record| {
            record.plugin_id == current.plugin_id && record.status == PluginOwnershipStatus::Active
        })
        .with_context(|| format!("plugin id '{}' has no active owner", current.plugin_id))?;
    if active_owner.publisher_id != current.current_publisher_id {
        anyhow::bail!(
            "plugin ownership dispute '{dispute_id}' is stale because the current owner changed"
        );
    }
    if decision == PluginDisputeDecision::TransferApproved {
        transfer_plugin_id_in_state(
            &mut state,
            &current.plugin_id,
            &current.current_publisher_id,
            &current.claimant_publisher_id,
            actor,
            &format!("dispute {dispute_id}: {reason}"),
        )?;
    }
    let now = unix_seconds();
    let dispute = state
        .plugin_disputes
        .iter_mut()
        .find(|dispute| dispute.id == dispute_id)
        .expect("dispute checked above");
    dispute.status = PluginDisputeStatus::Resolved;
    dispute.resolved_at = Some(now);
    dispute.decision = Some(decision);
    dispute.resolution_operator = Some(actor.trim().to_owned());
    dispute.resolution_reason = Some(reason.trim().to_owned());
    let dispute = dispute.clone();
    append_audit(
        &mut state,
        actor,
        "plugin_ownership_dispute_resolved",
        dispute_id,
        &format!("{decision:?}: {reason}"),
    );
    save(store, &state)?;
    Ok(dispute)
}

pub(crate) fn reject_plugin_dispute(
    store: &PluginStore,
    dispute_id: &str,
    actor: &str,
    reason: &str,
) -> Result<PluginOwnershipDisputeRecord> {
    validate_actor(actor)?;
    validate_reason("plugin ownership dispute rejection reason", reason)?;
    let mut state = load(store)?;
    let dispute = state
        .plugin_disputes
        .iter_mut()
        .find(|dispute| dispute.id == dispute_id)
        .with_context(|| format!("plugin ownership dispute '{dispute_id}' does not exist"))?;
    if dispute.status != PluginDisputeStatus::Open {
        anyhow::bail!("plugin ownership dispute '{dispute_id}' is not open");
    }
    dispute.status = PluginDisputeStatus::Rejected;
    dispute.resolved_at = Some(unix_seconds());
    dispute.resolution_operator = Some(actor.trim().to_owned());
    dispute.resolution_reason = Some(reason.trim().to_owned());
    let dispute = dispute.clone();
    append_audit(
        &mut state,
        actor,
        "plugin_ownership_dispute_rejected",
        dispute_id,
        reason,
    );
    save(store, &state)?;
    Ok(dispute)
}
