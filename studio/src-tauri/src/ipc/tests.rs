//! Technical test fixtures only. No fixture source or controls enter production.
use super::{dto::*, protocol::*, resources::*, *};
use std::{
    sync::{Arc, mpsc},
    time::Duration,
};
use tauri::ipc::{Channel, InvokeResponseBody};
#[test]
fn delayed_last_window_exit_cannot_close_a_recreated_view() {
    assert!(!super::native::explicit_exit(None));
    assert!(super::native::explicit_exit(Some(0)));
    assert!(super::native::explicit_exit(Some(1)));
}
#[test]
fn bounded_request_window_accepts_reordered_inflight_requests_exactly_once() {
    use super::session::{accept_request_bits, fresh_request};
    let (mut high, mut bits) = (0, 0);
    for id in (1..=20).rev() {
        fresh_request(high, bits, id).unwrap();
        (high, bits) = accept_request_bits(high, bits, id);
        assert_eq!(fresh_request(high, bits, id), Err(Error::DuplicateRequest));
    }
    fresh_request(high, bits, 84).unwrap();
    (high, bits) = accept_request_bits(high, bits, 84);
    assert_eq!(fresh_request(high, bits, 20), Err(Error::RequestExpired));
    fresh_request(high, bits, 83).unwrap();
    (high, bits) = accept_request_bits(high, bits, u64::MAX);
    assert_eq!(
        fresh_request(high, bits, u64::MAX),
        Err(Error::DuplicateRequest)
    );
    fresh_request(high, bits, u64::MAX - 1).unwrap();
}
#[test]
fn stale_epoch_gap_completion_cannot_dispose_or_advance_replacement_stream() {
    use super::{
        egress::{Progress, commit_progress},
        session::Stream,
    };
    use crate::simulation::*;
    let status = Status {
        session: 1,
        generation: 2,
        loaded_revision: 2,
        state: State::Ready,
        flow: Flow::Idle,
        stop: None,
        engine: Some(EngineKind::Pipeline),
        boundaries: 0,
        observations: 0,
        cycles: Some(0),
        retired: Some(0),
    };
    let mut stream = Some(Stream {
        epoch: 2,
        generation: 2,
        next: 7,
        sequence: 0,
        sent_generation: 0,
        last_status: None,
    });
    commit_progress(
        &mut stream,
        Progress {
            epoch: 1,
            generation: 1,
            next: 100,
            batch: 4,
            gap: true,
            status,
        },
    );
    assert_eq!(stream.as_ref().unwrap().next, 7);
    commit_progress(
        &mut stream,
        Progress {
            epoch: 1,
            generation: 1,
            next: 100,
            batch: 4,
            gap: false,
            status,
        },
    );
    assert_eq!(stream.as_ref().unwrap().sequence, 0);
    commit_progress(
        &mut stream,
        Progress {
            epoch: 2,
            generation: 2,
            next: 11,
            batch: 1,
            gap: false,
            status,
        },
    );
    assert_eq!(stream.as_ref().unwrap().next, 11);
    commit_progress(
        &mut stream,
        Progress {
            epoch: 2,
            generation: 2,
            next: 11,
            batch: 2,
            gap: true,
            status,
        },
    );
    assert!(stream.is_none());
}
#[test]
fn cross_language_goldens_cover_all_dto_shapes_and_all_top_level_enum_variants() {
    let value: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/ipc-goldens.json")).unwrap();
    assert_eq!(value["technicalTestContent"], true);
    let fixtures = value["fixtures"].as_array().unwrap();
    assert!(fixtures.len() > 100);
    for fixture in fixtures {
        let name = fixture["name"].as_str().unwrap();
        let original = fixture["value"].clone();
        assert_eq!(
            roundtrip_generated(name, original.clone()),
            original,
            "{name}"
        );
    }
}
#[test]
fn actual_production_prefix_encoder_enforces_record_and_full_json_limits() {
    let golden: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/ipc-goldens.json")).unwrap();
    let fixture = |name: &str| {
        golden["fixtures"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|f| f["name"] == name)
            .unwrap()["value"]
            .clone()
    };
    let mut records: Vec<ObservationDto> = (1..=64)
        .map(|sequence| {
            let mut r: ObservationDto = serde_json::from_value(fixture("ObservationDto")).unwrap();
            r.sequence = Decimal(sequence);
            r
        })
        .collect();
    // Large, explicitly synthetic mnemonic values exercise a single record
    // that is legal DTO data but cannot fit in the approved JSON envelope.
    let mut large = ObservationDto {
        session: Decimal(u64::MAX),
        generation: Decimal(u64::MAX),
        sequence: Decimal(1),
        body: ObservationBodyDto::Pipeline(
            serde_json::from_value(fixture("CycleObservationDto")).unwrap(),
        ),
    };
    let ObservationBodyDto::Pipeline(ref mut observation) = large.body else {
        panic!("pipeline fixture")
    };
    observation.snapshot.if_id.as_mut().unwrap().word = WordResult::Err(FaultSnapshotDto {
        exception: ExceptionDto::CoprocessorUnusable(3),
        bad_address: Some(u32::MAX),
    });
    records.fill(large.clone());
    for (i, r) in records.iter_mut().enumerate() {
        r.sequence = Decimal(i as u64 + 1);
    }
    let generation: GenerationDto = serde_json::from_value(fixture("GenerationDto")).unwrap();
    let status: StatusDto = serde_json::from_value(fixture("StatusDto")).unwrap();
    let mut m = Message::new(
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        Payload::Observations {
            status_revision: Decimal(u64::MAX),
            producer_as_of: status,
            history_revision: Decimal(u64::MAX),
            generation,
            records,
        },
    );
    let body = m.encode_prefix().unwrap();
    assert!(body.len() <= WIRE_BYTES);
    assert_eq!(body.len(), m.receipt.bytes as usize);
    let Payload::Observations { records, .. } = &m.payload else {
        unreachable!()
    };
    assert!((1..64).contains(&records.len()));
    assert_eq!(records.last().unwrap().sequence.0, records.len() as u64);
    let json: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        json["payload"]["value"]["records"]
            .as_array()
            .unwrap()
            .len(),
        records.len()
    );
    // Single-record overflow is explicit and does not claim a sent prefix.
    let mut v = serde_json::to_value(large).unwrap();
    v["body"]["value"]["event"]["writeback"] = serde_json::json!({"kind":"unsupported","value":{"pc":0,"word":0,"mnemonic":"x".repeat(WIRE_BYTES)}});
    let oversized: ObservationDto = serde_json::from_value(v).unwrap();
    if let Payload::Observations { records, .. } = &mut m.payload {
        *records = vec![oversized];
    }
    assert_eq!(m.encode_prefix(), Err(Error::SingleRecordTooLarge));
}

#[test]
fn canonical_u64_preserves_all_bits_and_rejects_ambiguous_values() {
    for n in [
        0,
        1,
        (1u64 << 53) - 1,
        1u64 << 53,
        (1u64 << 53) + 1,
        u64::MAX,
    ] {
        let encoded = json(&Decimal(n), 64).unwrap();
        assert_eq!(serde_json::from_str::<Decimal>(&encoded).unwrap().0, n);
    }
    for text in [
        "0",
        "-1",
        "1.0",
        "\"00\"",
        "\"01\"",
        "\"+1\"",
        "\"-1\"",
        "\"18446744073709551616\"",
        "\"1e3\"",
    ] {
        assert!(serde_json::from_str::<Decimal>(text).is_err(), "{text}");
    }
}
#[test]
fn global_credit_includes_retired_quarantined_and_every_response_class() {
    let mut l = Ledger::default();
    let mut frames = Vec::new();
    for sequence in 1..=4 {
        let t = l.reserve(Kind::Frame, 1, 1, sequence).unwrap();
        l.publish(t, 100).unwrap();
        frames.push(t);
    }
    l.retire_epoch(1, 1);
    assert_eq!(l.metrics().retired, 4);
    assert_eq!(l.reserve(Kind::Frame, 1, 2, 1), Err(Error::Busy));
    assert_eq!(
        l.receipt(frames[1], 1, 1, 2, 100),
        Err(Error::OutOfOrderAck)
    );
    assert_eq!(l.receipt(frames[0], 1, 1, 1, 99), Err(Error::InvalidAck));
    assert!(l.receipt(frames[0], 1, 1, 1, 100).unwrap());
    assert!(!l.receipt(frames[0], 1, 1, 1, 100).unwrap());
    let t = l.reserve(Kind::Frame, 1, 2, 1).unwrap();
    l.publish(t, 100).unwrap();
    l.quarantine(t);
    for i in 0..16 {
        let t = l.reserve(Kind::Reply, 1, 0, i).unwrap();
        l.publish(t, WIRE_BYTES).unwrap();
    }
    assert_eq!(l.reserve(Kind::Reply, 1, 0, 17), Err(Error::Busy));
    for kind in [Kind::Pause, Kind::Shutdown, Kind::Ack, Kind::Resync] {
        l.reserve(kind, 1, 0, 0).unwrap();
        assert_eq!(l.reserve(kind, 1, 0, 0), Err(Error::Busy));
    }
    assert_eq!(
        (
            l.metrics().frames,
            l.metrics().replies,
            l.metrics().controls
        ),
        (4, 16, 4)
    );
    let mut proof = DestructionProof {
        document: Decimal(1),
        old_label: "technical-fixture".into(),
        destroyed_event: false,
        window_absent: true,
        webview_absent: true,
        publishers_stopped: true,
        pause_completed: true,
    };
    assert_eq!(l.destroyed(&proof), Err(Error::RecoveryUnverified));
    assert_eq!(l.metrics().frames, 4);
    proof.destroyed_event = true;
    assert_eq!(l.destroyed(&proof).unwrap(), 24);
    assert_eq!(l.destroyed(&proof).unwrap(), 0);
}
#[test]
fn serialization_failure_and_panic_never_silently_release_delivery_credit() {
    struct Panics;
    impl serde::Serialize for Panics {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            panic!("technical serialization panic")
        }
    }
    let mut l = Ledger::default();
    let t = l.reserve(Kind::Reply, 1, 0, 1).unwrap();
    assert!(std::panic::catch_unwind(|| json(&Panics, 8192)).is_err());
    assert_eq!(l.metrics().replies, 1);
    assert_eq!(json(&"x".repeat(8192), 8192), Err(Error::ResourceLimit));
    assert_eq!(l.metrics().replies, 1);
    l.rollback(t).unwrap();
    let t = l.reserve(Kind::Reply, 1, 0, 2).unwrap();
    l.publish(t, 100).unwrap();
    assert_eq!(l.rollback(t), Err(Error::InvalidValue));
}
#[test]
fn aggregate_dto_budget_counts_nested_allocated_capacity_and_restores_after_failure() {
    assert_eq!(
        budget(|| {
            let _a = vector::<u8>(300 * 1024)?;
            let _b = vector::<u8>(300 * 1024)?;
            Ok(())
        }),
        Err(Error::ResourceLimit)
    );
    budget(|| {
        let a = vector::<u8>(512 * 1024)?;
        assert!(a.capacity() >= 512 * 1024);
        Ok(())
    })
    .unwrap();
}
#[test]
fn strict_schema_rejects_unknown_fields_variants_and_oversize_inputs() {
    let mut value = serde_json::json!({"schemaVersion":1,"session":"1","document":"1","requestId":"1","expectedGeneration":"0","action":{"kind":"snapshot"}});
    validate::request::<Request>(&value, REQUEST_BYTES).unwrap();
    value["action"]["unexpected"] = true.into();
    assert!(validate::request::<Request>(&value, REQUEST_BYTES).is_err());
    value["action"] = serde_json::json!({"kind":"futureBatch"});
    assert!(validate::request::<Request>(&value, REQUEST_BYTES).is_err());
    value["action"] = serde_json::json!({"kind":"assemble","value":{"source":"x".repeat(SOURCE_BYTES+1),"base":0,"sourceRevision":"1"}});
    assert_eq!(
        validate::request::<Request>(&value, REQUEST_BYTES).unwrap_err(),
        Error::ResourceLimit
    );
}
#[test]
fn complete_envelope_bytes_and_single_record_limit_include_receipt_digits() {
    let requested = IdentityDto {
        session: Decimal(u64::MAX),
        generation: Decimal(u64::MAX),
        sequence: Decimal(u64::MAX),
    };
    let mut m = Message::new(
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        u64::MAX,
        Payload::StreamError {
            error: Error::SingleRecordTooLarge,
            requested,
        },
    );
    let body = m.encode(WIRE_BYTES).unwrap();
    assert_eq!(body.len(), m.receipt.bytes as usize);
    assert_eq!(m.encode(body.len()).unwrap(), body);
    assert_eq!(m.encode(body.len() - 1), Err(Error::ResourceLimit));
}
#[test]
fn full_exception_identity_roundtrips_even_when_architectural_codes_alias() {
    use mipsion::exception::Exception::*;
    for exception in [
        Interrupt,
        TlbModified,
        TlbRefillLoad,
        TlbRefillStore,
        TlbInvalidLoad,
        TlbInvalidStore,
        AddressErrorLoad,
        AddressErrorStore,
        Syscall,
        Breakpoint,
        ReservedInstruction,
        CoprocessorUnusable(3),
        Overflow,
        Trap,
        FloatingPoint,
        MachineCheck,
        InstructionBusError,
        DataBusError,
    ] {
        let dto = exception.wire().unwrap();
        let body = json(&dto, 4096).unwrap();
        assert_eq!(serde_json::from_str::<ExceptionDto>(&body).unwrap(), dto);
    }
    assert_ne!(
        TlbRefillLoad.wire().unwrap(),
        TlbInvalidLoad.wire().unwrap()
    );
}
fn receipt(b: &Backend, r: Receipt, previous: &mut Option<Receipt>) {
    let mut ack = b
        .acknowledge(
            "workbench",
            Ack {
                schema_version: 1,
                session: Decimal(b.controller.status().session),
                document: Decimal(1),
                previous: previous.take(),
                receipts: vec![r],
            },
        )
        .unwrap();
    let body = ack.encode().unwrap();
    b.publish_control("workbench", ack).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
    *previous = Some(serde_json::from_value(parsed["receipt"].clone()).unwrap());
}
fn reply(
    b: &Backend,
    rx: &mpsc::Receiver<InvokeResponseBody>,
    id: u64,
    previous: &mut Option<Receipt>,
) -> serde_json::Value {
    let expected_id = id.to_string();
    loop {
        let InvokeResponseBody::Json(body) = rx.recv_timeout(Duration::from_secs(20)).unwrap()
        else {
            panic!("JSON required")
        };
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            body.len(),
            value["receipt"]["bytes"].as_u64().unwrap() as usize
        );
        receipt(
            b,
            serde_json::from_value(value["receipt"].clone()).unwrap(),
            previous,
        );
        if value["payload"]["kind"] == "reply"
            && value["payload"]["value"]["requestId"].as_str() == Some(expected_id.as_str())
        {
            return value["payload"]["value"]["outcome"].clone();
        }
    }
}
fn request(b: &Backend, id: u64, action: Action) -> Request {
    Request {
        schema_version: 1,
        session: Decimal(b.controller.status().session),
        document: Decimal(1),
        request_id: Decimal(id),
        expected_generation: Decimal(b.controller.status().generation),
        action,
    }
}
#[test]
fn actual_backend_artifact_consumption_pause_fence_cutover_and_shutdown() {
    let _serial = crate::history::TEST_SERIAL.lock().unwrap();
    let b = Backend::start().unwrap();
    struct End(Arc<Backend>);
    impl Drop for End {
        fn drop(&mut self) {
            let _ = lock(&self.0.owner).shutdown();
            self.0.join();
        }
    }
    let _end = End(b.clone());
    let (tx, rx) = mpsc::sync_channel(24);
    let channel = Channel::new(move |body| {
        tx.try_send(body)
            .map_err(|_| tauri::Error::Io(std::io::ErrorKind::WouldBlock.into()))
    });
    let h = b.connect("workbench", channel).unwrap();
    let mut previous = None;
    receipt(&b, h.receipt, &mut previous);
    assert_eq!(h.snapshot.status.state, StateDto::Empty);
    b.admit("workbench", request(&b, 1, Action::Capabilities))
        .unwrap();
    let capabilities = reply(&b, &rx, 1, &mut previous);
    assert_eq!(
        capabilities["value"]["value"]["capabilities"],
        serde_json::Value::Null
    );
    assert_eq!(
        capabilities["value"]["value"]["status"]["state"]["kind"],
        "empty"
    );
    b.admit(
        "workbench",
        request(
            &b,
            2,
            Action::Assemble {
                source: "technical_loop: addiu $t0,$t0,1\nb technical_loop\nnop".into(),
                base: 0,
                source_revision: Decimal(9007199254740993),
            },
        ),
    )
    .unwrap();
    let assembled = reply(&b, &rx, 2, &mut previous);
    let artifact = assembled["value"]["value"]["artifact"]
        .as_str()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    let load = |revision| Action::Load {
        artifact: Decimal(artifact),
        source_revision: Decimal(revision),
        memory_size: 4096,
        entry: 0,
        engine: Engine::Functional,
    };
    b.admit("workbench", request(&b, 3, load(1))).unwrap();
    let rejected = reply(&b, &rx, 3, &mut previous);
    assert_eq!(rejected["value"]["value"]["artifactConsumed"], false);
    assert_eq!(b.controller.status().generation, 0);
    b.admit("workbench", request(&b, 4, load(9007199254740993)))
        .unwrap();
    let accepted = reply(&b, &rx, 4, &mut previous);
    assert_eq!(accepted["value"]["value"]["artifactConsumed"], true);
    assert_eq!(b.controller.status().generation, 1);
    b.admit("workbench", request(&b, 5, load(9007199254740993)))
        .unwrap();
    assert_eq!(
        reply(&b, &rx, 5, &mut previous)["value"]["value"]["artifactConsumed"],
        false
    );
    b.admit(
        "workbench",
        request(
            &b,
            6,
            Action::Run {
                boundaries: Decimal(100),
            },
        ),
    )
    .unwrap();
    reply(&b, &rx, 6, &mut previous);
    b.controller
        .wait_for(Duration::from_secs(10), |s| {
            s.state != crate::simulation::State::Running
        })
        .unwrap();
    let producer = b.history.metrics().unwrap().producer_order;
    b.history
        .wait_through(producer, Duration::from_secs(10))
        .unwrap();
    let snapshot = b.snapshot(false).unwrap();
    assert_eq!(snapshot.committed_order, snapshot.producer_order);
    assert_eq!(snapshot.generations.len(), 1);
    // Native artifact construction is also excluded while an already admitted
    // Load holds a candidate image. A failed candidate consumes its artifact,
    // preserves the valid machine and releases admission before completion.
    b.admit(
        "workbench",
        request(
            &b,
            7,
            Action::Assemble {
                source: "nop".into(),
                base: 0,
                source_revision: Decimal(2),
            },
        ),
    )
    .unwrap();
    let assembled = reply(&b, &rx, 7, &mut previous);
    let handle = assembled["value"]["value"]["artifact"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let before = b.controller.status();
    let (entered, ready) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    b.controller.test_candidate_gate(entered, wait, true);
    b.admit(
        "workbench",
        request(
            &b,
            8,
            Action::Load {
                artifact: Decimal(handle),
                source_revision: Decimal(2),
                memory_size: 4096,
                entry: 0,
                engine: Engine::Functional,
            },
        ),
    )
    .unwrap();
    ready.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(
        b.admit(
            "workbench",
            request(
                &b,
                9,
                Action::Assemble {
                    source: "nop".into(),
                    base: 0,
                    source_revision: Decimal(3)
                }
            )
        ),
        Err(Error::Busy)
    );
    release.send(()).unwrap();
    let failed = reply(&b, &rx, 8, &mut previous);
    assert_eq!(failed["value"]["value"]["artifactConsumed"], true);
    assert_eq!(failed["value"]["value"]["error"], "Allocation");
    assert_eq!(b.controller.status(), before);
    assert_eq!(lock(&b.state).pending_loads, 0);
    let mut pause = b
        .priority(
            "workbench",
            PriorityRequest {
                schema_version: 1,
                session: Decimal(b.controller.status().session),
                document: Decimal(1),
                request_id: Decimal(10),
                action: Priority::Pause,
            },
        )
        .unwrap();
    let paused = tauri::async_runtime::block_on(pause.recv())
        .unwrap()
        .unwrap();
    let body = b.publish_control("workbench", paused).unwrap();
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    receipt(
        &b,
        serde_json::from_value(v["receipt"].clone()).unwrap(),
        &mut previous,
    );
    assert_ne!(
        b.controller.status().state,
        crate::simulation::State::Running
    );
    let mut shutdown = b
        .priority(
            "workbench",
            PriorityRequest {
                schema_version: 1,
                session: Decimal(b.controller.status().session),
                document: Decimal(1),
                request_id: Decimal(11),
                action: Priority::Shutdown,
            },
        )
        .unwrap();
    let stopped = tauri::async_runtime::block_on(shutdown.recv())
        .unwrap()
        .unwrap();
    let body = b.publish_control("workbench", stopped).unwrap();
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["result"]["value"]["value"]["drained"], true);
}
