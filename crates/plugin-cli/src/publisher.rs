//! Publisher, quarantine, revocation, and operator-facing command output.

use super::*;

pub(super) fn publisher(store: &PluginStore, args: &[String]) -> Result<()> {
    let mut args = args.to_vec();
    let action = positional(&mut args, "publisher action")?;
    match action.as_str() {
        "apply" => {
            let id = required_option(&mut args, "--id")?;
            let name = required_option(&mut args, "--name")?;
            let contact = required_option(&mut args, "--contact")?;
            let public_key_path = required_option(&mut args, "--public-key")?;
            let public_key = read_text_file(Path::new(&public_key_path), "publisher public key")?;
            let recovery = take_flag(&mut args, "--recovery");
            let mut domains = Vec::new();
            while let Some(domain) = take_value_option(&mut args, "--domain")? {
                domains.push(domain);
            }
            let mut app_patterns = Vec::new();
            while let Some(pattern) = take_value_option(&mut args, "--app")? {
                app_patterns.push(pattern);
            }
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let mut request = PublisherApplicationRequest::new(
                id,
                name,
                contact,
                domains,
                public_key,
                app_patterns,
            );
            if recovery {
                request = request.recovery();
            }
            let application = store.create_publisher_application(request)?;
            if json {
                print_json(&application)?;
            } else {
                print_publisher_application(&application);
            }
        }
        "verify" => {
            let application_id = positional(&mut args, "publisher application id")?;
            let domain = required_option(&mut args, "--domain")?;
            let txt = required_option(&mut args, "--txt")?;
            let actor = required_option(&mut args, "--operator")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let application =
                store.verify_publisher_domain(&application_id, &domain, &txt, &actor)?;
            if json {
                print_json(&application)?;
            } else {
                print_publisher_application(&application);
            }
        }
        "reject" => {
            let application_id = positional(&mut args, "publisher application id")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let application =
                store.reject_publisher_application(&application_id, &actor, &reason)?;
            if json {
                print_json(&application)?;
            } else {
                print_publisher_application(&application);
            }
        }
        "issue" => {
            let application_id = positional(&mut args, "publisher application id")?;
            let output = positional(&mut args, "certificate output")?;
            let root_key = required_option(&mut args, "--root-key")?;
            let days = required_option(&mut args, "--days")?
                .parse::<u64>()
                .context("parse --days")?;
            let actor = required_option(&mut args, "--operator")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let issued = store.issue_publisher_certificate(
                &application_id,
                Path::new(&root_key),
                days,
                Path::new(&output),
                &actor,
            )?;
            if json {
                print_json(&issued)?;
            } else {
                print_issued_certificate(&issued);
            }
        }
        "renew" => {
            let publisher_id = positional(&mut args, "publisher id")?;
            let output = positional(&mut args, "certificate output")?;
            let root_key = required_option(&mut args, "--root-key")?;
            let days = required_option(&mut args, "--days")?
                .parse::<u64>()
                .context("parse --days")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let issued = store.renew_publisher_certificate(
                &publisher_id,
                Path::new(&root_key),
                days,
                Path::new(&output),
                &actor,
                &reason,
            )?;
            if json {
                print_json(&issued)?;
            } else {
                print_issued_certificate(&issued);
            }
        }
        "revoke-certificate" => {
            let fingerprint = positional(&mut args, "certificate fingerprint")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let certificate = store.revoke_publisher_certificate(&fingerprint, &actor, &reason)?;
            if json {
                print_json(&certificate)?;
            } else {
                print_publisher_certificate(&certificate);
            }
        }
        "applications" => {
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let applications = store.publisher_applications()?;
            if json {
                print_json(&applications)?;
            } else if applications.is_empty() {
                println!("No publisher applications.");
            } else {
                for application in applications {
                    println!(
                        "{} [{}] {} / {}",
                        application.id,
                        publisher_application_status_name(application.status),
                        application.publisher_id,
                        application.key_id
                    );
                }
            }
        }
        "application" => {
            let application_id = positional(&mut args, "publisher application id")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let application = store.publisher_application(&application_id)?;
            if json {
                print_json(&application)?;
            } else {
                print_publisher_application(&application);
            }
        }
        "submit" => {
            let source = positional(&mut args, "plugin zip or directory")?;
            let actor = required_option(&mut args, "--operator")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let submission = store.submit_publisher_package(Path::new(&source), &actor)?;
            if json {
                print_json(&submission)?;
            } else {
                print_publisher_submission(&submission);
            }
        }
        "submissions" => {
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let submissions = store.publisher_submissions()?;
            if json {
                print_json(&submissions)?;
            } else if submissions.is_empty() {
                println!("No publisher submissions.");
            } else {
                for submission in submissions {
                    println!(
                        "{} [{}] {} {} build {}",
                        submission.id,
                        publisher_submission_status_name(submission.status),
                        submission.plugin_id,
                        submission.version,
                        submission.build
                    );
                }
            }
        }
        "submission" => {
            let submission_id = positional(&mut args, "publisher submission id")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let submission = store.publisher_submission(&submission_id)?;
            if json {
                print_json(&submission)?;
            } else {
                print_publisher_submission(&submission);
            }
        }
        "approve-submission" => {
            let submission_id = positional(&mut args, "publisher submission id")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let submission = store.approve_publisher_submission(&submission_id, &actor, &reason)?;
            if json {
                print_json(&submission)?;
            } else {
                print_publisher_submission(&submission);
            }
        }
        "reject-submission" => {
            let submission_id = positional(&mut args, "publisher submission id")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let submission = store.reject_publisher_submission(&submission_id, &actor, &reason)?;
            if json {
                print_json(&submission)?;
            } else {
                print_publisher_submission(&submission);
            }
        }
        "publish-submission" => {
            let submission_id = positional(&mut args, "publisher submission id")?;
            let actor = required_option(&mut args, "--operator")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let published = store.publish_publisher_submission(&submission_id, &actor)?;
            if json {
                print_json(&published)?;
            } else {
                print_publisher_submission(&published.submission);
                println!(
                    "Public marketplace sync scanned {} package(s) and indexed {}.",
                    published.sync.packages_scanned, published.sync.entries
                );
            }
        }
        "withdraw-submission" => {
            let submission_id = positional(&mut args, "publisher submission id")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let submission =
                store.withdraw_publisher_submission(&submission_id, &actor, &reason)?;
            if json {
                print_json(&submission)?;
            } else {
                print_publisher_submission(&submission);
            }
        }
        "certificates" => {
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let certificates = store.publisher_certificates()?;
            if json {
                print_json(&certificates)?;
            } else if certificates.is_empty() {
                println!("No publisher certificates.");
            } else {
                for certificate in certificates {
                    println!(
                        "{} [{}] {} / {}",
                        certificate.fingerprint,
                        publisher_certificate_status_name(certificate.status),
                        certificate.publisher_id,
                        certificate.key_id
                    );
                }
            }
        }
        "certificate-alerts" => {
            let days = take_value_option(&mut args, "--days")?
                .unwrap_or_else(|| "30".into())
                .parse::<u64>()
                .context("parse --days")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let alerts = store.publisher_certificate_alerts(days)?;
            if json {
                print_json(&alerts)?;
            } else if alerts.is_empty() {
                println!("No publisher certificates expire within {days} days.");
            } else {
                for alert in alerts {
                    println!(
                        "{} [{}] {} - {}{}",
                        alert.certificate.fingerprint,
                        alert.certificate.publisher_id,
                        alert.certificate.key_id,
                        if alert.expired {
                            "expired".to_owned()
                        } else {
                            format!("{} day(s) remaining", alert.days_remaining)
                        },
                        alert
                            .certificate
                            .reason
                            .as_deref()
                            .map(|reason| format!(": {reason}"))
                            .unwrap_or_default()
                    );
                }
            }
        }
        "claim-plugin" => {
            let publisher_id = positional(&mut args, "publisher id")?;
            let plugin_id = positional(&mut args, "plugin id")?;
            let actor = required_option(&mut args, "--operator")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let ownership = store.claim_plugin_id(&publisher_id, &plugin_id, &actor)?;
            if json {
                print_json(&ownership)?;
            } else {
                println!(
                    "{} is owned by {}",
                    ownership.plugin_id, ownership.publisher_id
                );
            }
        }
        "transfer-plugin" => {
            let plugin_id = positional(&mut args, "plugin id")?;
            let from = required_option(&mut args, "--from")?;
            let to = required_option(&mut args, "--to")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let ownership = store.transfer_plugin_id(&plugin_id, &from, &to, &actor, &reason)?;
            if json {
                print_json(&ownership)?;
            } else {
                println!(
                    "{} is now owned by {}",
                    ownership.plugin_id, ownership.publisher_id
                );
            }
        }
        "ownership" => {
            let plugin_id = positional(&mut args, "plugin id")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let history = store.plugin_ownership_history(&plugin_id)?;
            if json {
                print_json(&history)?;
            } else if history.is_empty() {
                println!("Plugin id '{plugin_id}' has no ownership record.");
            } else {
                for record in history {
                    println!(
                        "{} [{}] {} - {}{}",
                        record.plugin_id,
                        plugin_ownership_status_name(record.status),
                        record.publisher_id,
                        record.actor,
                        record
                            .reason
                            .as_deref()
                            .map(|reason| format!(": {reason}"))
                            .unwrap_or_default()
                    );
                }
            }
        }
        "dispute-plugin" => {
            let plugin_id = positional(&mut args, "plugin id")?;
            let claimant = required_option(&mut args, "--claimant")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let dispute = store.open_plugin_dispute(&plugin_id, &claimant, &actor, &reason)?;
            if json {
                print_json(&dispute)?;
            } else {
                print_plugin_dispute(&dispute);
            }
        }
        "disputes" => {
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let disputes = store.plugin_disputes()?;
            if json {
                print_json(&disputes)?;
            } else if disputes.is_empty() {
                println!("No plugin ownership disputes.");
            } else {
                for dispute in disputes {
                    println!(
                        "{} [{}] {} -> {}",
                        dispute.id,
                        plugin_dispute_status_name(dispute.status),
                        dispute.current_publisher_id,
                        dispute.claimant_publisher_id
                    );
                }
            }
        }
        "dispute" => {
            let dispute_id = positional(&mut args, "plugin dispute id")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let dispute = store.plugin_dispute(&dispute_id)?;
            if json {
                print_json(&dispute)?;
            } else {
                print_plugin_dispute(&dispute);
            }
        }
        "resolve-dispute" => {
            let dispute_id = positional(&mut args, "plugin dispute id")?;
            let decision =
                parse_plugin_dispute_decision(&required_option(&mut args, "--decision")?)?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let dispute = store.resolve_plugin_dispute(&dispute_id, decision, &actor, &reason)?;
            if json {
                print_json(&dispute)?;
            } else {
                print_plugin_dispute(&dispute);
            }
        }
        "reject-dispute" => {
            let dispute_id = positional(&mut args, "plugin dispute id")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let dispute = store.reject_plugin_dispute(&dispute_id, &actor, &reason)?;
            if json {
                print_json(&dispute)?;
            } else {
                print_plugin_dispute(&dispute);
            }
        }
        "register" => {
            let package = positional(&mut args, "signed package")?;
            let id = required_option(&mut args, "--id")?;
            let name = required_option(&mut args, "--name")?;
            let contact = required_option(&mut args, "--contact")?;
            let actor = required_option(&mut args, "--operator")?;
            let mut domains = Vec::new();
            while let Some(domain) = take_value_option(&mut args, "--domain")? {
                domains.push(domain);
            }
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let publisher = store.register_publisher(
                PublisherRegistrationRequest::new(id, name, contact, domains),
                Path::new(&package),
                &actor,
            )?;
            if json {
                print_json(&publisher)?;
            } else {
                print_publisher(&publisher);
            }
        }
        "rotate" => {
            let publisher_id = positional(&mut args, "publisher id")?;
            let package = required_option(&mut args, "--package")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let recovery = take_flag(&mut args, "--recovery");
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let publisher = store.rotate_publisher_key(
                &publisher_id,
                Path::new(&package),
                &actor,
                &reason,
                recovery,
            )?;
            if json {
                print_json(&publisher)?;
            } else {
                print_publisher(&publisher);
            }
        }
        "revoke-key" => {
            let publisher_id = positional(&mut args, "publisher id")?;
            let key_id = required_option(&mut args, "--key-id")?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let publisher = store.revoke_publisher_key(&publisher_id, &key_id, &actor, &reason)?;
            if json {
                print_json(&publisher)?;
            } else {
                print_publisher(&publisher);
            }
        }
        "status" => {
            let publisher_id = positional(&mut args, "publisher id")?;
            let status = parse_publisher_status(&required_option(&mut args, "--status")?)?;
            let actor = required_option(&mut args, "--operator")?;
            let reason = required_option(&mut args, "--reason")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let publisher = store.set_publisher_status(&publisher_id, status, &actor, &reason)?;
            if json {
                print_json(&publisher)?;
            } else {
                print_publisher(&publisher);
            }
        }
        "list" => {
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let publishers = store.publishers()?;
            if json {
                print_json(&publishers)?;
            } else if publishers.is_empty() {
                println!("No publishers registered.");
            } else {
                for publisher in publishers {
                    println!(
                        "{} [{}] {} - {}",
                        publisher.id,
                        publisher_status_name(publisher.status),
                        publisher.display_name,
                        publisher.active_key_id().unwrap_or("no active release key")
                    );
                }
            }
        }
        "show" => {
            let publisher_id = positional(&mut args, "publisher id")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let publisher = store.publisher(&publisher_id)?;
            if json {
                print_json(&publisher)?;
            } else {
                print_publisher(&publisher);
            }
        }
        "audit" => {
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let records = store.operator_audit()?;
            if json {
                print_json(&records)?;
            } else if records.is_empty() {
                println!("No operator audit records.");
            } else {
                for record in records {
                    println!(
                        "#{} {} {} {} {} - {}",
                        record.sequence,
                        record.recorded_at,
                        record.actor,
                        record.action,
                        record.subject,
                        record.detail
                    );
                    println!("  hash: {}", record.hash);
                }
            }
        }
        "inspect" => inspect(store, &args)?,
        other => anyhow::bail!("unknown publisher action '{other}'"),
    }
    Ok(())
}

pub(super) fn revoke(store: &PluginStore, args: &[String]) -> Result<()> {
    let mut args = args.to_vec();
    let action = positional(&mut args, "revoke action")?;
    match action.as_str() {
        "apply" => {
            let path = positional(&mut args, "revocation list")?;
            let json = take_flag(&mut args, "--json");
            reject_extra(&args)?;
            let applied = store.apply_revocations(Path::new(&path))?;
            if json {
                print_json(&applied)?;
            } else {
                println!(
                    "Applied revocation sequence {} ({} key(s), {} package(s))",
                    applied.sequence,
                    applied.keys.len(),
                    applied.packages.len()
                );
            }
        }
        "create" => {
            let output = positional(&mut args, "revocation output")?;
            let root_key = required_option(&mut args, "--root-key")?;
            let sequence = required_option(&mut args, "--sequence")?
                .parse::<u64>()
                .context("parse --sequence")?;
            let previous = take_value_option(&mut args, "--previous")?;
            let mut keys = Vec::new();
            let mut packages = Vec::new();
            while let Some(key) = take_value_option(&mut args, "--key-id")? {
                keys.push(key);
            }
            while let Some(package) = take_value_option(&mut args, "--package-sha256")? {
                packages.push(package);
            }
            reject_extra(&args)?;
            let created = create_revocation_list(
                Path::new(&root_key),
                previous.as_deref().map(Path::new),
                sequence,
                &keys,
                &packages,
                Path::new(&output),
            )?;
            println!(
                "Wrote revocation sequence {} signed by root {} to {}",
                created.sequence,
                created.root_key_id,
                created.path.display()
            );
        }
        other => anyhow::bail!("unknown revoke action '{other}'"),
    }
    Ok(())
}

pub(super) fn print_inspection(inspection: &steward_plugin_store::PackageInspection) {
    println!("{} {}", inspection.name, inspection.version);
    println!("  id: {}", inspection.app_id);
    println!("  build: {}", inspection.build);
    println!("  package sha256: {}", inspection.package_sha256);
    println!(
        "  publisher key id: {}",
        inspection.publisher_key_id.as_deref().unwrap_or("unknown")
    );
    println!(
        "  signature: {}",
        if inspection.signature_valid {
            "valid"
        } else {
            "invalid"
        }
    );
    println!(
        "  trust: {}",
        if inspection.trusted {
            "trusted"
        } else {
            "not trusted"
        }
    );
    if let Some(error) = &inspection.signature_error {
        println!("  signature error: {error}");
    }
    if let Some(error) = &inspection.trust_error {
        println!("  trust error: {error}");
    }
    if let Some(runtime) = &inspection.min_runtime {
        println!("  minimum runtime: {runtime}");
    }
    println!(
        "  minimum host API: {}",
        inspection.min_host_version.as_deref().unwrap_or("legacy")
    );
    if inspection.legacy_compatibility {
        println!("  compatibility: legacy official plugin");
    }
    println!(
        "  declared capabilities: {}",
        inspection.declared_capabilities.len()
    );
    for capability in &inspection.declared_capabilities {
        println!(
            "    {} [{}] - {}",
            capability.permission, capability.scope, capability.description
        );
    }
    println!(
        "  policy: {}",
        if inspection.policy.passed {
            "passed"
        } else {
            "failed"
        }
    );
    for error in &inspection.policy.errors {
        println!("  policy error: {error}");
    }
    for warning in &inspection.policy.warnings {
        println!("  policy warning: {warning}");
    }
}

pub(super) fn print_admission_review(review: &steward_plugin_store::AdmissionReview) {
    println!("{} {}", review.name, review.version);
    println!("  id: {}", review.plugin_id);
    println!("  build: {}", review.build);
    println!(
        "  publisher key id: {}",
        review.publisher_key_id.as_deref().unwrap_or("unknown")
    );
    println!(
        "  host API: {} (plugin requires {})",
        review.host_api_version,
        review.required_host_api.as_deref().unwrap_or("unspecified")
    );
    println!(
        "  admission: {} (policy v{})",
        if review.accepted {
            "accepted"
        } else {
            "rejected"
        },
        review.policy_version
    );
    println!("  capability groups:");
    if review.capability_groups.is_empty() {
        println!("    none");
    }
    for group in &review.capability_groups {
        println!(
            "    {} ({})",
            group.permission,
            if group.sensitive {
                "user grant required"
            } else {
                "automatic"
            }
        );
        for scope in &group.scopes {
            println!("      {scope}");
        }
    }
    if !review.denied_capabilities.is_empty() {
        println!(
            "  denied capability categories: {}",
            review.denied_capabilities.join(", ")
        );
    }
    if let Some(previous) = &review.previous_version {
        println!("  capability delta from {previous}:");
        if review.capability_delta.is_empty() {
            println!("    no declaration changes");
        }
        for capability in &review.capability_delta.added {
            println!(
                "    added {} [{}] - {}",
                capability.permission, capability.scope, capability.description
            );
        }
        for capability in &review.capability_delta.removed {
            println!(
                "    removed {} [{}]",
                capability.permission, capability.scope
            );
        }
    }
    println!("  checks:");
    for check in &review.checks {
        println!(
            "    [{}] {} - {}",
            if check.passed { "pass" } else { "fail" },
            check.code,
            check.detail
        );
    }
}

pub(super) fn print_publisher(publisher: &steward_plugin_store::PublisherRecord) {
    println!(
        "{} [{}] {}",
        publisher.id,
        publisher_status_name(publisher.status),
        publisher.display_name
    );
    println!("  contact: {}", publisher.contact);
    println!("  domains: {}", publisher.domains.join(", "));
    println!("  release keys:");
    for key in &publisher.keys {
        println!(
            "    {} [{}]{}",
            key.key_id,
            key_status_name(key.status),
            key.reason
                .as_deref()
                .map(|reason| format!(" - {reason}"))
                .unwrap_or_default()
        );
    }
}

pub(super) fn print_publisher_application(
    application: &steward_plugin_store::PublisherApplicationRecord,
) {
    println!(
        "{} [{}] {}",
        application.id,
        publisher_application_status_name(application.status),
        application.publisher_id
    );
    println!("  display name: {}", application.display_name);
    println!("  contact: {}", application.contact);
    println!("  release key: {}", application.key_id);
    println!("  app patterns: {}", application.app_patterns.join(", "));
    println!("  recovery: {}", application.recovery);
    println!("  domains:");
    for domain in &application.domains {
        println!(
            "    {} - {}{}",
            domain.domain,
            domain.dns_txt,
            if domain.verified_at.is_some() {
                " (verified)"
            } else {
                ""
            }
        );
    }
    if let Some(reason) = &application.rejection_reason {
        println!("  rejection: {reason}");
    }
}

pub(super) fn print_issued_certificate(issued: &steward_plugin_store::IssuedPublisherCertificate) {
    println!(
        "Issued certificate {} for {}",
        issued.certificate.fingerprint, issued.publisher.id
    );
    println!("  output: {}", issued.output.display());
    println!("  release key: {}", issued.certificate.key_id);
    println!(
        "  validity: {} through {}",
        issued.certificate.not_before, issued.certificate.not_after
    );
    println!(
        "  app patterns: {}",
        issued.certificate.app_patterns.join(", ")
    );
}

pub(super) fn print_publisher_certificate(
    certificate: &steward_plugin_store::PublisherCertificateRecord,
) {
    println!(
        "{} [{}] {} / {}",
        certificate.fingerprint,
        publisher_certificate_status_name(certificate.status),
        certificate.publisher_id,
        certificate.key_id
    );
    println!(
        "  validity: {} through {}",
        certificate.not_before, certificate.not_after
    );
    println!("  app patterns: {}", certificate.app_patterns.join(", "));
    if let Some(reason) = &certificate.reason {
        println!("  reason: {reason}");
    }
}

pub(super) fn print_publisher_submission(
    submission: &steward_plugin_store::PublisherSubmissionRecord,
) {
    println!(
        "{} [{}] {} {} build {}",
        submission.id,
        publisher_submission_status_name(submission.status),
        submission.plugin_id,
        submission.version,
        submission.build
    );
    println!("  publisher: {}", submission.publisher_id);
    println!("  release key: {}", submission.publisher_key_id);
    println!("  package sha256: {}", submission.package_sha256);
    println!("  artifact sha256: {}", submission.artifact_sha256);
    println!(
        "  automated admission: {} (policy v{})",
        if submission.admission.accepted {
            "accepted"
        } else {
            "needs review"
        },
        submission.admission.policy_version
    );
    for blocker in &submission.automatic_blockers {
        println!("  blocker: {blocker}");
    }
    if let Some(reason) = &submission.decision_reason {
        println!("  decision: {reason}");
    }
    if let Some(operator) = &submission.decision_operator {
        println!("  operator: {operator}");
    }
    if let Some(artifact) = &submission.published_artifact {
        println!("  marketplace artifact: {artifact}");
    }
}

pub(super) fn print_plugin_dispute(dispute: &steward_plugin_store::PluginOwnershipDisputeRecord) {
    println!(
        "{} [{}] {}",
        dispute.id,
        plugin_dispute_status_name(dispute.status),
        dispute.plugin_id
    );
    println!("  current owner: {}", dispute.current_publisher_id);
    println!("  claimant: {}", dispute.claimant_publisher_id);
    println!("  reason: {}", dispute.reason);
    if let Some(decision) = dispute.decision {
        println!("  decision: {decision:?}");
    }
    if let Some(reason) = &dispute.resolution_reason {
        println!("  resolution: {reason}");
    }
}

pub(super) fn publisher_application_status_name(
    status: PublisherApplicationStatus,
) -> &'static str {
    match status {
        PublisherApplicationStatus::PendingVerification => "pending_verification",
        PublisherApplicationStatus::ReadyForReview => "ready_for_review",
        PublisherApplicationStatus::Issued => "issued",
        PublisherApplicationStatus::Rejected => "rejected",
    }
}

pub(super) fn publisher_submission_status_name(status: PublisherSubmissionStatus) -> &'static str {
    match status {
        PublisherSubmissionStatus::AwaitingReview => "awaiting_review",
        PublisherSubmissionStatus::Quarantined => "quarantined",
        PublisherSubmissionStatus::Approved => "approved",
        PublisherSubmissionStatus::Rejected => "rejected",
        PublisherSubmissionStatus::Published => "published",
        PublisherSubmissionStatus::Withdrawn => "withdrawn",
    }
}

pub(super) fn publisher_certificate_status_name(
    status: PublisherCertificateStatus,
) -> &'static str {
    match status {
        PublisherCertificateStatus::Active => "active",
        PublisherCertificateStatus::Superseded => "superseded",
        PublisherCertificateStatus::Revoked => "revoked",
    }
}

pub(super) fn plugin_dispute_status_name(status: PluginDisputeStatus) -> &'static str {
    match status {
        PluginDisputeStatus::Open => "open",
        PluginDisputeStatus::Resolved => "resolved",
        PluginDisputeStatus::Rejected => "rejected",
    }
}

pub(super) fn plugin_ownership_status_name(
    status: steward_plugin_store::PluginOwnershipStatus,
) -> &'static str {
    match status {
        steward_plugin_store::PluginOwnershipStatus::Active => "active",
        steward_plugin_store::PluginOwnershipStatus::Transferred => "transferred",
    }
}

pub(super) fn parse_plugin_dispute_decision(value: &str) -> Result<PluginDisputeDecision> {
    match value {
        "owner-retained" => Ok(PluginDisputeDecision::OwnerRetained),
        "transfer" => Ok(PluginDisputeDecision::TransferApproved),
        _ => {
            anyhow::bail!("unknown dispute decision '{value}'; expected owner-retained or transfer")
        }
    }
}

pub(super) fn quarantine_target(
    package_sha256: Option<String>,
    plugin_id: Option<String>,
    version: Option<String>,
    key_id: Option<String>,
    publisher_id: Option<String>,
) -> Result<QuarantineTarget> {
    let selectors = [
        package_sha256.is_some(),
        plugin_id.is_some(),
        key_id.is_some(),
        publisher_id.is_some(),
    ]
    .into_iter()
    .filter(|selected| *selected)
    .count();
    if selectors != 1 {
        anyhow::bail!(
            "quarantine requires exactly one of --package-sha256, --plugin-id, --key-id, or --publisher-id"
        );
    }
    if version.is_some() && plugin_id.is_none() {
        anyhow::bail!("--version can only be used with --plugin-id");
    }
    if let Some(package_sha256) = package_sha256 {
        return Ok(QuarantineTarget::Package { package_sha256 });
    }
    if let Some(plugin_id) = plugin_id {
        return Ok(QuarantineTarget::Plugin { plugin_id, version });
    }
    if let Some(key_id) = key_id {
        return Ok(QuarantineTarget::ReleaseKey { key_id });
    }
    Ok(QuarantineTarget::Publisher {
        publisher_id: publisher_id.expect("publisher selector checked"),
    })
}

pub(super) fn parse_publisher_status(value: &str) -> Result<PublisherStatus> {
    match value {
        "active" => Ok(PublisherStatus::Active),
        "suspended" => Ok(PublisherStatus::Suspended),
        "revoked" => Ok(PublisherStatus::Revoked),
        _ => anyhow::bail!(
            "unknown publisher status '{value}'; expected active, suspended, or revoked"
        ),
    }
}

pub(super) fn publisher_status_name(status: PublisherStatus) -> &'static str {
    match status {
        PublisherStatus::Active => "active",
        PublisherStatus::Suspended => "suspended",
        PublisherStatus::Revoked => "revoked",
    }
}

pub(super) fn key_status_name(status: steward_plugin_store::PublisherKeyStatus) -> &'static str {
    match status {
        steward_plugin_store::PublisherKeyStatus::Active => "active",
        steward_plugin_store::PublisherKeyStatus::Retired => "retired",
        steward_plugin_store::PublisherKeyStatus::Revoked => "revoked",
    }
}

pub(super) fn status_name(status: steward_plugin_store::QuarantineStatus) -> &'static str {
    match status {
        steward_plugin_store::QuarantineStatus::Active => "active",
        steward_plugin_store::QuarantineStatus::Released => "released",
    }
}

pub(super) fn print_operation(operation: &steward_plugin_store::PluginOperation) {
    let action = match operation.action {
        PluginOperationKind::Install => "Installed",
        PluginOperationKind::Update => "Updated",
        PluginOperationKind::Remove => "Removed",
        PluginOperationKind::Rollback => "Rolled back",
    };
    println!(
        "{action} {} {} ({})",
        operation.name, operation.version, operation.plugin_id
    );
    println!("  publisher: {}", operation.publisher_key_id);
    println!("  package sha256: {}", operation.package_sha256);
    if let Some(previous) = &operation.previous_version {
        println!("  previous version: {previous}");
    }
    for capability in &operation.added_capabilities {
        println!(
            "  new permission: {} ({})",
            capability.permission, capability.description
        );
    }
    if operation.consent_required {
        println!("  consent: new sensitive capability requires approval");
    }
}
