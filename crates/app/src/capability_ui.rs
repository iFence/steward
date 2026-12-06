//! Localized, user-facing capability descriptions shared by consent and
//! plugin-management surfaces.

use std::collections::BTreeMap;

use steward_plugin_contract::capabilities::{
    CALENDAR_HOLIDAYS, CLIPBOARD_HISTORY, CLIPBOARD_WRITE, EXEC_CANCEL, EXEC_RUN, FEEDBACK_CONFIRM,
    FEEDBACK_PROGRESS, FEEDBACK_TOAST, FS_CANCEL_WALK, FS_GRANTS, FS_PICK, FS_READ, FS_READ_TEXT,
    FS_WALK, FS_WRITE, FS_WRITE_TEXT, LEGACY_HOST_ACCESS, NAVIGATION_BACK, NAVIGATION_CLOSE,
    NAVIGATION_SET_TITLE, NET_FETCH, PREFERENCES_ALL, PREFERENCES_GET, SECRETS_DELETE, SECRETS_GET,
    SECRETS_LIST, SECRETS_SET, STORAGE_GET, STORAGE_SET, SYSTEM_APPLICATIONS, SYSTEM_OPEN_PATH,
    SYSTEM_OPEN_URL, SYSTEM_OPEN_WITH, SYSTEM_REVEAL_PATH, WINDOW_CLOSE,
};
use steward_plugin_contract::CapabilityDescriptor;

use crate::i18n::Localization;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CapabilityCategory {
    Data,
    Files,
    Network,
    Process,
    System,
}

impl CapabilityCategory {
    pub(crate) fn label(self, i18n: &Localization) -> String {
        i18n.translate(match self {
            Self::Data => "settings-plugin-capability-category-data",
            Self::Files => "settings-plugin-capability-category-files",
            Self::Network => "settings-plugin-capability-category-network",
            Self::Process => "settings-plugin-capability-category-process",
            Self::System => "settings-plugin-capability-category-system",
        })
    }
}

pub(crate) fn category(permission: &str) -> CapabilityCategory {
    if permission.starts_with("steward.fs.") {
        CapabilityCategory::Files
    } else if permission.starts_with("steward.net.") || permission == SYSTEM_OPEN_URL {
        CapabilityCategory::Network
    } else if permission.starts_with("steward.exec.") {
        CapabilityCategory::Process
    } else if matches!(
        permission,
        CLIPBOARD_HISTORY
            | CLIPBOARD_WRITE
            | STORAGE_GET
            | STORAGE_SET
            | SECRETS_GET
            | SECRETS_SET
            | SECRETS_DELETE
            | SECRETS_LIST
            | CALENDAR_HOLIDAYS
            | PREFERENCES_GET
            | PREFERENCES_ALL
            | "steward.system.clipboard"
    ) {
        CapabilityCategory::Data
    } else {
        CapabilityCategory::System
    }
}

pub(crate) fn grouped_capabilities<'a>(
    capabilities: impl IntoIterator<Item = &'a CapabilityDescriptor>,
) -> BTreeMap<CapabilityCategory, Vec<&'a CapabilityDescriptor>> {
    let mut grouped = BTreeMap::<CapabilityCategory, Vec<_>>::new();
    for descriptor in capabilities {
        grouped
            .entry(category(&descriptor.permission))
            .or_default()
            .push(descriptor);
    }
    for descriptors in grouped.values_mut() {
        descriptors.sort();
    }
    grouped
}

pub(crate) fn capability_label(permission: &str, i18n: &Localization) -> String {
    let key = match permission {
        CLIPBOARD_HISTORY => "capability-clipboard-history",
        CLIPBOARD_WRITE => "capability-clipboard-write",
        STORAGE_GET => "capability-storage-get",
        STORAGE_SET => "capability-storage-set",
        SECRETS_GET => "capability-secrets-get",
        SECRETS_SET => "capability-secrets-set",
        SECRETS_DELETE => "capability-secrets-delete",
        SECRETS_LIST => "capability-secrets-list",
        CALENDAR_HOLIDAYS => "capability-calendar-holidays",
        WINDOW_CLOSE => "capability-window-close",
        NAVIGATION_BACK => "capability-navigation-back",
        NAVIGATION_CLOSE => "capability-navigation-close",
        NAVIGATION_SET_TITLE => "capability-navigation-title",
        PREFERENCES_GET => "capability-preferences-get",
        PREFERENCES_ALL => "capability-preferences-all",
        FEEDBACK_TOAST => "capability-feedback-toast",
        FEEDBACK_CONFIRM => "capability-feedback-confirm",
        FEEDBACK_PROGRESS => "capability-feedback-progress",
        FS_READ => "capability-fs-read",
        FS_WRITE => "capability-fs-write",
        FS_PICK => "capability-fs-pick",
        FS_WALK => "capability-fs-walk",
        FS_READ_TEXT => "capability-fs-read-text",
        FS_WRITE_TEXT => "capability-fs-write-text",
        FS_GRANTS => "capability-fs-grants",
        FS_CANCEL_WALK => "capability-fs-cancel-walk",
        NET_FETCH => "capability-net-fetch",
        EXEC_RUN => "capability-exec-run",
        EXEC_CANCEL => "capability-exec-cancel",
        SYSTEM_OPEN_URL => "capability-system-open-url",
        SYSTEM_OPEN_PATH => "capability-system-open-path",
        SYSTEM_REVEAL_PATH => "capability-system-reveal-path",
        SYSTEM_OPEN_WITH => "capability-system-open-with",
        SYSTEM_APPLICATIONS => "capability-system-applications",
        LEGACY_HOST_ACCESS => "capability-legacy-host-access",
        "steward.system.clipboard" => "capability-system-clipboard",
        _ if permission.starts_with("steward.fs.") => "capability-fs-generic",
        _ if permission.starts_with("steward.net.") => "capability-net-generic",
        _ if permission.starts_with("steward.exec.") => "capability-exec-generic",
        _ if permission.starts_with("steward.system.") => "capability-system-generic",
        _ => "capability-unknown",
    };
    replace_placeholder(
        i18n.translate(key),
        "permission",
        &compact_permission(permission),
    )
}

pub(crate) fn scope_label(scope: &str, i18n: &Localization) -> String {
    let localized = match scope {
        "host=steward" => Some(i18n.translate("capability-scope-host")),
        "system" => Some(i18n.translate("capability-scope-system")),
        "path=${dataDir}" => Some(i18n.translate("capability-scope-data-dir")),
        _ => None,
    };
    replace_placeholder(
        i18n.translate("capability-scope"),
        "scope",
        localized.as_deref().unwrap_or(scope),
    )
}

/// Categories holding at least one sensitive capability, in first-seen order.
///
/// Only sensitive capabilities need a user decision, so this is what a summary
/// line names; auto-granted declarations are omitted.
pub(crate) fn sensitive_categories<'a>(
    capabilities: impl IntoIterator<Item = &'a CapabilityDescriptor>,
) -> Vec<CapabilityCategory> {
    let mut categories = Vec::new();
    for descriptor in capabilities {
        if !descriptor.sensitive {
            continue;
        }
        let category = category(&descriptor.permission);
        if !categories.contains(&category) {
            categories.push(category);
        }
    }
    categories
}

pub(crate) fn capability_summary(categories: &[CapabilityCategory], i18n: &Localization) -> String {
    categories
        .iter()
        .map(|category| category.label(i18n))
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) fn replace_placeholder(mut template: String, name: &str, value: &str) -> String {
    template = template.replace(&format!("{{${name}}}"), value);
    template = template.replace(&format!("{{ ${name} }}"), value);
    template
}

fn compact_permission(permission: &str) -> String {
    permission
        .strip_prefix("steward.")
        .unwrap_or(permission)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_are_grouped_by_user_facing_resource() {
        let capabilities = [
            CapabilityDescriptor::new(CLIPBOARD_WRITE, "host=steward"),
            CapabilityDescriptor::new(FS_READ_TEXT, "host=steward"),
            CapabilityDescriptor::new(
                NET_FETCH,
                "host=example.com;schemes=https;methods=GET;paths=;pathPrefixes=;port=",
            ),
            CapabilityDescriptor::new(EXEC_RUN, "executable=git.exe"),
            CapabilityDescriptor::new(SYSTEM_OPEN_PATH, "host=steward"),
        ];
        let grouped = grouped_capabilities(capabilities.iter());
        assert_eq!(grouped[&CapabilityCategory::Data].len(), 1);
        assert_eq!(grouped[&CapabilityCategory::Files].len(), 1);
        assert_eq!(grouped[&CapabilityCategory::Network].len(), 1);
        assert_eq!(grouped[&CapabilityCategory::Process].len(), 1);
        assert_eq!(grouped[&CapabilityCategory::System].len(), 1);
    }

    #[test]
    fn summaries_name_only_categories_with_sensitive_capabilities() {
        let capabilities = [
            CapabilityDescriptor::new(STORAGE_GET, "host=steward"),
            CapabilityDescriptor::new(FS_READ_TEXT, "host=steward"),
            CapabilityDescriptor::new(FS_WRITE_TEXT, "host=steward"),
            CapabilityDescriptor::new(EXEC_RUN, "executable=git.exe"),
            CapabilityDescriptor::new(FEEDBACK_TOAST, "host=steward"),
        ];
        let categories = sensitive_categories(capabilities.iter());
        assert_eq!(
            categories,
            vec![CapabilityCategory::Files, CapabilityCategory::Process]
        );
        let english = Localization::new_with_language(Some("en")).unwrap();
        assert_eq!(capability_summary(&categories, &english), "Files · Process");
    }

    #[test]
    fn capability_descriptions_follow_the_selected_language() {
        let english = Localization::new_with_language(Some("en")).unwrap();
        let chinese = Localization::new_with_language(Some("zh")).unwrap();
        let english_label = capability_label(CLIPBOARD_HISTORY, &english);
        let chinese_label = capability_label(CLIPBOARD_HISTORY, &chinese);
        assert_eq!(english_label, "Read recent clipboard history");
        assert_eq!(chinese_label, "读取最近的剪贴板历史");
        assert_ne!(english_label, chinese_label);
    }
}
