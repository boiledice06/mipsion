use super::{dto::*, protocol::*, resources::Kind, session::*, *};
use crate::{history, simulation as sim};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tauri::ipc::InvokeResponseBody;
pub(super) struct Progress {
    pub epoch: u64,
    pub generation: u64,
    pub next: u64,
    pub batch: u64,
    pub gap: bool,
    pub status: sim::Status,
}
pub(super) fn commit_progress(stream: &mut Option<Stream>, progress: Progress) {
    if stream.as_ref().is_none_or(|s| s.epoch != progress.epoch) {
        return;
    }
    if progress.gap {
        *stream = None;
        return;
    }
    let s = stream.as_mut().unwrap();
    s.generation = progress.generation;
    s.next = progress.next;
    s.sequence = progress.batch;
    s.sent_generation = progress.generation;
    s.last_status = Some(progress.status);
}

impl Backend {
    pub(super) fn egress(self: Arc<Self>) {
        loop {
            if self.stop.load(Ordering::Acquire) {
                return;
            }
            let (finished, query, retiring) = {
                let mut s = lock(&self.state);
                (s.finished.pop_front(), s.egress.pop_front(), s.retiring)
            };
            let worked = finished.is_some() || query.is_some();
            if let Some(f) = finished {
                let _ = budget(|| {
                    self.send_result(f);
                    Ok(())
                });
            }
            if let Some(job) = query {
                let r = &job.request;
                let _ = budget(|| {
                    let result = if retiring {
                        Err(Error::Cancelled)
                    } else {
                        match &r.action {
                            Action::Snapshot => Ok(Output::Snapshot),
                            Action::Capabilities => {
                                let status = self.controller.status();
                                Ok(Output::Capabilities {
                                    status: status.wire()?,
                                    capabilities: status
                                        .engine
                                        .map(sim::Capabilities::for_engine)
                                        .wire()?,
                                })
                            }
                            Action::Bounds => self
                                .history
                                .bounds()
                                .map_err(|_| Error::BackendFailure)
                                .and_then(|b| Ok(Output::Bounds(b.wire()?))),
                            Action::Generation { generation } => self
                                .history
                                .generation(r.session.0, generation.0)
                                .map_err(|_| Error::BackendFailure)
                                .and_then(|g| {
                                    Ok(Output::Generation {
                                        availability: g.availability.wire()?,
                                        generation: g.generation.wire()?,
                                    })
                                }),
                            Action::Metrics => {
                                let history = self
                                    .history
                                    .metrics()
                                    .map_err(|_| Error::BackendFailure)?
                                    .wire()?;
                                let delivery = {
                                    let s = lock(&self.state);
                                    let mut m = s.ledger.metrics();
                                    m.publishing = s.publishing;
                                    m
                                };
                                Ok(Output::Metrics { delivery, history })
                            }
                            Action::History {
                                generation,
                                first,
                                last,
                                limit,
                            } => self
                                .history
                                .range(history::RangeRequest {
                                    session: r.session.0,
                                    generation: generation.0,
                                    first: first.0,
                                    last: last.map(|v| v.0),
                                    limit: *limit as usize,
                                })
                                .map_err(|_| Error::InvalidValue)
                                .and_then(|lease| {
                                    let mut records = vector(lease.records().len())?;
                                    for r in lease.records() {
                                        records.push(r.wire()?);
                                    }
                                    let mut gaps = vector(8)?;
                                    for gap in lease.gaps.iter().flatten() {
                                        gaps.push(gap.wire()?);
                                    }
                                    Ok(Output::History {
                                        generation: lease.generation.wire()?,
                                        records,
                                        gaps,
                                        next_cursor: lease.next_cursor.map(Decimal),
                                        history_revision: Decimal(lease.revision),
                                        producer_as_of: lease.producer_as_of.wire()?,
                                    })
                                }),
                            _ => Err(Error::InvalidValue),
                        }
                    };
                    self.send_result(Finished {
                        document: r.document.0,
                        request: r.request_id.0,
                        token: job.token,
                        body: match result {
                            Ok(output) => ResultBody::Output(output),
                            Err(e) => ResultBody::Error(e),
                        },
                    });
                    Ok(())
                });
            }
            let streamed = !retiring && budget(|| self.stream_once()).unwrap_or(false);
            if worked || streamed {
                continue;
            }
            let s = lock(&self.state);
            drop(
                self.changed
                    .wait_timeout(s, Duration::from_millis(2))
                    .unwrap_or_else(|e| e.into_inner()),
            );
        }
    }
    fn send_result(&self, f: Finished) {
        if lock(&self.state).retiring {
            self.changed.notify_all();
            return;
        }
        let output = match f.body {
            ResultBody::Output(o) => Ok(o),
            ResultBody::Error(e) => Err(e),
            ResultBody::Worker {
                ticket,
                outcome,
                consumed,
                artifact,
            } => match outcome {
                Ok(reply) => reply.status.wire().and_then(|status| {
                    if let Some(m) = reply.mapping {
                        return Ok(Output::SourceMapping {
                            status,
                            source: m.revisions.source.map(Decimal),
                            assembled: m.revisions.assembled.map(Decimal),
                            span: m.span.map(|s| {
                                [
                                    s.start.line as u32,
                                    s.start.column as u32,
                                    s.end.line as u32,
                                    s.end.column as u32,
                                ]
                            }),
                            expansion_index: m.expansion_index,
                            expansion_count: m.expansion_count,
                        });
                    }
                    Ok(Output::Worker {
                        command_id: Decimal(ticket),
                        status: Some(status),
                        error: None,
                        artifact_consumed: consumed,
                        artifact: artifact.map(Decimal),
                        inspection: reply.inspection.as_ref().map(Wire::wire).transpose()?,
                    })
                }),
                Err(e) => Ok(Output::Worker {
                    command_id: Decimal(ticket),
                    status: None,
                    error: Some(format!("{e:?}")),
                    artifact_consumed: consumed,
                    artifact: artifact.map(Decimal),
                    inspection: None,
                }),
            },
        };
        // Failure is explicit; never invent a coherent History cutover.
        let live = self.snapshot(false).ok();
        let session = self.controller.status().session;
        let mut message = Message::new(
            session,
            f.token,
            f.document,
            0,
            f.request,
            Payload::Reply {
                request_id: Decimal(f.request),
                live,
                outcome: match output {
                    Ok(v) => WordResult::Ok(v),
                    Err(e) => WordResult::Err(e),
                },
            },
        );
        let encoded = match message.encode_prefix() {
            Ok(body) => Ok(body),
            Err(error) => {
                if let Payload::Reply { outcome, .. } = &mut message.payload {
                    *outcome = WordResult::Err(error);
                }
                message.encode(WIRE_BYTES)
            }
        };
        drop(message);
        if let Ok(body) = encoded {
            let _ = self.publish(f.token, f.document, body);
        } else {
            lock(&self.state).ledger.quarantine(f.token);
        }
    }
    /// The only ordinary/frame publisher. Its guard includes dropping the last
    /// temporary Channel clone; recovery waits for this count to become zero.
    pub(super) fn publish(&self, token: u64, document: u64, body: String) -> Result<(), Error> {
        let channel = {
            let mut s = lock(&self.state);
            if s.retiring || s.document != document || s.native_messages >= 1_000_000 {
                s.ledger.quarantine(token);
                return Err(Error::RecoveryRequired);
            }
            let Some(channel) = s.channel.as_ref().cloned() else {
                s.ledger.quarantine(token);
                return Err(Error::Closed);
            };
            s.ledger.publish(token, body.len())?;
            s.native_messages += 1;
            s.publishing += 1;
            channel
        };
        let result = channel.send(InvokeResponseBody::Json(body));
        drop(channel);
        let mut s = lock(&self.state);
        s.publishing -= 1;
        if result.is_err() {
            s.ledger.quarantine(token);
            s.stream = None;
        }
        self.changed.notify_all();
        result.map_err(|_| Error::RecoveryRequired)
    }
    fn stream_once(&self) -> Result<bool, Error> {
        let (document, epoch, generation, first, batch, sent_generation, last_status, token) = {
            let mut s = lock(&self.state);
            if s.retiring {
                return Ok(false);
            }
            let Some(stream) = s.stream.as_ref() else {
                return Ok(false);
            };
            let (epoch, generation, first, batch, sent, last) = (
                stream.epoch,
                stream.generation,
                stream.next,
                stream
                    .sequence
                    .checked_add(1)
                    .ok_or(Error::CounterExhausted)?,
                stream.sent_generation,
                stream.last_status,
            );
            let doc = s.document;
            let token = s.ledger.reserve(Kind::Frame, doc, epoch, batch)?;
            (doc, epoch, generation, first, batch, sent, last, token)
        };
        let prepared = (|| {
            let (revision, raw) = self.raw_snapshot()?;
            if last_status != Some(raw.status)
                && matches!(
                    raw.status.state,
                    sim::State::Closed | sim::State::Faulted | sim::State::ShuttingDown
                )
            {
                return Ok(Some((
                    Message::new(
                        raw.status.session,
                        token,
                        document,
                        epoch,
                        batch,
                        Payload::Status {
                            error: raw.fault.map(|_| Error::IncompleteDrain).or_else(|| {
                                (raw.status.state == sim::State::Faulted)
                                    .then_some(Error::BackendFailure)
                            }),
                            status_revision: Decimal(revision),
                            status: raw.status.wire()?,
                        },
                    ),
                    generation,
                    first,
                    false,
                    raw.status,
                )));
            }
            let target = if generation == 0 {
                raw.generations.iter().flatten().next().copied()
            } else {
                raw.generations
                    .iter()
                    .flatten()
                    .find(|g| g.generation == generation)
                    .copied()
            };
            let Some(g) = target else {
                if generation > 0 && generation <= raw.expired_through {
                    return Ok(Some((
                        Message::new(
                            raw.status.session,
                            token,
                            document,
                            epoch,
                            batch,
                            Payload::StreamGap {
                                availability: history::Availability::GenerationExpired.wire()?,
                                requested: history::Identity {
                                    session: raw.status.session,
                                    generation,
                                    sequence: first,
                                }
                                .wire()?,
                                status_revision: Decimal(revision),
                                producer_as_of: raw.status.wire()?,
                            },
                        ),
                        generation,
                        first,
                        true,
                        raw.status,
                    )));
                }
                if last_status != Some(raw.status) {
                    return Ok(Some((
                        Message::new(
                            raw.status.session,
                            token,
                            document,
                            epoch,
                            batch,
                            Payload::Status {
                                error: raw.fault.map(|_| Error::IncompleteDrain),
                                status_revision: Decimal(revision),
                                status: raw.status.wire()?,
                            },
                        ),
                        generation,
                        first,
                        false,
                        raw.status,
                    )));
                }
                return Ok(None);
            };
            if sent_generation != g.generation {
                return Ok(Some((
                    Message::new(
                        raw.status.session,
                        token,
                        document,
                        epoch,
                        batch,
                        Payload::Generation {
                            first: Decimal(first),
                            status_revision: Decimal(revision),
                            producer_as_of: raw.status.wire()?,
                            history_revision: Decimal(raw.revision),
                            generation: g.wire()?,
                        },
                    ),
                    g.generation,
                    first,
                    false,
                    raw.status,
                )));
            }
            if first <= g.evicted_through {
                return Ok(Some((
                    Message::new(
                        raw.status.session,
                        token,
                        document,
                        epoch,
                        batch,
                        Payload::StreamGap {
                            availability: history::Availability::Evicted.wire()?,
                            requested: history::Identity {
                                session: raw.status.session,
                                generation: g.generation,
                                sequence: first,
                            }
                            .wire()?,
                            status_revision: Decimal(revision),
                            producer_as_of: raw.status.wire()?,
                        },
                    ),
                    g.generation,
                    first,
                    true,
                    raw.status,
                )));
            }
            if first <= g.committed {
                let lease = self
                    .history
                    .range(history::RangeRequest {
                        session: raw.status.session,
                        generation: g.generation,
                        first,
                        last: Some(g.committed),
                        limit: 64,
                    })
                    .map_err(|_| Error::BackendFailure)?;
                // Eviction may have advanced between cutover and this query.
                if lease.records().first().is_none_or(|r| r.sequence != first) {
                    return Ok(None);
                }
                let mut records = vector(lease.records().len())?;
                for r in lease.records() {
                    records.push(r.wire()?);
                }
                let message = Message::new(
                    raw.status.session,
                    token,
                    document,
                    epoch,
                    batch,
                    Payload::Observations {
                        status_revision: Decimal(revision),
                        producer_as_of: raw.status.wire()?,
                        history_revision: Decimal(lease.revision),
                        generation: g.wire()?,
                        records,
                    },
                );
                drop(lease);
                return Ok(Some((message, g.generation, first, false, raw.status)));
            }
            if g.final_sequence.is_some()
                && let Some(next) = raw
                    .generations
                    .iter()
                    .flatten()
                    .find(|a| a.generation > g.generation)
            {
                return Ok(Some((
                    Message::new(
                        raw.status.session,
                        token,
                        document,
                        epoch,
                        batch,
                        Payload::Generation {
                            first: Decimal(1),
                            status_revision: Decimal(revision),
                            producer_as_of: raw.status.wire()?,
                            history_revision: Decimal(raw.revision),
                            generation: next.wire()?,
                        },
                    ),
                    next.generation,
                    1,
                    false,
                    raw.status,
                )));
            }
            if last_status != Some(raw.status) {
                return Ok(Some((
                    Message::new(
                        raw.status.session,
                        token,
                        document,
                        epoch,
                        batch,
                        Payload::Status {
                            error: raw.fault.map(|_| Error::IncompleteDrain),
                            status_revision: Decimal(revision),
                            status: raw.status.wire()?,
                        },
                    ),
                    g.generation,
                    first,
                    false,
                    raw.status,
                )));
            }
            Ok(None)
        })();
        let Some((mut message, new_generation, mut next, mut gap, raw_status)) = (match prepared {
            Ok(v) => v,
            Err(e) => {
                let _ = lock(&self.state).ledger.rollback(token);
                return Err(e);
            }
        }) else {
            let _ = lock(&self.state).ledger.rollback(token);
            return Ok(false);
        };
        let body = match message.encode_prefix() {
            Ok(body) => body,
            Err(error) => {
                message.payload = Payload::StreamError {
                    error,
                    requested: history::Identity {
                        session: self.controller.status().session,
                        generation: new_generation,
                        sequence: next,
                    }
                    .wire()?,
                };
                gap = true;
                message.encode(WIRE_BYTES)?
            }
        };
        if let Payload::Observations { records, .. } = &message.payload {
            let through = records.last().unwrap().sequence.0;
            next = through.checked_add(1).ok_or(Error::CounterExhausted)?;
            lock(&self.state)
                .ledger
                .bind_prefix(token, new_generation, through)?;
        }
        drop(message);
        self.publish(token, document, body)?;
        let mut s = lock(&self.state);
        commit_progress(
            &mut s.stream,
            Progress {
                epoch,
                generation: new_generation,
                next,
                batch,
                gap,
                status: raw_status,
            },
        );
        Ok(true)
    }
}
