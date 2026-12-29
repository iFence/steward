//! The isolated plugin-host child window and host-call loop.

use super::*;

pub(super) fn run_child_window(
    start: PluginProcessStart,
    launch: PluginLaunch,
    plugin_icon: Option<String>,
    data_dir: PathBuf,
    events: ChildEventSink,
) {
    let session_id = start.session_id;
    let initial = start.request;
    let host_plugin_id = initial.plugin_id.clone();
    let secrets = Arc::new(SecretStore::new(&data_dir, &host_plugin_id));
    let audit = CapabilityAuditSink::new(&data_dir, &launch.authorization);
    let grant_gate = RuntimeGrantGate {
        authorization: launch.authorization.clone(),
        data_dir: data_dir.clone(),
    };
    let file_access = FileAccess {
        data_dir: data_dir.clone(),
        plugin_id: launch.authorization.plugin_id.clone(),
        publisher_fingerprint: launch.authorization.publisher_fingerprint.clone(),
        version: launch.authorization.version.clone(),
    };
    let files = FileService::new(file_access.clone());
    let system = SystemService::new(file_access);
    let network_audit: NetworkAudit = {
        let audit = audit.clone();
        Arc::new(move |capability, scope, outcome, detail| {
            audit.record_outcome(capability, scope, outcome, detail);
        })
    };
    let network = NetworkService::new(
        data_dir.clone(),
        launch.authorization.clone(),
        network_audit,
    );
    let (control_tx, control_rx) =
        crossbeam_channel::bounded::<PluginProcessCommand>(HOLIDAY_QUEUE_DEPTH);
    let (picker_tx, picker_rx) =
        crossbeam_channel::bounded::<PathPickerRequest>(HOLIDAY_QUEUE_DEPTH);
    let reader_control = control_tx.clone();
    std::thread::Builder::new()
        .name("steward-plugin-control".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            for line in BufReader::new(stdin.lock()).lines() {
                let Ok(line) = line else {
                    break;
                };
                let Ok(command) = serde_json::from_str::<PluginProcessCommand>(&line) else {
                    tracing::warn!("ignore malformed plugin process command");
                    continue;
                };
                if command.protocol_version != PROTOCOL_VERSION || command.session_id != session_id
                {
                    tracing::warn!("ignore plugin process command for another session");
                    continue;
                }
                if reader_control.send(command).is_err() {
                    return;
                }
            }
            let _ = reader_control.send(PluginProcessCommand {
                protocol_version: PROTOCOL_VERSION,
                session_id,
                action: PluginProcessAction::Close,
            });
        })
        .expect("spawn plugin control reader");

    let nsh_data_dir = data_dir.join(steward_plugin_store::PLUGIN_DATA_DIR);
    let storage_path = nsh_data_dir
        .join(&initial.plugin_id)
        .join("steward-host-storage.json");
    let plugin_storage = Arc::new(Mutex::new(load_plugin_storage(&storage_path)));
    let pending_confirmations = Arc::new(Mutex::new(HashMap::<u64, HostReply>::new()));
    let pending_executions = Arc::new(Mutex::new(HashMap::<u64, HostReply>::new()));
    let host = HostChannel::new();
    host.set_params(launch.params.clone());
    host.handle_open_url({
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |request: OpenUrlRequest| {
            let url = request.url().to_owned();
            let scheme = url
                .split_once(':')
                .map(|(scheme, _)| scheme.to_ascii_lowercase())
                .unwrap_or_default();
            let scope = format!("scheme={scheme}");
            if !gate.allows_scope(SYSTEM_OPEN_URL, &scope) {
                audit.record_outcome(
                    SYSTEM_OPEN_URL,
                    &scope,
                    "denied",
                    "origin=open_url;reason=permission_revoked",
                );
                request.handled();
                return;
            }
            audit.record_outcome(SYSTEM_OPEN_URL, &scope, "allowed", "origin=open_url");
            match crate::launch::open_url(&url) {
                Ok(()) => request.handled(),
                Err(error) => {
                    tracing::warn!(%url, %error, "open approved plugin URL");
                    request.handled();
                }
            }
        }
    });
    host.handle("steward.preferences.get", {
        let preferences = launch.preferences.clone();
        let audit = audit.clone();
        move |call: HostCall| {
            audit.record("steward.preferences.get");
            let request = match parse_call_data::<PreferencesGetRequest>(
                "steward.preferences.get",
                call.data(),
            ) {
                Ok(request) if !request.key.is_empty() && request.key.len() <= 256 => request,
                Ok(_) => {
                    call.reject_code(
                        HostErrorCode::InvalidInput,
                        "steward.preferences.get requires a key of at most 256 bytes",
                    );
                    return;
                }
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            let value = preferences.get(&request.key).cloned().unwrap_or_default();
            call.resolve(value);
        }
    });
    host.handle("steward.preferences.all", {
        let preferences = launch.preferences.clone();
        let audit = audit.clone();
        move |call: HostCall| {
            audit.record("steward.preferences.all");
            if let Err(error) = require_null_payload("steward.preferences.all", call.data()) {
                call.reject_host_error(error);
                return;
            }
            call.resolve(serde_json::to_value(&preferences).unwrap_or_default());
        }
    });
    host.handle("steward.feedback.toast", {
        let events = events.clone();
        let audit = audit.clone();
        let plugin_id = host_plugin_id.clone();
        move |call: HostCall| {
            audit.record("steward.feedback.toast");
            let request =
                match parse_call_data::<ToastRequest>("steward.feedback.toast", call.data()) {
                    Ok(request) => request,
                    Err(error) => {
                        call.reject_host_error(error);
                        return;
                    }
                };
            if request.title.trim().is_empty() || request.message.trim().is_empty() {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "steward.feedback.toast requires title and message strings",
                );
                return;
            };
            if request.title.len() > 128 || request.message.len() > 1024 {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "steward.feedback.toast content exceeds its limit",
                );
                return;
            }
            events.notice(
                session_id,
                PluginNotice {
                    title: request.title,
                    message: request.message,
                    plugin_id: Some(plugin_id.clone()),
                    code: None,
                    level: PluginNoticeLevel::Info,
                    kind: PluginNoticeKind::Toast,
                },
            );
            call.resolve(serde_json::json!({}));
        }
    });
    host.handle("steward.feedback.confirm", {
        let events = events.clone();
        let pending = pending_confirmations.clone();
        let audit = audit.clone();
        let plugin_id = host_plugin_id.clone();
        move |call: HostCall| {
            audit.record("steward.feedback.confirm");
            let request =
                match parse_call_data::<ConfirmRequest>("steward.feedback.confirm", call.data()) {
                    Ok(request) => request,
                    Err(error) => {
                        call.reject_host_error(error);
                        return;
                    }
                };
            if request.title.trim().is_empty() || request.message.trim().is_empty() {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "steward.feedback.confirm requires title and message strings",
                );
                return;
            };
            if request.title.len() > 128 || request.message.len() > 4096 {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "steward.feedback.confirm content exceeds its limit",
                );
                return;
            }
            let confirm_label = request.confirm_label.unwrap_or_else(|| "Confirm".into());
            let cancel_label = request.cancel_label.unwrap_or_else(|| "Cancel".into());
            if confirm_label.len() > 64 || cancel_label.len() > 64 {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "steward.feedback.confirm labels exceed their limit",
                );
                return;
            }
            let Some(reply) = call.into_reply() else {
                return;
            };
            let id = NEXT_CONFIRMATION_ID.fetch_add(1, Ordering::Relaxed);
            let Ok(mut pending) = pending.lock() else {
                reply.reject_code(
                    HostErrorCode::HostFailure,
                    "steward.feedback.confirm state is unavailable",
                );
                return;
            };
            pending.insert(id, reply);
            events.notice(
                session_id,
                PluginNotice {
                    title: request.title,
                    message: request.message,
                    plugin_id: Some(plugin_id.clone()),
                    code: None,
                    level: PluginNoticeLevel::Warning,
                    kind: PluginNoticeKind::Confirmation {
                        id,
                        confirm_label,
                        cancel_label,
                        destructive: request.destructive,
                    },
                },
            );
        }
    });
    host.handle("steward.feedback.progress", {
        let progress_host = host.clone();
        let audit = audit.clone();
        move |call: HostCall| {
            audit.record("steward.feedback.progress");
            let request = match parse_call_data::<ProgressRequest>(
                "steward.feedback.progress",
                call.data(),
            ) {
                Ok(request) => request,
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            if request.id.is_empty() || request.id.len() > 128 {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "steward.feedback.progress requires a bounded id string",
                );
                return;
            }
            if request.message.len() > 1024 {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "steward.feedback.progress requires a bounded message string",
                );
                return;
            }
            if request
                .current
                .zip(request.total)
                .is_some_and(|(current, total)| current > total)
            {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "progress current must not exceed total",
                );
                return;
            }
            let payload = serde_json::json!({
                "id": request.id,
                "message": request.message,
                "current": request.current,
                "total": request.total,
            });
            let _ = progress_host.send("steward.progress", payload);
            call.resolve(serde_json::json!({}));
        }
    });
    host.handle("steward.clipboard.history", {
        let data_dir = data_dir.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call| {
            let Some(call) =
                require_runtime_grant(&gate, &audit, call, "steward.clipboard.history")
            else {
                return;
            };
            audit.record("steward.clipboard.history");
            if let Err(error) = require_null_payload("steward.clipboard.history", call.data()) {
                call.reject_host_error(error);
                return;
            }
            let entries = crate::clipboard_history::entries_for_plugin(&data_dir);
            call.resolve(serde_json::to_value(entries).unwrap_or_default());
        }
    });
    host.handle("steward.clipboard.write", {
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, "steward.clipboard.write")
            else {
                return;
            };
            audit.record("steward.clipboard.write");
            let request = match parse_call_data::<ClipboardWriteRequest>(
                "steward.clipboard.write",
                call.data(),
            ) {
                Ok(request) => request,
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            if request.text.len() > 100_000 {
                call.reject_code(
                    HostErrorCode::ResourceExhausted,
                    "clipboard text exceeds the 100000 byte limit",
                );
                return;
            }
            match arboard::Clipboard::new()
                .and_then(|mut clipboard| clipboard.set_text(request.text))
            {
                Ok(()) => call.resolve(serde_json::json!({})),
                Err(error) => call.reject_code(
                    HostErrorCode::HostFailure,
                    format!("write clipboard text: {error}"),
                ),
            }
        }
    });
    host.handle("steward.storage.get", {
        let storage = plugin_storage.clone();
        let audit = audit.clone();
        move |call| {
            audit.record("steward.storage.get");
            let request =
                match parse_call_data::<StorageGetRequest>("steward.storage.get", call.data()) {
                    Ok(request) => request,
                    Err(error) => {
                        call.reject_host_error(error);
                        return;
                    }
                };
            if request.key.is_empty() || request.key.len() > 256 {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "steward.storage.get requires a bounded key string",
                );
                return;
            };
            let value = storage
                .lock()
                .ok()
                .and_then(|storage| storage.get(&request.key).cloned());
            call.resolve(value.map_or(serde_json::Value::Null, serde_json::Value::String));
        }
    });
    host.handle("steward.storage.set", {
        let storage = plugin_storage.clone();
        let storage_path = storage_path.clone();
        let audit = audit.clone();
        move |call| {
            audit.record("steward.storage.set");
            let request =
                match parse_call_data::<StorageSetRequest>("steward.storage.set", call.data()) {
                    Ok(request) => request,
                    Err(error) => {
                        call.reject_host_error(error);
                        return;
                    }
                };
            if request.key.is_empty() || request.key.len() > 256 {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "plugin storage key must contain 1 to 256 bytes",
                );
                return;
            }
            if request.value.len() > 1024 * 1024 {
                call.reject_code(
                    HostErrorCode::ResourceExhausted,
                    "plugin storage value exceeds the 1 MiB limit",
                );
                return;
            }
            let result = storage
                .lock()
                .map_err(|_| "plugin storage lock poisoned".to_owned())
                .and_then(|mut storage| {
                    storage.insert(request.key, request.value);
                    persist_plugin_storage(&storage_path, &storage)
                });
            match result {
                Ok(()) => call.resolve(serde_json::json!({})),
                Err(error) => call.reject_code(
                    HostErrorCode::HostFailure,
                    format!("write plugin storage: {error}"),
                ),
            }
        }
    });
    host.handle("steward.secrets.get", {
        let secrets = secrets.clone();
        let audit = audit.clone();
        move |call| {
            audit.record("steward.secrets.get");
            let request =
                match parse_call_data::<SecretGetRequest>("steward.secrets.get", call.data()) {
                    Ok(request) => request,
                    Err(error) => {
                        call.reject_host_error(error);
                        return;
                    }
                };
            match secrets.get(&request.key) {
                Ok(value) => {
                    call.resolve(value.map_or(serde_json::Value::Null, serde_json::Value::String))
                }
                Err(error) => reject_secret_store_error(call, error),
            }
        }
    });
    host.handle("steward.secrets.set", {
        let secrets = secrets.clone();
        let audit = audit.clone();
        move |call| {
            audit.record("steward.secrets.set");
            let request =
                match parse_call_data::<SecretSetRequest>("steward.secrets.set", call.data()) {
                    Ok(request) => request,
                    Err(error) => {
                        call.reject_host_error(error);
                        return;
                    }
                };
            match secrets.set(&request.key, &request.value) {
                Ok(()) => call.resolve(serde_json::json!({})),
                Err(error) => reject_secret_store_error(call, error),
            }
        }
    });
    host.handle("steward.secrets.delete", {
        let secrets = secrets.clone();
        let audit = audit.clone();
        move |call| {
            audit.record("steward.secrets.delete");
            let request =
                match parse_call_data::<SecretDeleteRequest>("steward.secrets.delete", call.data())
                {
                    Ok(request) => request,
                    Err(error) => {
                        call.reject_host_error(error);
                        return;
                    }
                };
            match secrets.delete(&request.key) {
                Ok(deleted) => call.resolve(serde_json::json!({ "deleted": deleted })),
                Err(error) => reject_secret_store_error(call, error),
            }
        }
    });
    host.handle("steward.secrets.list", {
        let secrets = secrets.clone();
        let audit = audit.clone();
        move |call| {
            audit.record("steward.secrets.list");
            if let Err(error) = require_null_payload("steward.secrets.list", call.data()) {
                call.reject_host_error(error);
                return;
            }
            match secrets.list() {
                Ok(keys) => call.resolve(serde_json::to_value(keys).unwrap_or_default()),
                Err(error) => reject_secret_store_error(call, error),
            }
        }
    });
    host.handle("steward.calendar.holidays", {
        let cache_dir = data_dir.join("calendar-holidays");
        let worker = Arc::new(OnceLock::new());
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call| {
            let Some(call) =
                require_runtime_grant(&gate, &audit, call, "steward.calendar.holidays")
            else {
                return;
            };
            audit.record("steward.calendar.holidays");
            let request = match parse_call_data::<CalendarHolidaysRequest>(
                "steward.calendar.holidays",
                call.data(),
            ) {
                Ok(request) => request,
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            let Some(reply) = call.into_reply() else {
                return;
            };
            let sender = worker.get_or_init(|| start_holiday_worker(cache_dir.clone()));
            let request = HolidayRequest {
                year: request.year,
                reply,
            };
            match sender.try_send(request) {
                Ok(()) => {}
                Err(crossbeam_channel::TrySendError::Full(request)) => {
                    request.reply.reject_code(
                        HostErrorCode::ResourceExhausted,
                        "steward.calendar.holidays is busy; retry later",
                    );
                }
                Err(crossbeam_channel::TrySendError::Disconnected(request)) => {
                    request.reply.reject_code(
                        HostErrorCode::HostFailure,
                        "steward.calendar.holidays host worker is unavailable",
                    );
                }
            }
        }
    });
    host.handle(FS_PICK, {
        let picker = picker_tx.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, FS_PICK) else {
                return;
            };
            audit.record(FS_PICK);
            let request = match parse_call_data::<PathPickRequest>(FS_PICK, call.data()) {
                Ok(request) => request,
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            let mode = match request.mode {
                PathPickMode::FolderRead => PickerMode::FolderRead,
                PathPickMode::FolderWrite => PickerMode::FolderWrite,
                PathPickMode::FileRead => PickerMode::FileRead,
            };
            let Some(reply) = call.into_reply() else {
                return;
            };
            match picker.try_send(PathPickerRequest { mode, reply }) {
                Ok(()) => {}
                Err(crossbeam_channel::TrySendError::Full(request))
                | Err(crossbeam_channel::TrySendError::Disconnected(request)) => {
                    request
                        .reply
                        .reject_code(HostErrorCode::ResourceExhausted, "the picker is busy");
                }
            }
        }
    });
    host.handle(FS_CANCEL_WALK, {
        let files = files.clone();
        let audit = audit.clone();
        move |call: HostCall| {
            audit.record(FS_CANCEL_WALK);
            let request = match parse_call_data::<CancelWalkRequest>(FS_CANCEL_WALK, call.data()) {
                Ok(request) if !request.id.is_empty() && request.id.len() <= 128 => request,
                Ok(_) => {
                    call.reject_code(
                        HostErrorCode::InvalidInput,
                        "cancelWalk requires a bounded id string",
                    );
                    return;
                }
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            let cancelled = files.cancel_walk(&request.id);
            call.resolve(serde_json::json!({ "cancelled": cancelled }));
        }
    });
    host.handle(FS_WALK, {
        let files = files.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, FS_WALK) else {
                return;
            };
            audit.record(FS_WALK);
            let request = match parse_call_data::<WalkRequest>(FS_WALK, call.data()) {
                Ok(request) => request,
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            if request.id.is_empty() || request.root.is_empty() {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "walk requires id and root strings",
                );
                return;
            }
            let Some(reply) = call.into_reply() else {
                return;
            };
            files.enqueue_walk(
                request.id,
                request.root,
                request.max_results.unwrap_or(DEFAULT_WALK_RESULTS),
                request.max_depth.unwrap_or(DEFAULT_WALK_DEPTH),
                request.timeout_ms.unwrap_or(DEFAULT_WALK_TIMEOUT_MS),
                reply,
            );
        }
    });
    host.handle(FS_READ_TEXT, {
        let files = files.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, FS_READ_TEXT) else {
                return;
            };
            audit.record(FS_READ_TEXT);
            let request = match parse_call_data::<ReadTextRequest>(FS_READ_TEXT, call.data()) {
                Ok(request) => request,
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            if request.path.is_empty() {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "readText requires a path string",
                );
                return;
            }
            let Some(reply) = call.into_reply() else {
                return;
            };
            files.enqueue_read(
                request.path,
                request.max_bytes.unwrap_or(DEFAULT_READ_BYTES),
                reply,
            );
        }
    });
    host.handle(FS_WRITE_TEXT, {
        let files = files.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, FS_WRITE_TEXT) else {
                return;
            };
            audit.record(FS_WRITE_TEXT);
            let request = match parse_call_data::<WriteTextRequest>(FS_WRITE_TEXT, call.data()) {
                Ok(request) => request,
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            if request.path.is_empty() {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "writeText requires a path string",
                );
                return;
            }
            let Some(reply) = call.into_reply() else {
                return;
            };
            files.enqueue_write(request.path, request.contents, reply);
        }
    });
    host.handle(FS_GRANTS, {
        let files = files.clone();
        let audit = audit.clone();
        move |call: HostCall| {
            audit.record(FS_GRANTS);
            if let Err(error) = require_null_payload(FS_GRANTS, call.data()) {
                call.reject_host_error(error);
                return;
            }
            let Some(reply) = call.into_reply() else {
                return;
            };
            files.enqueue_grants(reply);
        }
    });
    host.handle(SYSTEM_OPEN_PATH, {
        let system = system.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, SYSTEM_OPEN_PATH) else {
                return;
            };
            audit.record(SYSTEM_OPEN_PATH);
            let request = match parse_call_data::<SystemPathRequest>(SYSTEM_OPEN_PATH, call.data())
            {
                Ok(request) => request,
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            if request.path.is_empty() {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "openPath requires a path string",
                );
                return;
            }
            let Some(reply) = call.into_reply() else {
                return;
            };
            system.enqueue_open_path(request.path, reply);
        }
    });
    host.handle(SYSTEM_REVEAL_PATH, {
        let system = system.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, SYSTEM_REVEAL_PATH) else {
                return;
            };
            audit.record(SYSTEM_REVEAL_PATH);
            let request =
                match parse_call_data::<SystemPathRequest>(SYSTEM_REVEAL_PATH, call.data()) {
                    Ok(request) => request,
                    Err(error) => {
                        call.reject_host_error(error);
                        return;
                    }
                };
            if request.path.is_empty() {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "revealPath requires a path string",
                );
                return;
            }
            let Some(reply) = call.into_reply() else {
                return;
            };
            system.enqueue_reveal_path(request.path, reply);
        }
    });
    host.handle(SYSTEM_APPLICATIONS, {
        let system = system.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, SYSTEM_APPLICATIONS) else {
                return;
            };
            audit.record(SYSTEM_APPLICATIONS);
            if let Err(error) = require_null_payload(SYSTEM_APPLICATIONS, call.data()) {
                call.reject_host_error(error);
                return;
            }
            let Some(reply) = call.into_reply() else {
                return;
            };
            system.enqueue_list_applications(reply);
        }
    });
    host.handle(SYSTEM_OPEN_WITH, {
        let system = system.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, SYSTEM_OPEN_WITH) else {
                return;
            };
            audit.record(SYSTEM_OPEN_WITH);
            let request =
                match parse_call_data::<SystemOpenWithRequest>(SYSTEM_OPEN_WITH, call.data()) {
                    Ok(request) => request,
                    Err(error) => {
                        call.reject_host_error(error);
                        return;
                    }
                };
            if request.application_id.is_empty() || request.path.is_empty() {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "openWith requires applicationId and path strings",
                );
                return;
            }
            let Some(reply) = call.into_reply() else {
                return;
            };
            system.enqueue_open_with(request.application_id, request.path, reply);
        }
    });
    host.handle(NET_FETCH, {
        let network = network.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, NET_FETCH) else {
                return;
            };
            audit.record(NET_FETCH);
            let request = match NetworkRequest::from_value(call.data()) {
                Ok(request) => request,
                Err(error) => {
                    call.reject_host_error(error.into_host_error());
                    return;
                }
            };
            let Some(reply) = call.into_reply() else {
                return;
            };
            network.enqueue(request, reply);
        }
    });
    host.handle(EXEC_RUN, {
        let events = events.clone();
        let pending = pending_executions.clone();
        let audit = audit.clone();
        let gate = grant_gate.clone();
        move |call: HostCall| {
            let Some(call) = require_runtime_grant(&gate, &audit, call, EXEC_RUN) else {
                return;
            };
            audit.record(EXEC_RUN);
            let request = match parse_execution_request(call.data()) {
                Ok(request) => request,
                Err(error) => {
                    call.reject_code(HostErrorCode::InvalidInput, error);
                    return;
                }
            };
            let request_id = request.request_id;
            let Some(reply) = call.into_reply() else {
                return;
            };
            let Ok(mut pending) = pending.lock() else {
                reply.reject_code(
                    HostErrorCode::HostFailure,
                    "controlled process state is unavailable",
                );
                return;
            };
            if pending.len() >= 64 {
                reply.reject_code(
                    HostErrorCode::ResourceExhausted,
                    "too many controlled processes are pending",
                );
                return;
            }
            if pending.contains_key(&request_id) {
                reply.reject_code(
                    HostErrorCode::InvalidInput,
                    "process request id is already active",
                );
                return;
            }
            pending.insert(request_id, reply);
            drop(pending);
            events.execution_request(session_id, request);
        }
    });
    host.handle(EXEC_CANCEL, {
        let events = events.clone();
        let pending = pending_executions.clone();
        let audit = audit.clone();
        move |call: HostCall| {
            audit.record(EXEC_CANCEL);
            let request = match parse_call_data::<ExecutionCancelRequest>(EXEC_CANCEL, call.data())
            {
                Ok(request) if request.request_id > 0 => request,
                Ok(_) => {
                    call.reject_code(
                        HostErrorCode::InvalidInput,
                        "cancelProcess requires a positive requestId",
                    );
                    return;
                }
                Err(error) => {
                    call.reject_host_error(error);
                    return;
                }
            };
            let exists = pending
                .lock()
                .map(|pending| pending.contains_key(&request.request_id))
                .unwrap_or(false);
            if exists {
                events.execution_cancel(session_id, request.request_id);
            }
            call.resolve(serde_json::json!({ "cancelled": exists }));
        }
    });
    host.handle(NAVIGATION_BACK, {
        let control = control_tx.clone();
        let audit = audit.clone();
        move |call| {
            audit.record(NAVIGATION_BACK);
            if let Err(error) = require_null_payload(NAVIGATION_BACK, call.data()) {
                call.reject_host_error(error);
                return;
            }
            let _ = control.try_send(PluginProcessCommand {
                protocol_version: PROTOCOL_VERSION,
                session_id,
                action: PluginProcessAction::Back,
            });
            call.resolve(serde_json::json!({}));
        }
    });
    host.handle(NAVIGATION_CLOSE, {
        let control = control_tx.clone();
        let audit = audit.clone();
        move |call| {
            audit.record(NAVIGATION_CLOSE);
            if let Err(error) = require_null_payload(NAVIGATION_CLOSE, call.data()) {
                call.reject_host_error(error);
                return;
            }
            let _ = control.try_send(PluginProcessCommand {
                protocol_version: PROTOCOL_VERSION,
                session_id,
                action: PluginProcessAction::Close,
            });
            call.resolve(serde_json::json!({}));
        }
    });
    host.handle("steward.window.close", {
        let control = control_tx.clone();
        let audit = audit.clone();
        move |call| {
            audit.record("steward.window.close");
            if let Err(error) = require_null_payload("steward.window.close", call.data()) {
                call.reject_host_error(error);
                return;
            }
            let _ = control.try_send(PluginProcessCommand {
                protocol_version: PROTOCOL_VERSION,
                session_id,
                action: PluginProcessAction::Back,
            });
            call.resolve(serde_json::json!({}));
        }
    });
    host.handle(NAVIGATION_SET_TITLE, {
        let control = control_tx.clone();
        let audit = audit.clone();
        move |call| {
            audit.record(NAVIGATION_SET_TITLE);
            let request =
                match parse_call_data::<SetTitleRequest>(NAVIGATION_SET_TITLE, call.data()) {
                    Ok(request) => request,
                    Err(error) => {
                        call.reject_host_error(error);
                        return;
                    }
                };
            let title = request.title.trim();
            if title.is_empty() || title.len() > 128 {
                call.reject_code(
                    HostErrorCode::InvalidInput,
                    "setTitle requires a non-empty title of at most 128 bytes",
                );
                return;
            }
            let _ = control.try_send(PluginProcessCommand {
                protocol_version: PROTOCOL_VERSION,
                session_id,
                action: PluginProcessAction::SetTitle {
                    title: title.to_owned(),
                },
            });
            call.resolve(serde_json::json!({}));
        }
    });

    let ui_pending_confirmations = pending_confirmations.clone();
    let ui_pending_executions = pending_executions.clone();
    gpui_platform::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run({
            let host = host.clone();
            move |cx: &mut App| {
                nsh_platform_gpui::set_ui_sets(vec![nsh_base::registry()]);
                let plugin_id = initial.plugin_id.clone();
                let title = initial.title.clone();
                let app_id = launch.app_id.clone();
                let package = launch.package;
                let presentation = initial.presentation;
                let embedded = presentation == PresentationMode::Embedded;
                let width = if embedded {
                    PLUGIN_EMBEDDED_WIDTH
                } else {
                    PLUGIN_WINDOW_WIDTH
                };
                let height = if embedded {
                    PLUGIN_EMBEDDED_HEIGHT
                } else {
                    PLUGIN_WINDOW_HEIGHT
                };
                let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
                let fatal_error = Arc::new(Mutex::new(None::<String>));
                let healthy = Arc::new(AtomicBool::new(false));
                let first_frame_reported = Arc::new(AtomicBool::new(false));
                let escape_requested = Arc::new(AtomicBool::new(false));
                let request = initial.clone();
                let opening = cx.open_window(plugin_window_options(presentation, title, bounds), {
                    let host = host.clone();
                    let events = events.clone();
                    let fatal_error = fatal_error.clone();
                    let healthy = healthy.clone();
                    let first_frame_reported = first_frame_reported.clone();
                    let escape_requested = escape_requested.clone();
                    move |window, cx| {
                        let window_icon = plugin_icon
                            .as_deref()
                            .and_then(|icon| crate::platform::WindowIcon::from_svg(window, icon))
                            .or_else(|| {
                                crate::platform::WindowIcon::from_svg(window, crate::icons::PLUGIN)
                            });
                        if let Some(icon) = &window_icon {
                            icon.apply(window);
                        }
                        let app = cx.new(|cx| {
                            let options = AppOptions {
                                app_id,
                                title: plugin_id.clone(),
                                data_dir: Some(nsh_data_dir.clone().join(&request.plugin_id)),
                                // Steward owns the GPUI window. Let NSH
                                // mount the bundle root inside this AppView
                                // instead of opening an implicit second
                                // desktop window that has no host content.
                                inline_root: true,
                                limits: plugin_limits(),
                                host: host.clone(),
                                ..AppOptions::default()
                            };
                            let view = new_view(options, window, cx);
                            view.on_app_error({
                                let events = events.clone();
                                let fatal_error = fatal_error.clone();
                                let healthy = healthy.clone();
                                let request = request.clone();
                                move |error| {
                                    tracing::error!(
                                        plugin_id = %request.plugin_id,
                                        error = %error,
                                        fatal = error.is_fatal(),
                                        "plugin application error"
                                    );
                                    if error.is_fatal() {
                                        let message = error.to_string();
                                        if let Ok(mut fatal) = fatal_error.lock() {
                                            if fatal.is_none() {
                                                *fatal = Some(message.clone());
                                                events.failed(
                                                    session_id,
                                                    if healthy.load(Ordering::Relaxed) {
                                                        PluginErrorCode::RuntimeError
                                                    } else {
                                                        PluginErrorCode::FirstFrameFailed
                                                    },
                                                    message,
                                                );
                                            }
                                        }
                                    }
                                }
                            });
                            view.run_package(&package);
                            view.focus_handle(cx).focus(window, cx);
                            let _ = host
                                .send("steward.visibility", serde_json::json!({ "visible": true }));
                            let visibility_host = host.clone();
                            let visibility_events = events.clone();
                            cx.observe_window_activation(window, move |_, window, _| {
                                let visible = window.is_window_active();
                                let _ = visibility_host.send(
                                    "steward.visibility",
                                    serde_json::json!({ "visible": visible }),
                                );
                                visibility_events.presentation(
                                    session_id,
                                    PluginPresentationEvent::VisibilityChanged { visible },
                                );
                            })
                            .detach();
                            view
                        });
                        cx.new(|_| PluginFrameView {
                            app,
                            session_id,
                            events: events.clone(),
                            embedded,
                            _window_icon: window_icon,
                            escape_requested: escape_requested.clone(),
                            fatal_error: fatal_error.clone(),
                            first_frame_reported: first_frame_reported.clone(),
                            healthy: healthy.clone(),
                        })
                    }
                });
                cx.spawn(async move |cx| match opening.await {
                    Ok(handle) => {
                        if embedded {
                            let shown = handle.update(cx, |_, window, _| {
                                crate::platform::show(window, width, height)
                            });
                            if shown.is_ok() {
                                cx.update(|cx| cx.activate(true));
                            }
                        }
                        let close_events = events.clone();
                        cx.update(|cx| {
                            cx.on_window_closed(move |_, _| {
                                close_events.presentation_and_flush(
                                    session_id,
                                    PluginPresentationEvent::Close,
                                );
                            })
                            .detach();
                        });

                        let timeout_events = events.clone();
                        let timeout_first_frame = first_frame_reported.clone();
                        let timeout_fatal = fatal_error.clone();
                        cx.spawn(async move |cx| {
                            cx.background_executor().timer(FIRST_FRAME_TIMEOUT).await;
                            if !timeout_first_frame.load(Ordering::Acquire)
                                && timeout_fatal
                                    .lock()
                                    .map(|fatal| fatal.is_none())
                                    .unwrap_or(false)
                            {
                                timeout_events.failed(
                                    session_id,
                                    PluginErrorCode::FirstFrameFailed,
                                    "plugin did not render its first frame within 2 seconds",
                                );
                            }
                        })
                        .detach();

                        let control_host = host.clone();
                        let control_confirmations = ui_pending_confirmations.clone();
                        let control_executions = ui_pending_executions.clone();
                        let control_events = events.clone();
                        cx.spawn(async move |cx| loop {
                            if embedded && escape_requested.swap(false, Ordering::AcqRel) {
                                control_events.presentation_and_flush(
                                    session_id,
                                    PluginPresentationEvent::Back,
                                );
                                let _ = handle.update(cx, |_, window, _| {
                                    window.remove_window();
                                });
                                cx.update(|cx| cx.quit());
                                return;
                            }
                            while let Ok(command) = control_rx.try_recv() {
                                match command.action {
                                    PluginProcessAction::Command { command, input } => {
                                        let _ = control_host.send(
                                            "steward.command",
                                            serde_json::json!({
                                                "command": command,
                                                "input": input,
                                            }),
                                        );
                                    }
                                    PluginProcessAction::Theme { accent, dark } => {
                                        let _ = control_host.send(
                                            "steward.theme",
                                            serde_json::json!({ "accent": accent, "dark": dark }),
                                        );
                                    }
                                    PluginProcessAction::Focus => {
                                        let _ = handle.update(cx, |_, window, _| {
                                            crate::platform::show(window, width, height);
                                        });
                                        cx.update(|cx| cx.activate(true));
                                    }
                                    PluginProcessAction::Back => {
                                        control_events.presentation_and_flush(
                                            session_id,
                                            PluginPresentationEvent::Back,
                                        );
                                        let _ = handle.update(cx, |_, window, _| {
                                            window.remove_window();
                                        });
                                        cx.update(|cx| cx.quit());
                                        return;
                                    }
                                    PluginProcessAction::Close => {
                                        control_events.presentation_and_flush(
                                            session_id,
                                            PluginPresentationEvent::Close,
                                        );
                                        let _ = handle.update(cx, |_, window, _| {
                                            window.remove_window();
                                        });
                                        cx.update(|cx| cx.quit());
                                        return;
                                    }
                                    PluginProcessAction::SetTitle { title } => {
                                        let _ = handle.update(cx, |_, window, _| {
                                            window.set_window_title(&title);
                                        });
                                        control_events.presentation(
                                            session_id,
                                            PluginPresentationEvent::TitleChanged { title },
                                        );
                                    }
                                    PluginProcessAction::ResolveConfirmation { id, confirmed } => {
                                        if let Ok(mut pending) = control_confirmations.lock() {
                                            if let Some(reply) = pending.remove(&id) {
                                                if confirmed {
                                                    reply.resolve(
                                                        serde_json::json!({ "confirmed": true }),
                                                    );
                                                } else {
                                                    reply.reject_code(
                                                        HostErrorCode::ConfirmationDenied,
                                                        "confirmation denied",
                                                    );
                                                }
                                            }
                                        }
                                    }
                                    PluginProcessAction::ResolveExecution {
                                        request_id,
                                        result,
                                    } => {
                                        if let Ok(mut pending) = control_executions.lock() {
                                            if let Some(reply) = pending.remove(&request_id) {
                                                resolve_execution_reply(reply, result);
                                            }
                                        }
                                    }
                                }
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(20))
                                .await;
                        })
                        .detach();

                        let picker_files = files.clone();
                        cx.spawn(async move |cx| loop {
                            while let Ok(request) = picker_rx.try_recv() {
                                let files = picker_files.clone();
                                let paths = cx.update(|cx| {
                                    cx.prompt_for_paths(PathPromptOptions {
                                        files: request.mode.selects_files(),
                                        directories: !request.mode.selects_files(),
                                        multiple: false,
                                        prompt: Some("Select".into()),
                                    })
                                });
                                cx.spawn(async move |_| {
                                    let selected = match paths.await {
                                        Ok(Ok(Some(paths))) => paths.into_iter().next(),
                                        Ok(Ok(None)) => None,
                                        Ok(Err(error)) => {
                                            request.reply.reject_code(
                                                HostErrorCode::HostFailure,
                                                format!("open the system picker: {error}"),
                                            );
                                            return;
                                        }
                                        Err(_) => {
                                            request.reply.reject_code(
                                                HostErrorCode::HostFailure,
                                                "the system picker closed unexpectedly",
                                            );
                                            return;
                                        }
                                    };
                                    let Some(selected) = selected else {
                                        request.reply.reject_code(
                                            HostErrorCode::Cancelled,
                                            "path selection was cancelled",
                                        );
                                        return;
                                    };
                                    match files.picker_grant(&selected, request.mode) {
                                        Ok(path) => request.reply.resolve(serde_json::json!({
                                            "path": display_path(&path),
                                        })),
                                        Err(error) => {
                                            request.reply.reject_host_error(error.into_host_error())
                                        }
                                    }
                                })
                                .detach();
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(20))
                                .await;
                        })
                        .detach();
                    }
                    Err(error) => {
                        let message = format!("open plugin window: {error:#}");
                        tracing::error!(error = %message, "failed to open plugin window");
                        events.failed(session_id, PluginErrorCode::HostFailure, message);
                        cx.update(|cx| cx.quit());
                    }
                })
                .detach();
            }
        });
}
