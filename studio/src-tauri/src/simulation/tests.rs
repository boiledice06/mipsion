use super::*;
use mipsion::{
    assembler::{assemble, assemble_with_metadata},
    cache::CacheConfig,
    cpu::Cpu,
    memory::Memory,
    pipeline::{CacheModelConfig, Pipeline, PipelineOptions, Writeback},
    trace::{CpuSnapshot, TraceEvent},
};
use std::{
    sync::{
        Arc, Barrier,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::Duration,
};

const WAIT: Duration = Duration::from_secs(10);
const LOOP: &str = "loop: addiu $t0, $t0, 1\nb loop\nnop\n";
fn cpu() -> Cpu {
    let mut cpu = Cpu::new();
    cpu.write_pc(0);
    cpu.write_next_pc(4);
    cpu
}
fn bytes(source: &str) -> Vec<u8> {
    assemble(source, 0).unwrap().bytes
}
fn spec(source: &str, engine: EngineConfig) -> LoadSpec {
    LoadSpec {
        program: ProgramImage::raw(bytes(source), 0).unwrap(),
        initial_cpu: cpu(),
        memory_size: 4096,
        engine,
    }
}
fn load(controller: &Controller, spec: LoadSpec) -> Status {
    controller
        .submit(Command::Load {
            expected_generation: controller.status().generation,
            spec,
        })
        .unwrap()
        .wait()
        .unwrap()
        .status
}
fn inspect(controller: &Controller) -> Inspection {
    controller
        .submit(Command::Inspect {
            expected_generation: controller.status().generation,
            address: 0,
            length: 4096,
        })
        .unwrap()
        .wait()
        .unwrap()
        .inspection
        .unwrap()
}
fn run(controller: &Controller, boundaries: u64) {
    controller
        .submit(Command::Run {
            expected_generation: controller.status().generation,
            max_boundaries: boundaries,
        })
        .unwrap()
        .wait()
        .unwrap();
}
fn stopped(controller: &Controller) -> Status {
    controller
        .wait_for(WAIT, |s| s.state != State::Running)
        .expect("worker stopped before deadline")
}
fn backpressure(controller: &Controller) -> Status {
    controller
        .wait_for(WAIT, |s| s.flow == Flow::WaitingForObservation)
        .expect("observation credit exhausted")
}
fn breakpoints(controller: &Controller, addresses: Vec<u32>) {
    controller
        .submit(Command::SetBreakpoints {
            expected_generation: controller.status().generation,
            addresses,
        })
        .unwrap()
        .wait()
        .unwrap();
}
fn step(controller: &Controller) -> Status {
    controller
        .submit(Command::InstructionStep {
            expected_generation: controller.status().generation,
            cycle_budget: Limits::STEP_DEFAULT,
        })
        .unwrap()
        .wait()
        .unwrap()
        .status
}
fn gate(controller: &Controller, panic: bool) -> (Ticket, Receiver<()>, SyncSender<()>) {
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (release_tx, release_rx) = mpsc::sync_channel(1);
    let ticket = controller
        .submit(Command::TestGate {
            entered: entered_tx,
            release: release_rx,
            panic,
        })
        .unwrap();
    entered_rx.recv_timeout(WAIT).unwrap();
    (ticket, entered_rx, release_tx)
}

#[test]
fn independent_functional_differential() {
    for source in [
        LOOP,
        "addiu $t0,$zero,9\nmult $t0,$t0\nmflo $t1\nsw $t1,256($zero)\nlw $t2,256($zero)",
        "syscall",
        "lw $t0,0($a0)",
        "lwc1 $f0,256($zero)\nadd.s $f2,$f0,$f0",
    ] {
        let mut seed = cpu();
        seed.write_reg(4, 0x4000);
        let mut direct = seed.clone();
        let image = bytes(source);
        let mut memory = Memory::new(4096);
        mipsion::loader::load_raw(&mut memory, 0, &image).unwrap();
        let mut expected = Vec::new();
        for n in 1..=50 {
            let before = CpuSnapshot::capture(&direct);
            direct.step(&mut memory);
            let trace = TraceEvent::capture(n, &before, &direct);
            let stop = trace.exception.is_some();
            expected.push(ObservationBody::Functional(trace));
            if stop {
                break;
            }
        }
        let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
        let mut request = spec(source, EngineConfig::Functional);
        request.initial_cpu = seed;
        load(&controller, request);
        run(&controller, 50);
        for (i, body) in expected.into_iter().enumerate() {
            let observation = reader.recv_timeout(WAIT).unwrap();
            assert_eq!(
                (observation.generation, observation.sequence),
                (1, i as u64 + 1)
            );
            assert_eq!(observation.body, body);
        }
        stopped(&controller);
        let actual = inspect(&controller);
        assert_eq!(actual.architecture, Architecture::capture(&direct));
        assert_eq!(
            actual.memory,
            (0..4096).map(|a| memory.read_byte(a)).collect::<Vec<_>>()
        );
        assert_eq!(actual.pipeline, None);
        assert_eq!(controller.status().retired, None);
        owner.shutdown().unwrap();
        assert!(owner.is_joined());
    }
}

#[test]
fn independent_pipeline_differential() {
    for forwarding in [false, true] {
        for caches in [None, Some(CacheModelConfig::default())] {
            let options = PipelineOptions { forwarding, caches };
            for source in [
                LOOP,
                "addiu $t0,$zero,9\nsw $t0,256($zero)\nlw $t1,256($zero)\naddu $t2,$t1,$t0",
                "lw $t0,0($a0)",
                "syscall",
                "mult $t0,$t1",
                "beql $zero,$t0,target\naddiu $t1,$zero,7\ntarget: nop",
            ] {
                let mut seed = cpu();
                seed.write_reg(4, 0x4000);
                seed.write_reg(8, 2);
                let image = bytes(source);
                let mut memory = Memory::new(4096);
                mipsion::loader::load_raw(&mut memory, 0, &image).unwrap();
                let mut direct = Pipeline::with_options(seed.clone(), memory, options);
                let mut expected = Vec::new();
                for _ in 0..100 {
                    let observation = direct.cycle_observed().unwrap();
                    let stop = matches!(
                        observation.event.writeback,
                        Some(Writeback::Exception { .. } | Writeback::Unsupported { .. })
                    );
                    expected.push(observation);
                    if stop {
                        break;
                    }
                }
                let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
                let mut request = spec(source, EngineConfig::Pipeline(options));
                request.initial_cpu = seed;
                load(&controller, request);
                run(&controller, 100);
                for (i, expected) in expected.into_iter().enumerate() {
                    let actual = reader.recv_timeout(WAIT).unwrap();
                    assert_eq!(actual.sequence, i as u64 + 1);
                    assert_eq!(actual.body, ObservationBody::Pipeline(expected));
                }
                stopped(&controller);
                let actual = inspect(&controller);
                assert_eq!(actual.architecture, Architecture::capture(direct.cpu()));
                assert_eq!(actual.pipeline, Some(direct.snapshot()));
                assert_eq!(actual.statistics, Some(direct.statistics()));
                assert_eq!(
                    actual.memory,
                    (0..4096)
                        .map(|a| direct.memory().read_byte(a))
                        .collect::<Vec<_>>()
                );
                owner.shutdown().unwrap();
            }
        }
    }
}

#[test]
fn functional_attempt_interrupt_and_exception_are_not_retirement() {
    for source in ["syscall", "nop"] {
        let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
        let mut request = spec(source, EngineConfig::Functional);
        if source == "nop" {
            request.initial_cpu.cp0_mut().write_reg(12, 0, 0x8001);
            request.initial_cpu.cp0_mut().write_compare(1);
        }
        load(&controller, request);
        let status = step(&controller);
        assert!(matches!(
            status.stop,
            Some(StopReason::GuestException { .. })
        ));
        assert_eq!(status.boundaries, 1);
        assert_eq!(status.retired, None);
        let observation = reader.try_recv().unwrap();
        let ObservationBody::Functional(trace) = observation.body else {
            panic!("functional trace");
        };
        assert_eq!(trace.instruction.is_none(), source == "nop");
        assert!(trace.exception.is_some());
        // Guest exception remains resumable, independent of backend failure.
        assert_eq!(step(&controller).state, State::Paused);
        owner.shutdown().unwrap();
    }
}

#[test]
fn empty_session_and_capability_rejections() {
    let (mut owner, controller, _reader) = WorkerOwner::spawn().unwrap();
    for command in [
        Command::Run {
            expected_generation: 0,
            max_boundaries: 1,
        },
        Command::Reset {
            expected_generation: 0,
        },
        Command::CycleStep {
            expected_generation: 0,
        },
    ] {
        assert_eq!(
            controller.submit(command).unwrap().wait(),
            Err(Error::NoProgram)
        );
    }
    assert_eq!(controller.pause().unwrap().state, State::Empty);
    load(&controller, spec(LOOP, EngineConfig::Functional));
    assert_eq!(
        controller
            .submit(Command::CycleStep {
                expected_generation: 1
            })
            .unwrap()
            .wait(),
        Err(Error::UnsupportedCapability)
    );
    let capabilities = controller
        .submit(Command::Capabilities)
        .unwrap()
        .wait()
        .unwrap()
        .capabilities
        .unwrap();
    assert!(!capabilities.cycle_step);
    assert!(!capabilities.retirement_count);
    owner.shutdown().unwrap();
    assert!(controller.submit(Command::Capabilities).is_err());
    assert_eq!(owner.shutdown().unwrap().state, State::Closed);
}

#[test]
fn pipeline_step_uses_real_retirement_and_budget() {
    let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
    let options = PipelineOptions {
        forwarding: true,
        caches: Some(CacheModelConfig::default()),
    };
    load(&controller, spec(LOOP, EngineConfig::Pipeline(options)));
    let status = controller
        .submit(Command::InstructionStep {
            expected_generation: 1,
            cycle_budget: 1,
        })
        .unwrap()
        .wait()
        .unwrap()
        .status;
    assert_eq!(status.stop, Some(StopReason::ExecutionLimit));
    assert_eq!(status.retired, Some(0));
    let status = step(&controller);
    assert_eq!(status.retired, Some(1));
    assert_eq!(status.stop, Some(StopReason::StepComplete));
    assert!(status.cycles.unwrap() > 1);
    while reader.try_recv().is_some() {}
    let before = controller.status().cycles.unwrap();
    let after = controller
        .submit(Command::CycleStep {
            expected_generation: 1,
        })
        .unwrap()
        .wait()
        .unwrap()
        .status;
    assert_eq!(after.cycles, Some(before + 1));
    owner.shutdown().unwrap();
}

#[test]
fn breakpoint_precedes_core_interrupt_fault_and_unsupported() {
    for engine in [
        EngineConfig::Functional,
        EngineConfig::Pipeline(PipelineOptions::default()),
    ] {
        for source in [
            "syscall",
            "mult $t0,$t1",
            "lw $t0,0($a0)",
            "addiu $t0,$zero,1",
        ] {
            for interrupt in [false, true] {
                let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
                let mut request = spec(source, engine);
                request.initial_cpu.write_reg(4, 0x4000);
                if interrupt {
                    request.initial_cpu.cp0_mut().write_reg(12, 0, 0x8001);
                    request.initial_cpu.cp0_mut().write_compare(1);
                }
                load(&controller, request);
                breakpoints(&controller, vec![0]);
                run(&controller, 30);
                let hit = stopped(&controller);
                assert!(matches!(
                    hit.stop,
                    Some(StopReason::Breakpoint { pc: 0, .. })
                ));
                let before = inspect(&controller);
                assert_eq!(before.architecture.cpu.pc, 0);
                assert_eq!(before.architecture.cpu.exception_count, 0);
                assert_eq!(before.architecture.cpu.gpr[8], 0);
                assert_eq!(hit.retired.unwrap_or(0), 0);
                while reader.try_recv().is_some() {}
                // An idempotent Pause must preserve the current dynamic hit for skip-once.
                controller.pause().unwrap();
                let after = step(&controller);
                if interrupt {
                    assert!(matches!(
                        after.stop,
                        Some(StopReason::GuestException { code: 0, .. })
                    ));
                } else if source == "syscall" || source.starts_with("lw") {
                    assert!(matches!(
                        after.stop,
                        Some(StopReason::GuestException { .. })
                    ));
                } else if source.starts_with("mult") && engine != EngineConfig::Functional {
                    assert_eq!(after.state, State::Unsupported);
                } else {
                    assert_eq!(after.stop, Some(StopReason::StepComplete));
                }
                assert!(!matches!(after.stop, Some(StopReason::Breakpoint { .. })));
                if interrupt
                    || source == "syscall"
                    || source.starts_with("lw")
                    || source.starts_with("mult") && engine != EngineConfig::Functional
                {
                    assert_eq!(after.retired.unwrap_or(0), 0);
                }
                owner.shutdown().unwrap();
            }
        }
    }
}

#[test]
fn pipeline_breakpoint_store_precommit_loop_and_flushed_paths() {
    let options = PipelineOptions {
        forwarding: true,
        caches: Some(CacheModelConfig::default()),
    };
    let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
    load(
        &controller,
        spec(
            "addiu $t0,$zero,7\nsw $t0,256($zero)\nloop: b loop\nnop",
            EngineConfig::Pipeline(options),
        ),
    );
    breakpoints(&controller, vec![4]);
    run(&controller, 50);
    stopped(&controller);
    let before = inspect(&controller);
    assert_eq!(&before.memory[256..260], &[0; 4]);
    assert_eq!(before.statistics.unwrap().retired, 1);
    assert!(before.pipeline.unwrap().mem_wb.is_some());
    step(&controller);
    assert_eq!(&inspect(&controller).memory[256..260], &[7, 0, 0, 0]);
    while reader.try_recv().is_some() {}
    load(&controller, spec(LOOP, EngineConfig::Pipeline(options)));
    breakpoints(&controller, vec![0]);
    run(&controller, 50);
    let first = stopped(&controller);
    while reader.try_recv().is_some() {}
    run(&controller, 50);
    let second = stopped(&controller);
    let (
        Some(StopReason::Breakpoint {
            dynamic_sequence: Some(a),
            ..
        }),
        Some(StopReason::Breakpoint {
            dynamic_sequence: Some(b),
            ..
        }),
    ) = (first.stop, second.stop)
    else {
        panic!("dynamic hits");
    };
    assert!(b > a);
    assert_eq!(inspect(&controller).architecture.cpu.gpr[8], 1);
    while reader.try_recv().is_some() {}
    load(
        &controller,
        spec(
            "beq $zero,$zero,target\nnop\naddiu $t0,$zero,9\ntarget: b target\nnop",
            EngineConfig::Pipeline(options),
        ),
    );
    breakpoints(&controller, vec![8]);
    run(&controller, 40);
    let status = stopped(&controller);
    assert_eq!(status.stop, Some(StopReason::ExecutionLimit));
    assert_eq!(inspect(&controller).architecture.cpu.gpr[8], 0);
    owner.shutdown().unwrap();
}

#[test]
fn backpressure_pause_is_independent_and_drain_never_resumes_user_pause() {
    let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
    load(
        &controller,
        spec(
            LOOP,
            EngineConfig::Pipeline(PipelineOptions {
                caches: Some(CacheModelConfig::default()),
                forwarding: true,
            }),
        ),
    );
    run(&controller, 1000);
    let full = backpressure(&controller);
    assert_eq!(full.state, State::Running);
    let receipt = controller.pause().unwrap();
    assert_eq!(receipt.stop, Some(StopReason::UserPause));
    let frozen = inspect(&controller);
    let count = receipt.boundaries;
    for sequence in 1..=64 {
        assert_eq!(reader.try_recv().unwrap().sequence, sequence);
    }
    // Inspect is a command barrier after drain; neither latches nor cache ticks advance.
    assert_eq!(inspect(&controller), frozen);
    assert_eq!(controller.status().boundaries, count);
    run(&controller, 1000);
    backpressure(&controller);
    controller.pause().unwrap();
    owner.shutdown().unwrap();
}

#[test]
fn backpressure_drain_resumes_only_existing_run_intent() {
    let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
    load(&controller, spec(LOOP, EngineConfig::Functional));
    run(&controller, 100);
    backpressure(&controller);
    for sequence in 1..=100 {
        assert_eq!(reader.recv_timeout(WAIT).unwrap().sequence, sequence);
    }
    assert_eq!(stopped(&controller).boundaries, 100);
    assert_eq!(reader.pending(), 0);
    owner.shutdown().unwrap();
}

#[test]
fn queue_saturation_pause_cancels_older_runs_and_not_later_read_barriers() {
    let (mut owner, controller, _reader) = WorkerOwner::spawn().unwrap();
    load(&controller, spec(LOOP, EngineConfig::Functional));
    let (blocked, _, release) = gate(&controller, false);
    let mut tickets = Vec::new();
    for _ in 0..32 {
        tickets.push(
            controller
                .submit(Command::Run {
                    expected_generation: 1,
                    max_boundaries: 100,
                })
                .unwrap(),
        );
    }
    assert_eq!(
        controller.submit(Command::Capabilities).err(),
        Some(Error::Busy)
    );
    let pause_controller = controller.clone();
    let pause = thread::spawn(move || pause_controller.pause());
    controller.test_wait_control(false);
    release.send(()).unwrap();
    blocked.wait().unwrap();
    let receipt = pause.join().unwrap().unwrap();
    assert_eq!(receipt.boundaries, 0);
    for ticket in tickets {
        assert_eq!(ticket.wait(), Err(Error::Cancelled));
    }
    assert_eq!(inspect(&controller).architecture.cpu.gpr[8], 0);
    assert_eq!(controller.status().boundaries, 0);
    owner.shutdown().unwrap();
}

#[test]
fn full_reply_permits_and_observations_do_not_block_pause_or_shutdown() {
    let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
    load(&controller, spec(LOOP, EngineConfig::Functional));
    run(&controller, 1000);
    backpressure(&controller);
    let mut held = Vec::new();
    for _ in 0..64 {
        let ticket = controller.submit(Command::Capabilities).unwrap();
        // A completed reply still owns its permit until consumption.
        ticket.wait_ready();
        held.push(ticket);
    }
    assert_eq!(
        controller.submit(Command::Capabilities).err(),
        Some(Error::Busy)
    );
    let paused = controller.pause().unwrap();
    assert_eq!(paused.state, State::Paused);
    owner.shutdown().unwrap();
    assert_eq!(reader.pending(), 64);
    for ticket in held {
        assert_eq!(ticket.wait().unwrap().status.generation, 1);
    }
    for sequence in 1..=64 {
        assert_eq!(reader.try_recv().unwrap().sequence, sequence);
    }
    assert!(reader.try_recv().is_none());
    assert_eq!(controller.metrics().reply_high_water, 64);
}

#[test]
fn consumer_detach_reattach_preserves_observations_without_automatic_resume() {
    let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
    load(&controller, spec(LOOP, EngineConfig::Functional));
    run(&controller, 1000);
    backpressure(&controller);
    let frozen = inspect(&controller);
    drop(reader);
    let status = stopped(&controller);
    assert_eq!(
        status.stop,
        Some(StopReason::ObservationConsumerDisconnected)
    );
    assert_eq!(
        controller
            .submit(Command::Run {
                expected_generation: 1,
                max_boundaries: 1
            })
            .unwrap()
            .wait(),
        Err(Error::ConsumerDisconnected)
    );
    let reader = controller.attach_observations().unwrap();
    for n in 1..=64 {
        assert_eq!(reader.try_recv().unwrap().sequence, n);
    }
    assert_eq!(inspect(&controller), frozen);
    assert_eq!(controller.status().boundaries, status.boundaries);
    owner.shutdown().unwrap();
}

#[test]
fn generation_changes_keep_old_observations_and_invalidate_queued_commands() {
    let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
    load(&controller, spec(LOOP, EngineConfig::Functional));
    run(&controller, 64);
    stopped(&controller);
    let (blocked, _, release) = gate(&controller, false);
    let reset = controller
        .submit(Command::Reset {
            expected_generation: 1,
        })
        .unwrap();
    let stale_run = controller
        .submit(Command::Run {
            expected_generation: 1,
            max_boundaries: 1,
        })
        .unwrap();
    release.send(()).unwrap();
    blocked.wait().unwrap();
    assert_eq!(reset.wait().unwrap().status.generation, 2);
    assert_eq!(stale_run.wait(), Err(Error::StaleGeneration));
    assert_eq!(reader.pending(), 64);
    run(&controller, 1);
    backpressure(&controller);
    for n in 1..=64 {
        let old = reader.recv_timeout(WAIT).unwrap();
        assert_eq!((old.generation, old.sequence), (1, n));
    }
    let new = reader.recv_timeout(WAIT).unwrap();
    assert_eq!((new.generation, new.sequence), (2, 1));
    stopped(&controller);
    load(&controller, spec("nop", EngineConfig::Functional));
    assert_eq!(controller.status().generation, 3);
    assert_eq!(
        controller
            .submit(Command::Inspect {
                expected_generation: 2,
                address: 0,
                length: 4
            })
            .unwrap()
            .wait(),
        Err(Error::StaleGeneration)
    );
    owner.shutdown().unwrap();
}

#[test]
fn reset_restores_seed_memory_pipeline_caches_and_retains_breakpoints() {
    for config in [
        EngineConfig::Functional,
        EngineConfig::Pipeline(PipelineOptions {
            forwarding: true,
            caches: Some(CacheModelConfig::default()),
        }),
    ] {
        let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
        let mut request = spec(LOOP, config);
        request.initial_cpu.write_reg(10, 99);
        request.initial_cpu.cp1_mut().write_raw(4, 0x12345678);
        load(&controller, request);
        let initial = inspect(&controller);
        run(&controller, 50);
        stopped(&controller);
        while reader.try_recv().is_some() {}
        breakpoints(&controller, vec![0]);
        let reset = controller
            .submit(Command::Reset {
                expected_generation: 1,
            })
            .unwrap()
            .wait()
            .unwrap();
        assert_eq!(reset.status.generation, 2);
        assert_eq!(inspect(&controller), initial);
        run(&controller, 30);
        assert!(matches!(
            stopped(&controller).stop,
            Some(StopReason::Breakpoint { pc: 0, .. })
        ));
        owner.shutdown().unwrap();
    }
}

#[test]
fn configuration_rejection_and_recoverable_candidate_failure_preserve_machine() {
    let (mut owner, controller, _reader) = WorkerOwner::spawn().unwrap();
    load(&controller, spec(LOOP, EngineConfig::Functional));
    let before = inspect(&controller);
    let mut invalid = spec(LOOP, EngineConfig::Functional);
    invalid.memory_size = Limits::MEMORY + 4;
    assert_eq!(
        controller
            .submit(Command::Load {
                expected_generation: 1,
                spec: invalid
            })
            .err(),
        Some(Error::InvalidConfiguration)
    );
    let mut invalid = spec(
        LOOP,
        EngineConfig::Pipeline(PipelineOptions {
            caches: Some(CacheModelConfig {
                instruction: CacheConfig::new(1024, 4, 1).unwrap(),
                ..CacheModelConfig::default()
            }),
            forwarding: false,
        }),
    );
    assert_eq!(invalid.validate(), Err(Error::InvalidConfiguration));
    invalid.engine = EngineConfig::Functional;
    invalid.initial_cpu.write_pc(0x4000);
    assert_eq!(invalid.validate(), Err(Error::InvalidConfiguration));
    let (entered, ready) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    controller.test_candidate_gate(entered, wait, true);
    let replacement = controller
        .submit(Command::Load {
            expected_generation: 1,
            spec: spec("nop", EngineConfig::Functional),
        })
        .unwrap();
    ready.recv_timeout(WAIT).unwrap();
    release.send(()).unwrap();
    assert_eq!(replacement.wait(), Err(Error::Allocation));
    assert_eq!(controller.status().generation, 1);
    assert_eq!(inspect(&controller), before);
    owner.shutdown().unwrap();
}

#[test]
fn candidate_commit_is_cancelled_by_priority_and_old_machine_is_preserved() {
    let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
    load(&controller, spec(LOOP, EngineConfig::Functional));
    run(&controller, 1000);
    backpressure(&controller);
    let before = inspect(&controller);
    let (entered, ready) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    controller.test_candidate_gate(entered, wait, false);
    let replacement = controller
        .submit(Command::Load {
            expected_generation: 1,
            spec: spec("nop", EngineConfig::Functional),
        })
        .unwrap();
    ready.recv_timeout(WAIT).unwrap();
    let c = controller.clone();
    let paused = thread::spawn(move || c.pause());
    controller.test_wait_control(false);
    release.send(()).unwrap();
    assert_eq!(replacement.wait(), Err(Error::Cancelled));
    paused.join().unwrap().unwrap();
    assert_eq!(controller.status().generation, 1);
    assert_eq!(inspect(&controller), before);
    assert_eq!(reader.pending(), 64);
    owner.shutdown().unwrap();
}

#[test]
fn concurrent_producers_have_unique_ordered_ids_and_single_outcomes() {
    let (mut owner, controller, _reader) = WorkerOwner::spawn().unwrap();
    let barrier = Arc::new(Barrier::new(5));
    let producers: Vec<_> = (0..4)
        .map(|_| {
            let c = controller.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                barrier.wait();
                let mut ids = Vec::new();
                for _ in 0..50 {
                    let ticket = c.submit(Command::Capabilities).unwrap();
                    ids.push(ticket.id());
                    ticket.wait().unwrap();
                }
                ids
            })
        })
        .collect();
    barrier.wait();
    let mut ids = Vec::new();
    for p in producers {
        ids.extend(p.join().unwrap());
    }
    ids.sort_unstable();
    assert_eq!(ids, (1..=200).collect::<Vec<_>>());
    owner.shutdown().unwrap();
}

#[test]
fn shutdown_preempts_full_commands_and_priority_pause_and_preserves_undrained_records() {
    let (mut owner, controller, reader) = WorkerOwner::spawn().unwrap();
    load(&controller, spec(LOOP, EngineConfig::Functional));
    run(&controller, 1000);
    backpressure(&controller);
    let (blocked, _, release) = gate(&controller, false);
    let mut queued = Vec::new();
    for _ in 0..32 {
        queued.push(controller.submit(Command::Capabilities).unwrap());
    }
    let c = controller.clone();
    let pause = thread::spawn(move || c.pause());
    controller.test_wait_control(false);
    let c = controller.clone();
    let shutdown = thread::spawn(move || c.shutdown());
    controller.test_wait_control(true);
    release.send(()).unwrap();
    blocked.wait().unwrap();
    assert_eq!(pause.join().unwrap(), Err(Error::Cancelled));
    assert_eq!(shutdown.join().unwrap().unwrap().state, State::Closed);
    for ticket in queued {
        assert_eq!(ticket.wait(), Err(Error::Cancelled));
    }
    assert_eq!(reader.pending(), 64);
    owner.shutdown().unwrap();
    assert!(owner.is_joined());
}

#[test]
fn unexpected_worker_failure_resolves_every_ticket_and_can_be_recreated() {
    let (mut owner, controller, _reader) = WorkerOwner::spawn().unwrap();
    let (blocked, _, release) = gate(&controller, true);
    let queued = controller.submit(Command::Capabilities).unwrap();
    release.send(()).unwrap();
    assert_eq!(blocked.wait(), Err(Error::BackendFailure));
    assert_eq!(queued.wait(), Err(Error::BackendFailure));
    assert_eq!(stopped(&controller).state, State::Faulted);
    assert_eq!(owner.shutdown(), Err(Error::BackendFailure));
    assert!(owner.is_joined());
    let (mut next, new_controller, _reader) = WorkerOwner::spawn().unwrap();
    assert_ne!(new_controller.status().session, controller.status().session);
    next.shutdown().unwrap();
}

#[test]
fn resource_capacity_boundaries_nested_payload_and_metadata_identity() {
    assert_eq!(
        ProgramImage::raw(Vec::new(), 0).err(),
        Some(Error::InvalidConfiguration)
    );
    assert_eq!(
        ProgramImage::raw(vec![0; 4], u32::MAX - 1).err(),
        Some(Error::InvalidConfiguration)
    );
    let mut excess = Vec::with_capacity(Limits::IMAGE + 1);
    excess.extend_from_slice(&[0; 4]);
    assert_eq!(
        ProgramImage::raw(excess, 0).err(),
        Some(Error::ResourceLimit)
    );
    let image = ProgramImage::raw(vec![0; Limits::IMAGE], 0).unwrap();
    assert_eq!(image.image_capacity(), Limits::IMAGE);
    let mut assembly = assemble_with_metadata("nop\n.data\n.byte 1", 0).unwrap();
    assembly.assembly.bytes[0] = 1;
    assert_eq!(
        ProgramImage::assembled(assembly, RevisionTags::default()).err(),
        Some(Error::InvalidConfiguration)
    );
    let assembly = assemble_with_metadata("nop\n.data\n.byte 1", 0).unwrap();
    let tags = RevisionTags {
        source: Some(11),
        assembled: Some(12),
    };
    let image = ProgramImage::assembled(assembly, tags).unwrap();
    assert_eq!(image.revisions(), tags);
    assert!(image.source_map().is_some());
    let (mut owner, controller, _reader) = WorkerOwner::spawn().unwrap();
    load(
        &controller,
        LoadSpec {
            program: image,
            initial_cpu: cpu(),
            memory_size: 4096,
            engine: EngineConfig::Functional,
        },
    );
    assert_eq!(inspect(&controller).revisions, tags);
    let excess = Vec::with_capacity(1025);
    assert_eq!(
        controller
            .submit(Command::SetBreakpoints {
                expected_generation: 1,
                addresses: excess
            })
            .err(),
        Some(Error::InvalidConfiguration)
    );
    assert_eq!(
        controller
            .submit(Command::Inspect {
                expected_generation: 1,
                address: 0,
                length: 4097
            })
            .err(),
        Some(Error::ResourceLimit)
    );
    let metrics = controller.metrics();
    assert!(
        metrics.observation_slots_bytes
            + 64 * 32 * std::mem::size_of::<mipsion::trace::RegisterChange>()
            <= Limits::OBSERVATION_BYTES
    );
    assert_eq!(metrics.retained_source_map_allowance, 64 * 1024 * 1024);
    owner.shutdown().unwrap();
}

#[test]
fn command_counter_exhaustion_reserves_shutdown_and_never_wraps() {
    let (mut owner, controller, _reader) = WorkerOwner::spawn().unwrap();
    controller.test_set_command_counter(u64::MAX - 1);
    assert_eq!(
        controller.submit(Command::Capabilities).err(),
        Some(Error::CounterExhausted)
    );
    controller
        .wait_for(WAIT, |s| s.state == State::Faulted)
        .unwrap();
    assert_eq!(owner.shutdown().unwrap().state, State::Closed);
    assert!(owner.is_joined());
}

#[test]
fn generation_and_execution_counter_boundaries_are_checked_without_core_mutation() {
    let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
    load(&c, spec(LOOP, EngineConfig::Functional));
    let initial = inspect(&c);
    c.submit(Command::TestCounters {
        generation: u64::MAX,
        boundaries: 0,
        observations: 0,
    })
    .unwrap()
    .wait()
    .unwrap();
    assert_eq!(
        c.submit(Command::Reset {
            expected_generation: u64::MAX
        })
        .unwrap()
        .wait(),
        Err(Error::CounterExhausted)
    );
    assert_eq!(inspect(&c), initial);
    c.submit(Command::TestCounters {
        generation: 1,
        boundaries: Limits::GENERATION_BOUNDARIES,
        observations: 0,
    })
    .unwrap()
    .wait()
    .unwrap();
    run(&c, 1);
    assert_eq!(stopped(&c).stop, Some(StopReason::CounterExhausted));
    assert_eq!(reader.pending(), 0);
    owner.shutdown().unwrap();
}

#[test]
fn breakpoint_bypass_is_cleared_by_step_cancellation_and_replacement() {
    for config in [
        EngineConfig::Functional,
        EngineConfig::Pipeline(PipelineOptions::default()),
    ] {
        let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
        load(&c, spec(LOOP, config));
        breakpoints(&c, vec![0]);
        run(&c, 30);
        let hit = stopped(&c);
        while reader.try_recv().is_some() {}
        let (outer, _, outer_release) = gate(&c, false);
        let step = c
            .submit(Command::InstructionStep {
                expected_generation: 1,
                cycle_budget: Limits::STEP_DEFAULT,
            })
            .unwrap();
        let (entered, ready) = mpsc::sync_channel(1);
        let (release, wait) = mpsc::sync_channel(1);
        let inner = c
            .submit(Command::TestGate {
                entered,
                release: wait,
                panic: false,
            })
            .unwrap();
        outer_release.send(()).unwrap();
        outer.wait().unwrap();
        ready.recv_timeout(WAIT).unwrap();
        let control = c.clone();
        let pause = thread::spawn(move || control.pause());
        c.test_wait_control(false);
        release.send(()).unwrap();
        inner.wait().unwrap();
        pause.join().unwrap().unwrap();
        assert_eq!(step.wait(), Err(Error::Cancelled));
        run(&c, 30);
        let again = stopped(&c);
        assert_eq!(again.stop, hit.stop);
        assert_eq!(again.boundaries, hit.boundaries);
        load(&c, spec("addiu $t0,$zero,2", config));
        assert_eq!(
            step_for_replacement(&c).stop,
            Some(StopReason::StepComplete)
        );
        assert_eq!(inspect(&c).architecture.cpu.gpr[8], 2);
        owner.shutdown().unwrap();
    }
    fn step_for_replacement(c: &Controller) -> Status {
        super::tests::step(c)
    }
}

#[test]
fn recoverable_replacement_failure_preserves_running_intent_and_outstanding_generation() {
    let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
    load(&c, spec(LOOP, EngineConfig::Functional));
    let old_reply = c.submit(Command::Capabilities).unwrap();
    old_reply.wait_ready();
    run(&c, 1000);
    backpressure(&c);
    let (entered, ready) = mpsc::sync_channel(1);
    let (release, wait) = mpsc::sync_channel(1);
    c.test_candidate_gate(entered, wait, true);
    let candidate = c
        .submit(Command::Load {
            expected_generation: 1,
            spec: spec("nop", EngineConfig::Functional),
        })
        .unwrap();
    ready.recv_timeout(WAIT).unwrap();
    release.send(()).unwrap();
    assert_eq!(candidate.wait(), Err(Error::Allocation));
    assert_eq!(c.status().state, State::Running);
    for sequence in 1..=1000 {
        let record = reader.recv_timeout(WAIT).unwrap();
        assert_eq!((record.generation, record.sequence), (1, sequence));
    }
    stopped(&c);
    load(&c, spec("nop", EngineConfig::Functional));
    assert_eq!(old_reply.wait().unwrap().status.generation, 1);
    assert_eq!(c.status().generation, 2);
    owner.shutdown().unwrap();
}

#[test]
fn immediate_reattach_cannot_erase_disconnect_stop() {
    let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
    load(&c, spec(LOOP, EngineConfig::Functional));
    run(&c, 1000);
    backpressure(&c);
    let (blocked, _, release) = gate(&c, false);
    drop(reader);
    let reader = c.attach_observations().unwrap();
    release.send(()).unwrap();
    blocked.wait().unwrap();
    let status = stopped(&c);
    assert_eq!(
        status.stop,
        Some(StopReason::ObservationConsumerDisconnected)
    );
    while reader.try_recv().is_some() {}
    inspect(&c);
    assert_eq!(c.status().boundaries, status.boundaries);
    owner.shutdown().unwrap();
}

#[test]
fn maximum_approved_machine_configuration_and_transaction_buffers() {
    let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
    load(&c, spec(LOOP, EngineConfig::Functional));
    let old = c.metrics();
    let geometry = CacheConfig::new(Limits::CACHE, 16, 1).unwrap();
    let request = LoadSpec {
        program: ProgramImage::raw(vec![0; Limits::IMAGE], 0).unwrap(),
        initial_cpu: cpu(),
        memory_size: Limits::MEMORY,
        engine: EngineConfig::Pipeline(PipelineOptions {
            forwarding: true,
            caches: Some(CacheModelConfig {
                instruction: geometry,
                data: geometry,
                miss_latency: 1_000_000,
            }),
        }),
    };
    load(&c, request);
    let metrics = c.metrics();
    assert_eq!(metrics.modeled_memory_bytes, Limits::MEMORY);
    assert_eq!(metrics.retained_image_bytes, Limits::IMAGE);
    assert_eq!(metrics.cache_logical_bytes, 128 * 1024);
    assert_eq!(metrics.cache_max_resident_lines, 8192);
    assert_eq!(metrics.cache_max_resident_sets, 8192);
    assert_eq!(metrics.cache_heap_allowance_bytes, 9_175_040);
    assert_eq!(metrics.requested_stack_bytes, 2 * 1024 * 1024);
    assert!(
        metrics.transaction_model_peak_bytes
            > metrics.transaction_buffer_peak + metrics.cache_heap_allowance_bytes
    );
    assert_eq!(
        metrics.transaction_buffer_peak,
        old.modeled_memory_bytes + old.retained_image_bytes + Limits::MEMORY + Limits::IMAGE
    );
    c.submit(Command::CycleStep {
        expected_generation: 2,
    })
    .unwrap()
    .wait()
    .unwrap();
    assert_eq!(reader.try_recv().unwrap().generation, 2);
    owner.shutdown().unwrap();
}

#[test]
fn one_replacement_admission_remains_held_after_caller_drops_ticket() {
    let (mut owner, c, _reader) = WorkerOwner::spawn().unwrap();
    load(&c, spec(LOOP, EngineConfig::Functional));
    let (blocked, _, release) = gate(&c, false);
    let replacement = c
        .submit(Command::Load {
            expected_generation: 1,
            spec: spec("nop", EngineConfig::Functional),
        })
        .unwrap();
    assert_eq!(replacement.session(), c.status().session);
    assert_eq!(replacement.generation(), Some(1));
    drop(replacement);
    assert_eq!(
        c.submit(Command::Load {
            expected_generation: 1,
            spec: spec("nop", EngineConfig::Functional)
        })
        .err(),
        Some(Error::Busy)
    );
    release.send(()).unwrap();
    blocked.wait().unwrap();
    c.submit(Command::Capabilities).unwrap().wait().unwrap();
    load(&c, spec("nop", EngineConfig::Functional));
    assert_eq!(c.status().generation, 3);
    owner.shutdown().unwrap();
}

#[test]
fn reset_during_run_keeps_undrained_generation_and_removes_execution_intent() {
    let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
    load(
        &c,
        spec(LOOP, EngineConfig::Pipeline(PipelineOptions::default())),
    );
    run(&c, 1000);
    backpressure(&c);
    let reset = c
        .submit(Command::Reset {
            expected_generation: 1,
        })
        .unwrap()
        .wait()
        .unwrap();
    assert_eq!(reset.status.state, State::Ready);
    assert_eq!(reset.status.generation, 2);
    assert_eq!(reader.pending(), 64);
    for sequence in 1..=64 {
        let record = reader.try_recv().unwrap();
        assert_eq!((record.generation, record.sequence), (1, sequence));
    }
    inspect(&c);
    assert_eq!(c.status().state, State::Ready);
    assert_eq!(c.status().boundaries, 0);
    owner.shutdown().unwrap();
}

#[test]
fn pipeline_instruction_step_cancels_under_full_observation_backpressure() {
    let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
    load(
        &c,
        spec(
            LOOP,
            EngineConfig::Pipeline(PipelineOptions {
                forwarding: true,
                caches: Some(CacheModelConfig {
                    miss_latency: 1_000_000,
                    ..CacheModelConfig::default()
                }),
            }),
        ),
    );
    let step = c
        .submit(Command::InstructionStep {
            expected_generation: 1,
            cycle_budget: 1_000_000,
        })
        .unwrap();
    let full = backpressure(&c);
    assert_eq!(full.retired, Some(0));
    assert!(!step.is_complete());
    let paused = c.pause().unwrap();
    assert_eq!(paused.stop, Some(StopReason::UserPause));
    assert_eq!(step.wait(), Err(Error::Cancelled));
    assert_eq!(reader.pending(), 64);
    let frozen = inspect(&c);
    assert!(frozen.pipeline.unwrap().pending_fetch.is_some());
    while reader.try_recv().is_some() {}
    assert_eq!(inspect(&c), frozen);
    owner.shutdown().unwrap();
}

#[test]
fn terminal_load_completion_releases_replacement_before_publisher_frame_returns() {
    // Hold the publisher immediately after terminal publication, before its
    // Envelope/Arc can drop. Receiving the reply must already permit next Load.
    for expected in [Ok(()), Err(Error::StaleGeneration), Err(Error::Allocation)] {
        let (mut owner, c, _reader) = WorkerOwner::spawn().unwrap();
        load(&c, spec(LOOP, EngineConfig::Functional));
        let (entered, ready) = mpsc::sync_channel(1);
        let (release, wait) = mpsc::sync_channel(1);
        c.test_completion_gate(entered, wait);
        let candidate_release = if expected == Err(Error::Allocation) {
            let (entered, ready) = mpsc::sync_channel(1);
            let (release, wait) = mpsc::sync_channel(1);
            c.test_candidate_gate(entered, wait, true);
            Some((ready, release))
        } else {
            None
        };
        let generation = if expected == Err(Error::StaleGeneration) {
            0
        } else {
            1
        };
        let first = c
            .submit(Command::Load {
                expected_generation: generation,
                spec: spec("nop", EngineConfig::Functional),
            })
            .unwrap();
        if let Some((ready, release)) = candidate_release {
            ready.recv_timeout(WAIT).unwrap();
            release.send(()).unwrap();
        }
        ready.recv_timeout(WAIT).unwrap();
        assert_eq!(first.wait().map(|_| ()), expected);
        assert!(!c.test_replacement_active());
        let next = c
            .submit(Command::Load {
                expected_generation: c.status().generation,
                spec: spec("nop", EngineConfig::Functional),
            })
            .expect("terminal Load guarantees released replacement admission");
        release.send(()).unwrap();
        next.wait().unwrap();
        owner.shutdown().unwrap();
    }
}

#[test]
fn terminal_consumption_releases_reply_permit_before_publisher_arc_drops() {
    for consume in [false, true] {
        let (mut owner, c, _reader) = WorkerOwner::spawn().unwrap();
        let mut held = Vec::new();
        for _ in 0..Limits::REPLIES - 1 {
            let reply = c.submit(Command::Capabilities).unwrap();
            reply.wait_ready();
            held.push(reply);
        }
        let (entered, ready) = mpsc::sync_channel(1);
        let (release, wait) = mpsc::sync_channel(1);
        c.test_completion_gate(entered, wait);
        let last = c.submit(Command::Capabilities).unwrap();
        ready.recv_timeout(WAIT).unwrap();
        assert_eq!(c.test_replies(), Limits::REPLIES);
        assert_eq!(c.submit(Command::Capabilities).err(), Some(Error::Busy));
        if consume {
            last.wait().unwrap();
        } else {
            drop(last);
        }
        assert_eq!(c.test_replies(), Limits::REPLIES - 1);
        let next = c
            .submit(Command::Capabilities)
            .expect("consumed reply frees capacity independently of publisher Arc lifetime");
        release.send(()).unwrap();
        next.wait().unwrap();
        for reply in held {
            reply.wait().unwrap();
        }
        c.submit(Command::Capabilities).unwrap().wait().unwrap();
        assert_eq!(c.test_replies(), 0);
        owner.shutdown().unwrap();
    }
}
