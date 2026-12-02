//! First-use and incremental capability consent for plugin launches.

use std::{cell::RefCell, rc::Rc};

use anyhow::{Context as _, Result};
use gpui::{div, px, App, FontWeight, ParentElement, Styled};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    dialog::DialogFooter,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, WindowExt as _,
};
use steward_plugin_contract::LaunchRequest;

use crate::{
    capability_ui::{
        capability_label, grouped_capabilities, replace_placeholder, scope_label, sensitivity_label,
    },
    i18n::Localization,
    plugin_management::{PluginCapabilitySnapshot, PluginManagementPort},
    state::AppState,
};

/// Returns true when a consent dialog was shown and launch must wait for the
/// user's decision.
pub(crate) fn request_consent_if_needed(
    cx: &mut App,
    state: &Rc<RefCell<AppState>>,
    request: &LaunchRequest,
) -> Result<bool> {
    let port = state.borrow().services.plugin_management();
    let missing = port.missing_launch_capabilities(&request.plugin_id)?;
    let grantable = missing
        .into_iter()
        .filter(|capability| capability.release_allowed)
        .collect::<Vec<_>>();
    if grantable.is_empty() {
        return Ok(false);
    }

    let window = state
        .borrow()
        .window
        .context("launcher window is unavailable")?;
    let input = ConsentDialogInput {
        state: state.clone(),
        port,
        request: request.clone(),
        plugin_name: request.title.clone(),
        capabilities: grantable,
        i18n: state.borrow().i18n.clone(),
    };
    window
        .update(cx, move |_, window, cx| {
            open_consent_dialog(window, cx, input)
        })
        .context("open plugin capability consent dialog")?;
    Ok(true)
}

struct ConsentDialogInput {
    state: Rc<RefCell<AppState>>,
    port: PluginManagementPort,
    request: LaunchRequest,
    plugin_name: String,
    capabilities: Vec<PluginCapabilitySnapshot>,
    i18n: Rc<Localization>,
}

fn open_consent_dialog(window: &mut gpui::Window, cx: &mut App, input: ConsentDialogInput) {
    let ConsentDialogInput {
        state,
        port,
        request,
        plugin_name,
        capabilities,
        i18n,
    } = input;
    let title = replace_placeholder(
        i18n.translate("settings-plugin-capability-consent-title"),
        "plugin",
        &plugin_name,
    );
    window.open_dialog(cx, move |dialog, _, cx| {
        let grouped =
            grouped_capabilities(capabilities.iter().map(|capability| &capability.descriptor));
        let mut permission_list = v_flex()
            .w_full()
            .max_h(px(420.0))
            .gap_2()
            .overflow_y_scrollbar();
        for (category, descriptors) in grouped {
            let mut group = v_flex().w_full().gap_1().child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .child(category.label(&i18n)),
            );
            for descriptor in descriptors {
                group = group.child(
                    v_flex()
                        .w_full()
                        .gap_1()
                        .p_2()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(capability_label(&descriptor.permission, &i18n)),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{} · {}",
                                    scope_label(&descriptor.scope, &i18n),
                                    sensitivity_label(descriptor.sensitive, &i18n)
                                )),
                        ),
                );
            }
            permission_list = permission_list.child(group);
        }

        let allow_port = port.clone();
        let allow_state = state.clone();
        let allow_request = request.clone();
        dialog
            .title(title.clone())
            .close_button(false)
            .w(px(680.0))
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                i18n.translate("settings-plugin-capability-consent-description"),
                            ),
                    )
                    .child(permission_list),
            )
            .footer(
                DialogFooter::new()
                    .justify_end()
                    .child(
                        Button::new("plugin-capability-consent-cancel")
                            .label(i18n.translate("settings-plugin-capability-consent-cancel"))
                            .outline()
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("plugin-capability-consent-allow")
                            .label(i18n.translate("settings-plugin-capability-consent-allow"))
                            .primary()
                            .on_click(move |_, window, cx| {
                                match allow_port.grant_launch_capabilities(&allow_request.plugin_id)
                                {
                                    Ok(_) => {
                                        window.close_dialog(cx);
                                        crate::handlers::start_plugin_launch(
                                            cx,
                                            &allow_state,
                                            allow_request.clone(),
                                        );
                                    }
                                    Err(error) => {
                                        allow_port.show_error(format!("{error:#}"));
                                    }
                                }
                            }),
                    ),
            )
    });
}
