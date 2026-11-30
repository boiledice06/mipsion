//! The pinned Tauri resolver is invoked inside the publisher fence. Returning
//! from an async command before its resolver runs would leave a late publisher.
use super::{session::*, *};
use std::sync::Arc;
use tauri::{
    Manager,
    ipc::{Invoke, InvokeBody, InvokeResolver, InvokeResponseBody, JavaScriptChannelId, Response},
};

impl Backend {
    fn respond(&self, label: &str, resolver: InvokeResolver, result: Result<String, Error>) {
        let mut s = lock(&self.state);
        if label != s.label || s.retiring || s.recovery_failed {
            return;
        }
        // Keep this fence through the synchronous native resolver handoff.
        // Native queued bodies still retain their ledger credit until receipt
        // or verified destruction; resolver success does not release credit.
        // Rejections also need global credit. When all ordinary rejection
        // credit is saturated, do not create another native response body.
        let rejection = if let Err(error) = result.as_ref() {
            let document = s.document;
            let Ok(token) = s
                .ledger
                .reserve(super::resources::Kind::Reply, document, 0, 0)
            else {
                return;
            };
            let mut failure = Failure {
                schema_version: SCHEMA,
                session: dto::Decimal(self.controller.status().session),
                receipt: protocol::Receipt {
                    token: dto::Decimal(token),
                    document: dto::Decimal(document),
                    epoch: dto::Decimal(0),
                    sequence: dto::Decimal(0),
                    bytes: 0,
                },
                error: *error,
                artifact_consumed: false,
            };
            let encoded = (|| {
                for _ in 0..4 {
                    let body = json(&failure, CONTROL_BYTES)?;
                    if body.len() == failure.receipt.bytes as usize {
                        return Ok(body);
                    }
                    failure.receipt.bytes = body.len() as u32;
                }
                Err(Error::InvalidValue)
            })();
            let Ok(body) = encoded else {
                let _ = s.ledger.rollback(token);
                return;
            };
            if s.ledger.publish(token, body.len()).is_err() {
                return;
            }
            Some(body)
        } else {
            None
        };
        s.publishing += 1;
        drop(s);
        match result {
            Ok(body) => resolver.resolve(Response::new(InvokeResponseBody::Json(body))),
            Err(_) => {
                // Rejection bodies are tiny, but their reservation remains until
                // the frontend has validated and receipted this exact envelope.
                if let Some(body) = rejection {
                    match serde_json::from_str::<serde_json::Value>(&body) {
                        Ok(v) => resolver.reject(v),
                        Err(_) => drop(resolver),
                    }
                }
            }
        }
        let mut s = lock(&self.state);
        s.publishing -= 1;
        self.changed.notify_all();
    }
    pub fn invoke(self: &Arc<Self>, invoke: Invoke) -> bool {
        let command = invoke.message.command();
        if !matches!(
            command,
            "studio_connect" | "studio_call" | "studio_priority" | "studio_ack"
        ) {
            return false;
        }
        let label = invoke.message.webview_ref().label().to_owned();
        let result = (|| {
            let InvokeBody::Json(body) = invoke.message.payload() else {
                return Err(Error::InvalidSchema);
            };
            if body.as_object().is_none_or(|o| o.len() != 1) {
                return Err(Error::InvalidSchema);
            }
            let value = body.get("request").ok_or(Error::InvalidSchema)?;
            match command {
                "studio_connect" => {
                    let id: JavaScriptChannelId = validate::request(value, CONTROL_BYTES)?;
                    let hello = self.connect(&label, id.channel_on(invoke.message.webview()))?;
                    Ok(Some(json(&hello, CONTROL_BYTES)?))
                }
                "studio_call" => {
                    let invalidated =
                        self.admit(&label, validate::request(value, REQUEST_BYTES)?)?;
                    Ok(Some(json(&invalidated, 128)?))
                }
                "studio_ack" => {
                    let reply =
                        self.acknowledge(&label, validate::request(value, CONTROL_BYTES)?)?;
                    Ok(Some(self.publish_control(&label, reply)?))
                }
                "studio_priority" => {
                    let mut rx = self.priority(&label, validate::request(value, CONTROL_BYTES)?)?;
                    let backend = self.clone();
                    let resolver = invoke.resolver.clone();
                    let label = label.clone();
                    tauri::async_runtime::spawn(async move {
                        let result = rx
                            .recv()
                            .await
                            .ok_or(Error::Closed)
                            .and_then(|r| r)
                            .and_then(|r| backend.publish_control(&label, r));
                        backend.respond(&label, resolver, result);
                    });
                    Ok(None)
                }
                _ => unreachable!(),
            }
        })();
        match result {
            Ok(None) => {}
            other => self.respond(&label, invoke.resolver, other.map(|b| b.unwrap())),
        }
        true
    }
    pub fn attach(&self, app: tauri::AppHandle) {
        lock(&self.state).app = Some(app);
    }
    pub fn is_exiting(&self) -> bool {
        lock(&self.state).exiting
    }
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Failure {
    schema_version: u32,
    session: dto::Decimal,
    receipt: protocol::Receipt,
    error: Error,
    artifact_consumed: bool,
}

pub fn register(
    builder: tauri::Builder<tauri::Wry>,
) -> Result<(tauri::Builder<tauri::Wry>, Arc<Backend>), Error> {
    let backend = Backend::start()?;
    let setup = backend.clone();
    let ipc = backend.clone();
    let load = backend.clone();
    let builder = builder
        .setup(move |app| {
            setup.attach(app.handle().clone());
            app.manage(setup.clone());
            Ok(())
        })
        .invoke_handler(move |invoke| ipc.invoke(invoke))
        .on_page_load(move |view, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                load.native_close(view.label(), true);
            }
        });
    Ok((builder, backend))
}
pub fn event(backend: &Backend, app: &tauri::AppHandle, event: tauri::RunEvent) {
    match event {
        tauri::RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::CloseRequested { api, .. },
            ..
        } => {
            api.prevent_close();
            backend.native_close(&label, false);
        }
        tauri::RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Destroyed,
            ..
        } => backend.native_destroyed(app, &label),
        tauri::RunEvent::ExitRequested { api, code, .. } => {
            if !backend.is_exiting() {
                api.prevent_exit();
                // A delayed last-window notification may arrive after the
                // replacement view exists. Normal user window closure was
                // already fenced by CloseRequested above. Only an explicit
                // exit request can initiate a second shutdown here.
                let label = lock(&backend.state).label.clone();
                if explicit_exit(code) {
                    backend.native_close(&label, false);
                }
            }
        }
        _ => {}
    }
}
pub(super) fn explicit_exit(code: Option<i32>) -> bool {
    code.is_some()
}
