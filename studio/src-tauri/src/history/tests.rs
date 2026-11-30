//! All fixture programs and injected failures below are technical test content.
use super::TEST_SERIAL as SERIAL;
use super::ingest::{Hook, Phase};
use super::*;
use crate::simulation::{
    self as sim, Command, EngineConfig, LoadSpec, Observation, ObservationBody, ProgramImage,
    State, StopReason,
};
use mipsion::{
    assembler::assemble,
    cpu::Cpu,
    memory::Memory,
    pipeline::{Pipeline, PipelineOptions},
    trace::{CpuSnapshot, RegisterChange, TraceEvent},
};
use std::{sync::mpsc, time::Duration};
const WAIT: Duration = Duration::from_secs(20);
const PROGRAM: &str = "loop: addiu $t0,$t0,1\nsw $t0,256($zero)\nlw $t1,256($zero)\nb loop\nnop";
fn seed() -> Cpu {
    let mut c = Cpu::new();
    c.write_pc(0);
    c.write_next_pc(4);
    c
}
fn spec(pipeline: bool) -> LoadSpec {
    LoadSpec {
        program: ProgramImage::raw(assemble(PROGRAM, 0).unwrap().bytes, 0).unwrap(),
        initial_cpu: seed(),
        memory_size: 4096,
        engine: if pipeline {
            EngineConfig::Pipeline(PipelineOptions::default())
        } else {
            EngineConfig::Functional
        },
    }
}
fn load(c: &sim::Controller, pipeline: bool) {
    c.submit(Command::Load {
        expected_generation: c.status().generation,
        spec: spec(pipeline),
    })
    .unwrap()
    .wait()
    .unwrap();
}
fn run(c: &sim::Controller, n: u64) {
    c.submit(Command::Run {
        expected_generation: c.status().generation,
        max_boundaries: n,
    })
    .unwrap()
    .wait()
    .unwrap();
}
fn settled(c: &sim::Controller) {
    c.wait_for(WAIT, |s| s.state != State::Running).unwrap();
}
fn through(h: &HistoryHandle) {
    let order = h.metrics().unwrap().producer_order;
    h.wait_through(order, WAIT).unwrap();
}
fn request(c: &sim::Controller, first: u64, last: u64) -> RangeRequest {
    RangeRequest {
        session: c.status().session,
        generation: c.status().generation,
        first,
        last: Some(last),
        limit: 64,
    }
}
fn marker(session: u64, generation: u64, order: u64, previous: u64) -> sim::GenerationMarker {
    // Exercise the same constructor/48-byte representation as actual replacements.
    sim::GenerationMarker::new(
        sim::Status {
            session,
            generation: 0,
            loaded_revision: 0,
            state: State::Ready,
            flow: sim::Flow::Idle,
            stop: None,
            engine: None,
            boundaries: 0,
            observations: previous,
            cycles: None,
            retired: None,
        },
        generation,
        generation,
        order,
        sim::EngineKind::Functional,
    )
}
fn synthetic(sequence: u64) -> Observation {
    Observation {
        session: 1,
        generation: 1,
        sequence,
        body: ObservationBody::Functional(TraceEvent {
            step: sequence,
            pc: 0,
            next_pc: 4,
            instruction: None,
            mnemonic: None,
            register_changes: Vec::new(),
            hi_change: None,
            lo_change: None,
            exception: None,
        }),
    }
}
fn store(slots: usize) -> store::Store {
    store::Store::new(
        Config {
            bytes: FIXED_RESERVE + slots * (std::mem::size_of::<Observation>() + 512),
        },
        1,
        8192,
    )
    .unwrap()
}
fn put(s: &mut store::Store, e: sim::SourceEvent) {
    let mut pending = Some(e);
    while pending.is_some() {
        s.commit(&mut pending).unwrap();
    }
}

#[test]
fn structural_budget_and_functional_bound_are_measured() {
    assert_eq!(std::mem::size_of::<sim::GenerationMarker>(), 48);
    assert_eq!(
        32 * std::mem::size_of::<RegisterChange>(),
        FUNCTIONAL_NESTED_MAX
    );
    let s = store::Store::new(Config::default(), 1, 8192).unwrap();
    assert!(s.metrics.worst_case_bytes <= MAX_BYTES);
    assert_eq!(s.metrics.ring_capacity, s.ring.capacity());
    assert!(s.metrics.fixed_measured <= FIXED_RESERVE);
    assert_eq!(
        s.metrics.generation_bytes,
        s.generations.capacity() * std::mem::size_of::<Generation>()
    );
    assert!(matches!(
        store::Store::new(
            Config {
                bytes: MAX_BYTES + 1
            },
            1,
            0
        ),
        Err(Error::Configuration)
    ));
    assert!(matches!(
        store::Store::new(
            Config {
                bytes: FIXED_RESERVE
            },
            1,
            0
        ),
        Err(Error::Configuration)
    ));
}
#[test]
fn fifo_wrap_and_capacity_preserve_exact_identities() {
    let mut s = store(3);
    put(&mut s, sim::SourceEvent::Marker(marker(1, 1, 1, 0)));
    for sequence in 1..=30 {
        put(
            &mut s,
            sim::SourceEvent::Observation {
                order: sequence + 1,
                value: synthetic(sequence),
            },
        );
    }
    assert_eq!(
        s.ring.iter().map(|r| r.sequence).collect::<Vec<_>>(),
        [28, 29, 30]
    );
    assert_eq!(
        (s.metrics.accepted, s.metrics.evicted, s.metrics.retained),
        (30, 27, 3)
    );
    assert_eq!(s.generations[0].evicted_through, 27);
    assert_eq!(
        s.find(Identity {
            session: 1,
            generation: 1,
            sequence: 29
        }),
        Ok(1)
    );
}
#[test]
fn malformed_order_identity_engine_and_capacity_keep_pending() {
    for variant in 0..5 {
        let mut s = store(2);
        put(&mut s, sim::SourceEvent::Marker(marker(1, 1, 1, 0)));
        let mut r = synthetic(1);
        let mut order = 2;
        match variant {
            0 => order = 4,
            1 => r.sequence = 2,
            2 => r.session = 2,
            3 => r.generation = 2,
            _ => {
                if let ObservationBody::Functional(t) = &mut r.body {
                    t.register_changes.try_reserve_exact(33).unwrap();
                }
            }
        }
        let mut pending = Some(sim::SourceEvent::Observation { order, value: r });
        assert!(s.commit(&mut pending).is_err());
        assert!(pending.is_some());
        assert_eq!(s.metrics.accepted, 0);
    }
}
#[test]
fn source_and_sequence_overflow_never_wrap() {
    let mut s = store(1);
    s.order = u64::MAX;
    let mut p = Some(sim::SourceEvent::Marker(marker(1, 1, u64::MAX, 0)));
    assert_eq!(s.commit(&mut p), Err(Error::CounterExhausted));
    assert!(p.is_some());
    s.order = 0;
    put(&mut s, sim::SourceEvent::Marker(marker(1, 1, 1, 0)));
    s.generations[0].committed = u64::MAX;
    let mut p = Some(sim::SourceEvent::Observation {
        order: 2,
        value: synthetic(1),
    });
    assert_eq!(s.commit(&mut p), Err(Error::CounterExhausted));
}
#[test]
fn generation_summary_expiration_is_not_confirmed_record_eviction() {
    let mut s = store(200);
    for generation in 1..=5000 {
        put(
            &mut s,
            sim::SourceEvent::Marker(marker(1, generation, generation, 0)),
        );
    }
    assert_eq!(s.generations.len(), 128);
    assert_eq!(s.metrics.expired_through, 4872);
    assert_eq!(s.metrics.evicted, 0);
    assert_eq!(s.generations.back().unwrap().generation, 5000);
}
#[test]
fn generation_expiration_evicts_records_in_bounded_quanta() {
    let mut s = store(200);
    put(&mut s, sim::SourceEvent::Marker(marker(1, 1, 1, 0)));
    for sequence in 1..=150 {
        put(
            &mut s,
            sim::SourceEvent::Observation {
                order: sequence + 1,
                value: synthetic(sequence),
            },
        );
    }
    let mut order = 151;
    for generation in 2..=128 {
        order += 1;
        put(
            &mut s,
            sim::SourceEvent::Marker(marker(
                1,
                generation,
                order,
                if generation == 2 { 150 } else { 0 },
            )),
        );
    }
    let mut pending = Some(sim::SourceEvent::Marker(marker(1, 129, order + 1, 0)));
    s.commit(&mut pending).unwrap();
    assert!(pending.is_some());
    assert_eq!(s.metrics.evicted, 64);
    s.commit(&mut pending).unwrap();
    assert!(pending.is_some());
    assert_eq!(s.metrics.evicted, 128);
    s.commit(&mut pending).unwrap();
    assert!(pending.is_none());
    assert_eq!(s.metrics.evicted, 150);
    assert_eq!(s.metrics.expired_through, 1);
}
#[test]
fn actual_functional_history_matches_independent_core_observations() {
    let _serial = SERIAL.lock().unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(Config::default()).unwrap();
    load(&c, false);
    run(&c, 64);
    settled(&c);
    through(&h);
    let lease = h.range(request(&c, 1, 64)).unwrap();
    let mut cpu = seed();
    let mut memory = Memory::new(4096);
    mipsion::loader::load_raw(&mut memory, 0, &assemble(PROGRAM, 0).unwrap().bytes).unwrap();
    for (index, r) in lease.records().iter().enumerate() {
        let before = CpuSnapshot::capture(&cpu);
        cpu.step(&mut memory);
        assert_eq!(
            r.body,
            ObservationBody::Functional(TraceEvent::capture(index as u64 + 1, &before, &cpu))
        );
        assert_eq!(r.sequence, index as u64 + 1);
    }
    assert_eq!(lease.records().len(), 64);
    assert!(owner.shutdown().unwrap().drained);
}
#[test]
fn actual_pipeline_history_matches_independent_core_cycles() {
    let _serial = SERIAL.lock().unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(Config::default()).unwrap();
    load(&c, true);
    run(&c, 64);
    settled(&c);
    through(&h);
    let lease = h.range(request(&c, 1, 64)).unwrap();
    let mut memory = Memory::new(4096);
    mipsion::loader::load_raw(&mut memory, 0, &assemble(PROGRAM, 0).unwrap().bytes).unwrap();
    let mut core = Pipeline::with_options(seed(), memory, PipelineOptions::default());
    for r in lease.records() {
        assert_eq!(
            r.body,
            ObservationBody::Pipeline(core.cycle_observed().unwrap())
        );
    }
    assert_eq!(lease.records().len(), 64);
    assert!(owner.shutdown().unwrap().drained);
}
#[test]
fn absent_fields_and_unavailable_historical_state_are_distinct() {
    let _serial = SERIAL.lock().unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(Config::default()).unwrap();
    load(&c, false);
    run(&c, 1);
    settled(&c);
    through(&h);
    let q = h.range(request(&c, 1, 1)).unwrap();
    assert_eq!(
        q.field(1, Field::Exception),
        Ok(FieldValue::Exception(None))
    );
    assert_eq!(
        q.field(1, Field::Memory),
        Err(Availability::HistoricalFieldUnavailable)
    );
    assert_eq!(
        q.field(1, Field::Statistics),
        Err(Availability::UnsupportedByEngine)
    );
    assert!(owner.shutdown().unwrap().drained);
}
#[test]
fn leases_enforce_four_credits_and_outlive_owner_without_retaining_ring() {
    let _serial = SERIAL.lock().unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(Config::default()).unwrap();
    load(&c, false);
    run(&c, 1);
    settled(&c);
    through(&h);
    let mut leases = Vec::new();
    for _ in 0..4 {
        leases.push(h.range(request(&c, 1, 1)).unwrap());
    }
    assert!(matches!(h.range(request(&c, 1, 1)), Err(Error::Busy)));
    assert_eq!(h.metrics().unwrap().query_reserved_bytes, 512 * 1024);
    drop(leases.pop());
    let replacement = h.range(request(&c, 1, 1)).unwrap();
    assert!(replacement.allocated_bytes <= QUERY_BYTES);
    assert!(owner.shutdown().unwrap().drained);
    drop(owner);
    assert!(matches!(h.metrics(), Err(Error::SessionEnded)));
    assert!(matches!(
        HistorySessionOwner::spawn(Config::default()),
        Err(Error::Busy)
    ));
    assert_eq!(replacement.records().len(), 1);
    drop(replacement);
    drop(leases);
    let (mut next, _, _) = HistorySessionOwner::spawn(Config::default()).unwrap();
    assert!(next.shutdown().unwrap().drained);
}
#[test]
fn range_limits_pagination_and_u64_endpoint_are_checked() {
    let _serial = SERIAL.lock().unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(Config::default()).unwrap();
    load(&c, false);
    run(&c, 100);
    settled(&c);
    through(&h);
    let mut req = request(&c, 1, u64::MAX);
    req.limit = 32;
    let q = h.range(req).unwrap();
    assert_eq!(q.records().len(), 32);
    assert_eq!(q.next_cursor, Some(33));
    drop(q);
    req.first = u64::MAX;
    let q = h.range(req).unwrap();
    assert_eq!(q.availability(u64::MAX), Availability::NotYetProduced);
    assert_eq!(q.next_cursor, None);
    drop(q);
    req.limit = 65;
    assert!(matches!(h.range(req), Err(Error::Configuration)));
    req.limit = 1;
    req.first = 0;
    assert!(matches!(h.range(req), Err(Error::Configuration)));
    assert!(owner.shutdown().unwrap().drained);
}
#[test]
fn availability_uses_retained_generation_and_producer_watermarks() {
    let _serial = SERIAL.lock().unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(Config {
        bytes: FIXED_RESERVE + 3 * (std::mem::size_of::<Observation>() + 512),
    })
    .unwrap();
    load(&c, false);
    run(&c, 10);
    settled(&c);
    through(&h);
    let q = h.range(request(&c, 1, 12)).unwrap();
    assert_eq!(q.availability(1), Availability::Evicted);
    assert_eq!(q.availability(8), Availability::Available);
    assert_eq!(q.availability(11), Availability::NotYetProduced);
    drop(q);
    c.submit(Command::Reset {
        expected_generation: 1,
    })
    .unwrap()
    .wait()
    .unwrap();
    through(&h);
    let mut req = request(&c, 11, 11);
    req.generation = 1;
    let q = h.range(req).unwrap();
    assert_eq!(q.availability(11), Availability::NotRecorded);
    drop(q);
    req.session += 1;
    assert_eq!(
        h.range(req).unwrap().availability(11),
        Availability::WrongSession
    );
    for generation in 2..=129 {
        c.submit(Command::Reset {
            expected_generation: generation,
        })
        .unwrap()
        .wait()
        .unwrap();
        through(&h);
    }
    req.session = c.status().session;
    assert_eq!(
        h.range(req).unwrap().availability(11),
        Availability::GenerationExpired
    );
    assert!(owner.shutdown().unwrap().drained);
}
#[test]
fn panic_and_allocation_failures_at_every_ownership_boundary_are_recoverable() {
    let _serial = SERIAL.lock().unwrap();
    for minimum_order in [1, 2] {
        for phase in [
            Phase::BeforeTransfer,
            Phase::AfterTransfer,
            Phase::BeforeCommit,
            Phase::AfterCommit,
        ] {
            for panic in [false, true] {
                let (entered_tx, entered) = mpsc::sync_channel(0);
                let (release, release_rx) = mpsc::sync_channel(0);
                let hook = Hook {
                    phase,
                    minimum_order,
                    panic,
                    entered: entered_tx,
                    release: release_rx,
                };
                let (mut owner, c, h) =
                    HistorySessionOwner::test_spawn(Config::default(), hook).unwrap();
                load(&c, false);
                if phase == Phase::BeforeTransfer {
                    entered.recv_timeout(WAIT).unwrap();
                    run(&c, 1);
                } else {
                    run(&c, 1);
                    entered.recv_timeout(WAIT).unwrap();
                }
                // Run completion acknowledges execution intent, not retirement.
                // Ingestion is deliberately held at a marker boundary here;
                // wait for the actual observation before Pause cancels intent.
                c.wait_for(WAIT, |s| s.boundaries == 1 && s.observations == 1)
                    .unwrap();
                c.pause().unwrap();
                let before = c.status();
                release.send(()).unwrap();
                assert!(h.wait_through(u64::MAX, WAIT).is_err());
                let m = h.metrics().unwrap();
                assert_eq!(
                    m.produced,
                    m.accepted + m.queued_records as u64 + m.pending_observations as u64
                );
                assert_eq!(
                    h.fault().unwrap(),
                    Some(if panic {
                        Error::IngestPanicked
                    } else {
                        Error::Allocation
                    })
                );
                assert!(matches!(c.attach_observations(), Err(sim::Error::Busy)));
                owner.recover_ingestion().unwrap();
                through(&h);
                assert_eq!(c.status().boundaries, before.boundaries);
                assert_ne!(c.status().state, State::Running);
                assert_eq!(h.metrics().unwrap().accepted, 1);
                assert!(owner.shutdown().unwrap().drained);
            }
        }
    }
}
#[test]
fn full_marker_journal_rejects_replacement_without_changing_machine_or_intent() {
    let _serial = SERIAL.lock().unwrap();
    let (tx, entered) = mpsc::sync_channel(0);
    let (release, rx) = mpsc::sync_channel(0);
    let (mut owner, c, h) = HistorySessionOwner::test_spawn(
        Config::default(),
        Hook {
            phase: Phase::BeforeTransfer,
            minimum_order: 1,
            panic: false,
            entered: tx,
            release: rx,
        },
    )
    .unwrap();
    entered.recv_timeout(WAIT).unwrap();
    load(&c, false);
    for generation in 1..128 {
        c.submit(Command::Reset {
            expected_generation: generation,
        })
        .unwrap()
        .wait()
        .unwrap();
    }
    run(&c, 1000);
    c.wait_for(WAIT, |s| s.flow == sim::Flow::WaitingForObservation)
        .unwrap();
    let before = c.status();
    let metrics = c.metrics();
    assert_eq!(
        c.submit(Command::Reset {
            expected_generation: 128
        })
        .unwrap()
        .wait(),
        Err(sim::Error::LifecycleBackpressure)
    );
    assert_eq!(c.status(), before);
    assert_eq!(
        c.metrics().transaction_buffer_peak,
        metrics.transaction_buffer_peak
    );
    assert_eq!(h.metrics().unwrap().queued_markers, 128);
    c.pause().unwrap();
    release.send(()).unwrap();
    assert_eq!(h.wait_through(u64::MAX, WAIT), Err(Error::Allocation));
    let report = owner.shutdown().unwrap();
    assert!(!report.drained);
    assert_eq!(report.markers, 128);
    assert_eq!(report.queued, 64);
    owner.recover_ingestion().unwrap();
    assert!(owner.shutdown().unwrap().drained);
    assert_eq!(h.metrics().unwrap().accepted, 64);
}
#[test]
fn undrained_generations_and_failed_load_keep_source_order_exact() {
    let _serial = SERIAL.lock().unwrap();
    let (tx, entered) = mpsc::sync_channel(0);
    let (release, rx) = mpsc::sync_channel(0);
    let (mut owner, c, h) = HistorySessionOwner::test_spawn(
        Config::default(),
        Hook {
            phase: Phase::BeforeTransfer,
            minimum_order: 1,
            panic: false,
            entered: tx,
            release: rx,
        },
    )
    .unwrap();
    entered.recv_timeout(WAIT).unwrap();
    load(&c, false);
    run(&c, 3);
    settled(&c);
    c.submit(Command::Reset {
        expected_generation: 1,
    })
    .unwrap()
    .wait()
    .unwrap();
    c.submit(Command::Reset {
        expected_generation: 2,
    })
    .unwrap()
    .wait()
    .unwrap();
    load(&c, true);
    run(&c, 2);
    settled(&c);
    let mut invalid = spec(false);
    invalid.memory_size = 1;
    assert!(
        c.submit(Command::Load {
            expected_generation: 4,
            spec: invalid
        })
        .is_err()
    );
    assert_eq!(c.status().generation, 4);
    release.send(()).unwrap();
    assert_eq!(h.wait_through(u64::MAX, WAIT), Err(Error::Allocation));
    owner.recover_ingestion().unwrap();
    through(&h);
    for generation in 1..=4 {
        let mut req = request(&c, 1, 4);
        req.generation = generation;
        let q = h.range(req).unwrap();
        let g = q.generation.unwrap();
        assert_eq!(
            g.committed,
            match generation {
                1 => 3,
                4 => 2,
                _ => 0,
            }
        );
        if generation == 2 || generation == 3 {
            assert_eq!(q.availability(1), Availability::NotRecorded);
        }
    }
    assert!(owner.shutdown().unwrap().drained);
}
#[test]
fn pause_shutdown_do_not_depend_on_full_queries_or_history_admission() {
    let _serial = SERIAL.lock().unwrap();
    let (tx, entered) = mpsc::sync_channel(0);
    let (release, rx) = mpsc::sync_channel(0);
    let (mut owner, c, h) = HistorySessionOwner::test_spawn(
        Config::default(),
        Hook {
            phase: Phase::BeforeCommit,
            minimum_order: 2,
            panic: false,
            entered: tx,
            release: rx,
        },
    )
    .unwrap();
    load(&c, false);
    run(&c, 1000);
    entered.recv_timeout(WAIT).unwrap();
    // Flow may still describe the queue before TransferSlot claimed one item.
    // The ingestor is held at BeforeCommit: 65 produced proves one pending
    // observation plus the refilled 64-record queue before issuing Pause.
    c.wait_for(WAIT, |s| {
        s.flow == sim::Flow::WaitingForObservation
            && s.observations == sim::Limits::OBSERVATIONS as u64 + 1
    })
    .unwrap();
    let mut leases = Vec::new();
    for _ in 0..4 {
        leases.push(h.range(request(&c, 1, 1)).unwrap());
    }
    assert_eq!(leases[0].availability(1), Availability::PendingIngestion);
    let paused = c.pause().unwrap();
    assert_eq!(paused.stop, Some(StopReason::UserPause));
    c.shutdown().unwrap();
    release.send(()).unwrap();
    assert_eq!(h.wait_through(u64::MAX, WAIT), Err(Error::Allocation));
    let report = owner.shutdown().unwrap();
    assert!(!report.drained);
    assert_eq!(report.pending, 1);
    assert_eq!(report.queued, 64);
    owner.recover_ingestion().unwrap();
    assert!(owner.shutdown().unwrap().drained);
    assert_eq!(h.metrics().unwrap().accepted, 65);
    drop(leases);
}
#[test]
fn concurrent_queries_and_eviction_leave_paused_machine_unchanged() {
    let _serial = SERIAL.lock().unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(Config {
        bytes: FIXED_RESERVE + 128 * (std::mem::size_of::<Observation>() + 512),
    })
    .unwrap();
    load(&c, true);
    std::thread::scope(|scope| {
        let h = &h;
        let c = &c;
        scope.spawn(move || {
            for _ in 0..1000 {
                let s = c.status();
                let q = h
                    .exact(Identity {
                        session: s.session,
                        generation: s.generation,
                        sequence: s.observations.max(1),
                    })
                    .unwrap();
                assert!(q.allocated_bytes <= QUERY_BYTES);
            }
        });
        run(c, 10_000);
        settled(c);
    });
    through(&h);
    let paused = c.pause().unwrap();
    for _ in 0..100 {
        let q = h.range(request(&c, 1, 10_001)).unwrap();
        assert!(q.records().len() <= 64);
    }
    assert_eq!(c.status(), paused);
    assert!(owner.shutdown().unwrap().drained);
}

#[test]
fn partial_query_allocation_failures_release_credit_without_detaching_payloads() {
    let _serial = SERIAL.lock().unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(Config::default()).unwrap();
    load(&c, false);
    run(&c, 64);
    settled(&c);
    through(&h);
    let before = h.metrics().unwrap();
    for index in [0, 1, 31, 63] {
        h.fail_query_after(index);
        assert!(matches!(
            h.range(request(&c, 1, 64)),
            Err(Error::Allocation)
        ));
        let after = h.metrics().unwrap();
        assert_eq!(after.query_leases, 0);
        assert_eq!(after.retained, before.retained);
        assert_eq!(after.accepted, before.accepted);
        assert_eq!(h.range(request(&c, 1, 64)).unwrap().records().len(), 64);
    }
    assert!(owner.shutdown().unwrap().drained);
}

#[test]
fn independent_pipeline_matrix_preserves_cache_hazard_flush_fault_and_dynamic_identity() {
    use mipsion::pipeline::{CacheModelConfig, Writeback};
    let _serial = SERIAL.lock().unwrap();
    for forwarding in [false, true] {
        for caches in [None, Some(CacheModelConfig::default())] {
            for source in [
                PROGRAM,
                "addiu $t0,$zero,9\nsw $t0,256($zero)\nlw $t1,256($zero)\naddu $t2,$t1,$t0",
                "lw $t0,0($a0)",
                "syscall",
                "mult $t0,$t1",
                "beql $zero,$t0,target\naddiu $t1,$zero,7\ntarget: nop",
            ] {
                let options = PipelineOptions { forwarding, caches };
                let bytes = assemble(source, 0).unwrap().bytes;
                let mut cpu = seed();
                cpu.write_reg(4, 0x4000);
                cpu.write_reg(8, 2);
                let mut memory = Memory::new(4096);
                mipsion::loader::load_raw(&mut memory, 0, &bytes).unwrap();
                let mut core = Pipeline::with_options(cpu.clone(), memory, options);
                let mut expected = Vec::new();
                for _ in 0..100 {
                    let o = core.cycle_observed().unwrap();
                    let stop = matches!(
                        o.event.writeback,
                        Some(Writeback::Exception { .. } | Writeback::Unsupported { .. })
                    );
                    expected.push(o);
                    if stop {
                        break;
                    }
                }
                let (mut owner, c, h) = HistorySessionOwner::spawn(Config::default()).unwrap();
                c.submit(Command::Load {
                    expected_generation: 0,
                    spec: LoadSpec {
                        program: ProgramImage::raw(bytes, 0).unwrap(),
                        initial_cpu: cpu,
                        memory_size: 4096,
                        engine: EngineConfig::Pipeline(options),
                    },
                })
                .unwrap()
                .wait()
                .unwrap();
                run(&c, 100);
                settled(&c);
                through(&h);
                let inspect = || {
                    c.submit(Command::Inspect {
                        expected_generation: 1,
                        address: 0,
                        length: 4096,
                    })
                    .unwrap()
                    .wait()
                    .unwrap()
                    .inspection
                    .unwrap()
                };
                let before = inspect();
                for first in (1..=expected.len()).step_by(64) {
                    let q = h
                        .range(request(&c, first as u64, expected.len() as u64))
                        .unwrap();
                    for r in q.records() {
                        assert_eq!(
                            r.body,
                            ObservationBody::Pipeline(expected[r.sequence as usize - 1])
                        );
                        assert_eq!(
                            q.field(r.sequence, Field::Statistics),
                            Ok(FieldValue::Statistics(
                                expected[r.sequence as usize - 1].snapshot.statistics
                            ))
                        );
                    }
                }
                assert_eq!(inspect(), before);
                assert_eq!(before.architecture, sim::Architecture::capture(core.cpu()));
                assert_eq!(before.pipeline, Some(core.snapshot()));
                assert!(owner.shutdown().unwrap().drained);
            }
        }
    }
}

#[test]
fn functional_exception_and_interrupt_absence_remain_exact_historical_values() {
    let _serial = SERIAL.lock().unwrap();
    for source in ["syscall", "nop"] {
        let bytes = assemble(source, 0).unwrap().bytes;
        let mut cpu = seed();
        if source == "nop" {
            cpu.cp0_mut().write_reg(12, 0, 0x8001);
            cpu.cp0_mut().write_compare(1);
        }
        let mut direct_cpu = cpu.clone();
        let mut memory = Memory::new(4096);
        mipsion::loader::load_raw(&mut memory, 0, &bytes).unwrap();
        let before = CpuSnapshot::capture(&direct_cpu);
        direct_cpu.step(&mut memory);
        let expected = TraceEvent::capture(1, &before, &direct_cpu);
        let (mut owner, c, h) = HistorySessionOwner::spawn(Config::default()).unwrap();
        c.submit(Command::Load {
            expected_generation: 0,
            spec: LoadSpec {
                program: ProgramImage::raw(bytes, 0).unwrap(),
                initial_cpu: cpu,
                memory_size: 4096,
                engine: EngineConfig::Functional,
            },
        })
        .unwrap()
        .wait()
        .unwrap();
        run(&c, 10);
        settled(&c);
        through(&h);
        let q = h.range(request(&c, 1, 1)).unwrap();
        assert_eq!(
            q.records()[0].body,
            ObservationBody::Functional(expected.clone())
        );
        assert_eq!(
            q.field(1, Field::Exception),
            Ok(FieldValue::Exception(expected.exception))
        );
        assert_eq!(expected.instruction.is_none(), source == "nop");
        assert!(owner.shutdown().unwrap().drained);
    }
}

#[test]
fn recoverable_and_cancelled_candidates_never_publish_a_generation_marker() {
    let _serial = SERIAL.lock().unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(Config::default()).unwrap();
    load(&c, false);
    run(&c, 10);
    settled(&c);
    through(&h);
    let before = c.status();
    let source_order = h.metrics().unwrap().producer_order;
    for fail in [true, false] {
        let (entered_tx, entered) = mpsc::sync_channel(0);
        let (release, rx) = mpsc::sync_channel(0);
        c.test_candidate_gate(entered_tx, rx, fail);
        let ticket = c
            .submit(Command::Load {
                expected_generation: 1,
                spec: spec(true),
            })
            .unwrap();
        entered.recv_timeout(WAIT).unwrap();
        if fail {
            release.send(()).unwrap();
            assert_eq!(ticket.wait(), Err(sim::Error::Allocation));
        } else {
            let control = c.clone();
            let paused = std::thread::spawn(move || control.pause());
            c.test_wait_control(false);
            release.send(()).unwrap();
            assert_eq!(ticket.wait(), Err(sim::Error::Cancelled));
            paused.join().unwrap().unwrap();
        }
        assert_eq!(c.status().generation, before.generation);
        assert_eq!(c.status().loaded_revision, before.loaded_revision);
        assert_eq!(h.metrics().unwrap().producer_order, source_order);
        assert_eq!(
            h.generation(c.status().session, 2).unwrap().availability,
            Availability::WrongGeneration
        );
    }
    assert!(owner.shutdown().unwrap().drained);
}

#[test]
fn oversized_synthetic_record_is_rejected_before_pop_and_remains_recoverable_upstream() {
    let _serial = SERIAL.lock().unwrap();
    let (tx, entered) = mpsc::sync_channel(0);
    let (release, rx) = mpsc::sync_channel(0);
    let (mut owner, c, h) = HistorySessionOwner::test_spawn(
        Config::default(),
        Hook {
            phase: Phase::BeforeTransfer,
            minimum_order: 2,
            panic: false,
            entered: tx,
            release: rx,
        },
    )
    .unwrap();
    load(&c, false);
    entered.recv_timeout(WAIT).unwrap();
    run(&c, 1);
    settled(&c);
    c.test_oversize_source_record();
    release.send(()).unwrap();
    assert_eq!(h.wait_through(u64::MAX, WAIT), Err(Error::Allocation));
    owner.recover_ingestion().unwrap();
    assert_eq!(h.wait_through(u64::MAX, WAIT), Err(Error::ResourceLimit));
    let m = h.metrics().unwrap();
    assert_eq!(
        (m.accepted, m.pending_records, m.queued_records, m.produced),
        (0, 0, 1, 1)
    );
    assert_eq!(h.fault_context().unwrap().pending_identity, None);
    let report = owner.shutdown().unwrap();
    assert!(!report.drained);
    assert_eq!(report.queued, 1);
    assert_eq!(report.pending, 0);
    assert_eq!(report.fault, Some(Error::ResourceLimit));
}

#[test]
fn empty_history_and_synthetic_proven_sequence_gap_are_not_eviction() {
    let _serial = SERIAL.lock().unwrap();
    let (tx, entered) = mpsc::sync_channel(0);
    let (release, rx) = mpsc::sync_channel(0);
    let (mut owner, c, h) = HistorySessionOwner::test_spawn(
        Config::default(),
        Hook {
            phase: Phase::BeforeTransfer,
            minimum_order: 2,
            panic: false,
            entered: tx,
            release: rx,
        },
    )
    .unwrap();
    assert_eq!(h.bounds().unwrap(), None);
    assert_eq!(h.metrics().unwrap().accepted, 0);
    assert_eq!(
        h.generation(c.status().session, 1).unwrap().availability,
        Availability::WrongGeneration
    );
    load(&c, false);
    entered.recv_timeout(WAIT).unwrap();
    run(&c, 1);
    settled(&c);
    c.test_source_sequence_gap();
    release.send(()).unwrap();
    assert_eq!(h.wait_through(u64::MAX, WAIT), Err(Error::Allocation));
    owner.recover_ingestion().unwrap();
    assert_eq!(h.wait_through(u64::MAX, WAIT), Err(Error::Ordering));
    let context = h.fault_context().unwrap();
    assert_eq!(context.pending_identity.unwrap().sequence, 2);
    assert_eq!(context.proven_gap.unwrap().0.sequence, 1);
    let q = h.range(request(&c, 1, 3)).unwrap();
    assert_eq!(q.availability(1), Availability::NotRecorded);
    assert_eq!(q.availability(3), Availability::NotYetProduced);
    assert_eq!(h.metrics().unwrap().evicted, 0);
    let report = owner.shutdown().unwrap();
    assert!(!report.drained);
    assert_eq!(report.pending, 1);
}
