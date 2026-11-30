use super::{dto::*, protocol::*, resources::Kind, session::*, *};
use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use tauri::Manager;

impl Backend {
    pub fn acknowledge(&self, label: &str, ack: Ack) -> Result<ControlReply, Error> {
        if ack.schema_version != SCHEMA || ack.receipts.len() > 20 {
            return Err(Error::InvalidSchema);
        }
        let mut s = lock(&self.state);
        Self::check(
            &s,
            label,
            ack.session.0,
            ack.document.0,
            self.controller.status().session,
        )?;
        // Validate the whole transaction on a fixed-size copy, then commit once.
        let mut ledger = s.ledger.clone();
        let mut released = 0;
        if let Some(previous) = ack.previous {
            if ledger.kind(previous.token.0) != Some(Kind::Ack) {
                return Err(Error::InvalidAck);
            }
            ledger.receipt(
                previous.token.0,
                previous.document.0,
                previous.epoch.0,
                previous.sequence.0,
                previous.bytes as usize,
            )?;
        }
        for r in ack.receipts {
            if r.document.0 != s.document || ledger.kind(r.token.0) == Some(Kind::Ack) {
                return Err(Error::InvalidAck);
            }
            released += u32::from(ledger.receipt(
                r.token.0,
                r.document.0,
                r.epoch.0,
                r.sequence.0,
                r.bytes as usize,
            )?);
        }
        let token = ledger.reserve(Kind::Ack, s.document, 0, 0)?;
        s.ledger = ledger;
        drop(s);
        self.changed.notify_all();
        // ACK's own response is settled by the next ACK's previous field; no
        // timer or ACK-of-ACK loop is generated while the connection is idle.
        self.control_reply(
            ack.document.0,
            token,
            0,
            Ok(ControlResult::Ack { released }),
            None,
        )
    }
    pub fn priority(
        &self,
        label: &str,
        r: PriorityRequest,
    ) -> Result<tauri::async_runtime::Receiver<Result<ControlReply, Error>>, Error> {
        if r.schema_version != SCHEMA || r.request_id.0 == 0 {
            return Err(Error::InvalidSchema);
        }
        let mut s = lock(&self.state);
        Self::check(
            &s,
            label,
            r.session.0,
            r.document.0,
            self.controller.status().session,
        )?;
        fresh_request(s.high_request, s.request_bits, r.request_id.0)?;
        let kind = match r.action {
            Priority::Pause => Kind::Pause,
            Priority::Shutdown | Priority::Close => Kind::Shutdown,
            _ => Kind::Resync,
        };
        if s.lifecycle.is_some()
            && !matches!(
                r.action,
                Priority::Pause
                    | Priority::Subscribe { .. }
                    | Priority::Resync { .. }
                    | Priority::Dispose
            )
        {
            return Err(Error::Busy);
        }
        let document = s.document;
        let token = s.ledger.reserve(kind, document, 0, r.request_id.0)?;
        let (high, bits) = accept_request_bits(s.high_request, s.request_bits, r.request_id.0);
        s.high_request = high;
        s.request_bits = bits;
        let (tx, rx) = tauri::async_runtime::channel(1);
        let doc = s.document;
        let id = r.request_id.0;
        match r.action {
            Priority::Pause => {
                s.fence = s.high_request;
                s.assembly_cancel = true;
                s.pause = Some(PauseJob {
                    document: doc,
                    token,
                    request: id,
                    reply: tx,
                });
            }
            Priority::Shutdown | Priority::Close => {
                s.fence = s.high_request;
                s.assembly_cancel = true;
                if matches!(r.action, Priority::Close) {
                    s.close_requested = true;
                }
                s.lifecycle = Some(ControlJob {
                    document: doc,
                    token,
                    request: id,
                    operation: Lifecycle::Shutdown,
                    reply: Some(tx),
                });
            }
            Priority::RecoverView => {
                s.fence = s.high_request;
                s.assembly_cancel = true;
                s.lifecycle = Some(ControlJob {
                    document: doc,
                    token,
                    request: id,
                    operation: Lifecycle::Recover,
                    reply: Some(tx),
                });
            }
            Priority::RecoverHistory => {
                s.lifecycle = Some(ControlJob {
                    document: doc,
                    token,
                    request: id,
                    operation: Lifecycle::RecoverHistory,
                    reply: Some(tx),
                });
            }
            Priority::Dispose => {
                let epoch = s.epoch;
                s.ledger.retire_epoch(doc, epoch);
                s.stream = None;
                drop(s);
                let result = self.control_reply(doc, token, id, Ok(ControlResult::Disposed), None);
                let _ = tx.try_send(result);
                return Ok(rx);
            }
            Priority::Subscribe { generation, first } | Priority::Resync { generation, first } => {
                if generation.0 > self.controller.status().generation {
                    let _ = s.ledger.rollback(token);
                    return Err(Error::StaleGeneration);
                }
                if first.0 == 0 {
                    let _ = s.ledger.rollback(token);
                    return Err(Error::InvalidValue);
                }
                let old = s.epoch;
                s.ledger.retire_epoch(doc, old);
                s.epoch = s.epoch.checked_add(1).ok_or(Error::CounterExhausted)?;
                let epoch = s.epoch;
                s.stream = Some(Stream {
                    epoch,
                    generation: generation.0,
                    next: first.0,
                    sequence: 0,
                    sent_generation: 0,
                    last_status: None,
                });
                drop(s);
                let result = self.snapshot(true).and_then(|cutover| {
                    self.control_reply(
                        doc,
                        token,
                        id,
                        Ok(ControlResult::Subscribed {
                            epoch: Decimal(epoch),
                            cutover,
                        }),
                        None,
                    )
                });
                let _ = tx.try_send(result);
                self.changed.notify_all();
                return Ok(rx);
            }
        }
        self.changed.notify_all();
        Ok(rx)
    }
    pub(super) fn control_reply(
        &self,
        document: u64,
        token: u64,
        request: u64,
        result: Result<ControlResult, Error>,
        stopped: Option<crate::simulation::Status>,
    ) -> Result<ControlReply, Error> {
        let (revision, current) = self.stamped_status()?;
        Ok(ControlReply {
            delivery: {
                let s = lock(&self.state);
                let mut m = s.ledger.metrics();
                m.publishing = s.publishing;
                m
            },
            schema_version: SCHEMA,
            session: Decimal(self.controller.status().session),
            receipt: Receipt {
                token: Decimal(token),
                document: Decimal(document),
                epoch: Decimal(0),
                sequence: Decimal(request),
                bytes: 0,
            },
            status_revision: Decimal(revision),
            current,
            stopped: stopped.wire()?,
            result: match result {
                Ok(v) => WordResult::Ok(v),
                Err(e) => WordResult::Err(e),
            },
        })
    }
    pub fn publish_control(&self, label: &str, mut reply: ControlReply) -> Result<String, Error> {
        let body = match reply.encode() {
            Ok(body) => body,
            Err(error) => {
                let _ = lock(&self.state).ledger.rollback(reply.receipt.token.0);
                return Err(error);
            }
        };
        let mut s = lock(&self.state);
        if label != s.label || reply.receipt.document.0 != s.document || s.retiring {
            s.ledger.quarantine(reply.receipt.token.0);
            return Err(Error::RecoveryRequired);
        }
        s.ledger.publish(reply.receipt.token.0, body.len())?;
        Ok(body)
    }
    pub(super) fn pause_loop(self: Arc<Self>) {
        loop {
            let job = {
                let mut s = lock(&self.state);
                while s.pause.is_none() && !self.stop.load(Ordering::Acquire) {
                    s = self.changed.wait(s).unwrap_or_else(|e| e.into_inner());
                }
                if self.stop.load(Ordering::Acquire) {
                    return;
                }
                s.pause.take().unwrap()
            };
            let stopped = self.pause_worker().map_err(|_| Error::BackendFailure);
            let result = match stopped {
                Ok(status) => self.control_reply(
                    job.document,
                    job.token,
                    job.request,
                    Ok(ControlResult::Paused),
                    Some(status),
                ),
                Err(e) => self.control_reply(job.document, job.token, job.request, Err(e), None),
            };
            if result.is_err() {
                let _ = lock(&self.state).ledger.rollback(job.token);
            }
            if job.reply.try_send(result).is_err() {
                let _ = lock(&self.state).ledger.rollback(job.token);
            }
        }
    }
    pub fn native_close(&self, label: &str, reload: bool) {
        let mut s = lock(&self.state);
        if s.label != label || s.recovery_failed || s.exiting {
            return;
        }
        if reload && !s.connected {
            return;
        }
        if !reload {
            s.close_requested = true;
        }
        if s.retiring {
            self.changed.notify_all();
            return;
        }
        if reload {
            s.renew_requested = true;
        }
        s.fence = s.high_request;
        s.assembly_cancel = true;
        s.retiring = true;
        s.session_stopping = true;
        let document = s.document;
        s.ledger.quarantine_document(document);
        if s.lifecycle.is_none() {
            s.lifecycle = Some(ControlJob {
                document: s.document,
                token: 0,
                request: 0,
                operation: if reload {
                    Lifecycle::Recover
                } else {
                    Lifecycle::Shutdown
                },
                reply: None,
            });
        }
        self.changed.notify_all();
    }
    pub fn native_destroyed(&self, app: &tauri::AppHandle, label: &str) {
        let mut s = lock(&self.state);
        if s.label != label {
            return;
        }
        // App::on_event_loop_event calls manager.on_window_close *before*
        // this RunEvent callback. That pinned path also purges pending bodies.
        let proof = DestructionProof {
            document: Decimal(s.document),
            old_label: label.to_owned(),
            destroyed_event: true,
            window_absent: app.get_webview_window(label).is_none(),
            webview_absent: app.webview_windows().keys().all(|k| k != label),
            publishers_stopped: s.publishing == 0 && s.retiring,
            pause_completed: s.pause_done,
        };
        s.destruction = Some(proof);
        self.changed.notify_all();
    }
    pub(super) fn lifecycle_loop(self: Arc<Self>) {
        loop {
            let mut job = {
                let mut s = lock(&self.state);
                while s.lifecycle.is_none() && !self.stop.load(Ordering::Acquire) {
                    if s.close_requested || s.renew_requested {
                        s.lifecycle = Some(ControlJob {
                            document: s.document,
                            token: 0,
                            request: 0,
                            operation: if s.close_requested {
                                Lifecycle::Shutdown
                            } else {
                                Lifecycle::Recover
                            },
                            reply: None,
                        });
                        break;
                    }
                    s = self.changed.wait(s).unwrap_or_else(|e| e.into_inner());
                }
                if self.stop.load(Ordering::Acquire) {
                    return;
                }
                s.lifecycle.take().unwrap()
            };
            if matches!(job.operation, Lifecycle::RecoverHistory) {
                let result = lock(&self.owner)
                    .recover_ingestion()
                    .map(|_| ControlResult::HistoryRecovered)
                    .map_err(|_| Error::IncompleteDrain);
                if let Some(tx) = job.reply {
                    let _ = tx.try_send(self.control_reply(
                        job.document,
                        job.token,
                        job.request,
                        result,
                        None,
                    ));
                }
                continue;
            }
            let recovering = matches!(job.operation, Lifecycle::Recover);
            if recovering {
                lock(&self.state).renew_requested = false;
            }
            if recovering && let Some(tx) = job.reply.take() {
                let _ = tx.try_send(self.control_reply(
                    job.document,
                    job.token,
                    job.request,
                    Ok(ControlResult::RecoveryScheduled),
                    None,
                ));
            }
            {
                let mut s = lock(&self.state);
                s.retiring = recovering || s.close_requested;
                s.session_stopping = true;
                s.fence = s.high_request;
                s.assembly_cancel = true;
                if recovering {
                    s.stream = None;
                }
                if recovering || s.close_requested {
                    let doc = s.document;
                    s.ledger.quarantine_document(doc);
                }
            }
            let stopped = self.pause_worker().or_else(|e| {
                if self.controller.status().state == crate::simulation::State::Closed {
                    Ok(self.controller.status())
                } else {
                    Err(e)
                }
            });
            if stopped.is_err() {
                let mut s = lock(&self.state);
                s.recovery_failed = true;
                continue;
            }
            lock(&self.state).pause_done = true;
            // Dispatcher settles old accepted work without publishing; the
            // Core assembler is never killed to manufacture a successful join.
            let mut s = lock(&self.state);
            while s.pending_workers != 0
                || s.assembly_busy
                || !s.ordinary.is_empty()
                || !s.egress.is_empty()
                || !s.finished.is_empty()
                || s.publishing != 0
            {
                s = self.changed.wait(s).unwrap_or_else(|e| e.into_inner());
            }
            let close = s.close_requested;
            if !recovering || close {
                drop(s);
                let report = lock(&self.owner).shutdown();
                s = lock(&self.state);
                let result = match report {
                    Ok(report) => Ok(ControlResult::Shutdown {
                        drained: report.drained && report.worker_error.is_none(),
                        pending: report.pending as u32,
                        queued: report.queued as u32,
                        markers: report.markers as u32,
                        fault: report.fault.map(|e| format!("{e:?}")),
                        worker_error: report.worker_error.map(|e| format!("{e:?}")),
                    }),
                    Err(_) => Err(Error::IncompleteDrain),
                };
                let drained = matches!(result, Ok(ControlResult::Shutdown { drained: true, .. }));
                if !close || !drained {
                    s.retiring = false;
                    s.session_stopping = false;
                    if !drained {
                        s.close_requested = false;
                    }
                    drop(s);
                    if let Some(tx) = job.reply {
                        let _ = tx.try_send(self.control_reply(
                            job.document,
                            job.token,
                            job.request,
                            result,
                            stopped.ok(),
                        ));
                    }
                    continue;
                }
            }
            let channel = s.channel.take();
            let app = s.app.clone();
            let label = s.label.clone();
            s.destruction = None;
            drop(s);
            drop(channel);
            let Some(app) = app else {
                lock(&self.state).recovery_failed = true;
                continue;
            };
            let Some(window) = app.get_webview_window(&label) else {
                lock(&self.state).recovery_failed = true;
                continue;
            };
            let scale = window.scale_factor().unwrap_or(1.0);
            let position = window
                .outer_position()
                .ok()
                .map(|p| p.to_logical::<f64>(scale));
            let size = window.inner_size().ok().map(|z| z.to_logical::<f64>(scale));
            if window.destroy().is_err() {
                lock(&self.state).recovery_failed = true;
                continue;
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut s = lock(&self.state);
            while s.destruction.is_none() && Instant::now() < deadline {
                s = self
                    .changed
                    .wait_timeout(s, deadline.saturating_duration_since(Instant::now()))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            let Some(proof) = s.destruction.clone().filter(DestructionProof::verified) else {
                s.recovery_failed = true;
                continue;
            };
            let reclaimed = match s.ledger.destroyed(&proof) {
                Ok(n) => n,
                Err(_) => {
                    s.recovery_failed = true;
                    continue;
                }
            };
            eprintln!(
                "MIPSION_LIFECYCLE {}",
                serde_json::json!({"document":proof.document,"oldLabel":proof.old_label,"destroyed":true,"windowAbsent":proof.window_absent,"webviewAbsent":proof.webview_absent,"publishersStopped":proof.publishers_stopped,"pauseCompleted":proof.pause_completed,"reclaimed":reclaimed,"recovery":recovering&&!close,"session":self.controller.status().session.to_string(),"generation":self.controller.status().generation.to_string()})
            );
            if close {
                s.exiting = true;
                self.stop.store(true, Ordering::Release);
                self.changed.notify_all();
                drop(s);
                app.exit(0);
                return;
            }
            let Some(document) = s.document.checked_add(1) else {
                s.recovery_failed = true;
                continue;
            };
            let close_after_renew = s.close_requested;
            s.document = document;
            s.label = format!("workbench-{document}");
            s.connected = false;
            s.high_request = 0;
            s.request_bits = 0;
            s.fence = 0;
            s.native_messages = 0;
            s.epoch = 0;
            s.pause_done = false;
            s.retiring = false;
            s.session_stopping = false;
            s.close_requested = false;
            s.renew_requested = false;
            let new_label = s.label.clone();
            drop(s);
            let mut builder = tauri::WebviewWindowBuilder::new(
                &app,
                &new_label,
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title("MIPSion — Architecture Studio")
            .inner_size(1440., 960.)
            .min_inner_size(900., 600.);
            if let Some(p) = position {
                builder = builder.position(p.x, p.y);
            }
            if let Some(z) = size {
                builder = builder.inner_size(z.width, z.height);
            }
            if builder.build().is_err() {
                let mut s = lock(&self.state);
                s.recovery_failed = true;
                s.retiring = true;
            } else if close_after_renew {
                self.native_close(&new_label, false);
            }
        }
    }
}
