//! Batch 83 technical test content. Actual Core cycles, no product benchmark.
use mipsion::{
    assembler::assemble,
    cpu::Cpu,
    memory::Memory,
    pipeline::{CacheModelConfig, Pipeline, PipelineOptions},
    trace::{CpuSnapshot, TraceEvent},
};
use mipsion_studio_probe::{
    history::{self, HistoryHandle, HistorySessionOwner, Identity, RangeRequest},
    simulation::*,
};
use std::{
    fs::{self, File},
    hint::black_box,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};
const WAIT: Duration = Duration::from_secs(120);
const COUNT: u64 = 100_000;
fn seed() -> Cpu {
    let mut c = Cpu::new();
    c.write_pc(0);
    c.write_next_pc(4);
    c
}
fn image() -> Vec<u8> {
    assemble("loop: addiu $t0,$t0,1\nsw $t0,256($zero)\nlw $t1,256($zero)\naddu $t2,$t1,$t0\nb loop\nnop",0).unwrap().bytes
}
fn options() -> PipelineOptions {
    PipelineOptions {
        forwarding: true,
        caches: Some(CacheModelConfig::default()),
    }
}
fn spec(pipeline: bool) -> LoadSpec {
    LoadSpec {
        program: ProgramImage::raw(image(), 0).unwrap(),
        initial_cpu: seed(),
        memory_size: 4096,
        engine: if pipeline {
            EngineConfig::Pipeline(options())
        } else {
            EngineConfig::Functional
        },
    }
}
fn load(c: &Controller, pipeline: bool) {
    c.submit(Command::Load {
        expected_generation: c.status().generation,
        spec: spec(pipeline),
    })
    .unwrap()
    .wait()
    .unwrap();
}
fn run(c: &Controller, n: u64) {
    c.submit(Command::Run {
        expected_generation: c.status().generation,
        max_boundaries: n,
    })
    .unwrap()
    .wait()
    .unwrap();
}
fn settle(c: &Controller, h: &HistoryHandle) {
    c.wait_for(WAIT, |s| s.state != State::Running).unwrap();
    h.wait_through(h.metrics().unwrap().producer_order, WAIT)
        .unwrap();
}
fn direct(pipeline: bool, observed: bool) -> u128 {
    let mut memory = Memory::new(4096);
    mipsion::loader::load_raw(&mut memory, 0, &image()).unwrap();
    let mut cpu = seed();
    if pipeline {
        let mut p = Pipeline::with_options(cpu, memory, options());
        let start = Instant::now();
        for _ in 0..COUNT {
            if observed {
                black_box(p.cycle_observed().unwrap());
            } else {
                black_box(p.cycle().unwrap());
            }
        }
        let ns = start.elapsed().as_nanos();
        assert_eq!(p.cycles(), COUNT);
        ns
    } else {
        let start = Instant::now();
        for step in 1..=COUNT {
            if observed {
                let before = CpuSnapshot::capture(&cpu);
                cpu.step(&mut memory);
                black_box(TraceEvent::capture(step, &before, &cpu));
            } else {
                cpu.step(&mut memory);
            }
        }
        let ns = start.elapsed().as_nanos();
        assert_eq!(cpu.exception_count(), 0);
        ns
    }
}
fn worker(pipeline: bool) -> u128 {
    let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
    load(&c, pipeline);
    let start = Instant::now();
    run(&c, COUNT);
    for sequence in 1..=COUNT {
        let r = reader.recv_timeout(WAIT).unwrap();
        assert_eq!(r.sequence, sequence);
        black_box(r);
    }
    c.wait_for(WAIT, |s| s.state != State::Running).unwrap();
    let ns = start.elapsed().as_nanos();
    assert_eq!(c.status().boundaries, COUNT);
    owner.shutdown().unwrap();
    ns
}
fn history(pipeline: bool) -> u128 {
    let (mut owner, c, h) = HistorySessionOwner::spawn(history::Config::default()).unwrap();
    load(&c, pipeline);
    let start = Instant::now();
    run(&c, COUNT);
    settle(&c, &h);
    let ns = start.elapsed().as_nanos();
    assert_eq!(c.status().boundaries, COUNT);
    assert_eq!(h.metrics().unwrap().accepted, COUNT);
    assert!(owner.shutdown().unwrap().drained);
    ns
}
fn metric_row(
    file: &mut File,
    phase: &str,
    step: u64,
    c: &Controller,
    h: &HistoryHandle,
    elapsed_ns: u128,
) {
    let m = h.metrics().unwrap();
    assert_eq!(m.accepted, m.retained as u64 + m.evicted);
    assert!(m.retained_bytes <= m.budget);
    assert!(m.worst_case_bytes <= m.budget);
    writeln!(
        file,
        "{phase},{step},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{elapsed_ns}",
        c.status().cycles.unwrap_or(0),
        c.status().generation,
        m.accepted,
        m.evicted,
        m.retained,
        m.ring_capacity,
        m.ring_bytes,
        m.nested_bytes,
        m.generation_capacity,
        m.generation_bytes,
        m.fixed_measured,
        m.retained_bytes,
        m.worst_case_bytes,
        m.produced,
        m.pending_records
    )
    .unwrap();
    file.flush().unwrap();
}
fn main() {
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .expect("output directory");
    fs::create_dir_all(&out).unwrap();
    let mut throughput = File::create(out.join("throughput.csv")).unwrap();
    writeln!(throughput, "engine,mode,sample,boundaries,elapsed_ns").unwrap();
    for pipeline in [false, true] {
        for mode in ["B0_direct", "B1_owned", "worker", "B2_history"] {
            for sample in 0..23 {
                let ns = match mode {
                    "B0_direct" => direct(pipeline, false),
                    "B1_owned" => direct(pipeline, true),
                    "worker" => worker(pipeline),
                    _ => history(pipeline),
                };
                if sample >= 3 {
                    writeln!(
                        throughput,
                        "{},{},{},{COUNT},{ns}",
                        if pipeline { "pipeline" } else { "functional" },
                        mode,
                        sample - 3
                    )
                    .unwrap();
                }
            }
        }
    }
    let mut memory = File::create(out.join("retention.csv")).unwrap();
    writeln!(memory,"phase,step,actual_pipeline_cycles,generation,accepted,evicted,retained,ring_capacity,ring_bytes,nested_bytes,generation_capacity,generation_bytes,fixed_measured,retained_bytes,worst_case_bytes,produced,pending,operation_elapsed_ns").unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(history::Config::default()).unwrap();
    load(&c, true);
    for step in 1..=100 {
        let start = Instant::now();
        run(&c, 10_000);
        settle(&c, &h);
        assert_eq!(c.status().cycles, Some(step * 10_000));
        metric_row(
            &mut memory,
            "million_actual_cycles",
            step,
            &c,
            &h,
            start.elapsed().as_nanos(),
        );
    }
    assert_eq!(h.metrics().unwrap().accepted, 1_000_000);
    let plateau = h.metrics().unwrap();
    assert!(owner.shutdown().unwrap().drained);
    drop(owner);
    let (mut owner, c, h) = HistorySessionOwner::spawn(history::Config::default()).unwrap();
    load(&c, true);
    for step in 1..=5000 {
        let start = Instant::now();
        if step > 1 {
            if step % 2 == 0 {
                c.submit(Command::Reset {
                    expected_generation: c.status().generation,
                })
                .unwrap()
                .wait()
                .unwrap();
            } else {
                load(&c, true);
            }
        }
        if step % 10 == 0 {
            run(&c, 10);
            settle(&c, &h);
        } else {
            h.wait_through(h.metrics().unwrap().producer_order, WAIT)
                .unwrap();
        }
        if step % 50 == 0 {
            metric_row(
                &mut memory,
                "5000_actual_generations",
                step,
                &c,
                &h,
                start.elapsed().as_nanos(),
            );
        }
    }
    assert_eq!(c.status().generation, 5000);
    let churn = h.metrics().unwrap();
    assert_eq!(churn.expired_through, 4872);
    assert!(owner.shutdown().unwrap().drained);
    drop(owner);
    let (mut owner, c, h) = HistorySessionOwner::spawn(history::Config {
        bytes: history::FIXED_RESERVE
            + 16 * (std::mem::size_of::<Observation>() + history::FUNCTIONAL_NESTED_MAX),
    })
    .unwrap();
    load(&c, false);
    for step in 1..=100 {
        let start = Instant::now();
        run(&c, 1000);
        settle(&c, &h);
        if step % 10 == 0 {
            metric_row(
                &mut memory,
                "small_budget_functional",
                step,
                &c,
                &h,
                start.elapsed().as_nanos(),
            );
        }
    }
    assert_eq!(h.metrics().unwrap().retained, 16);
    assert!(owner.shutdown().unwrap().drained);
    drop(owner);
    let mut latency = File::create(out.join("latency.csv")).unwrap();
    writeln!(latency, "operation,sample,elapsed_ns").unwrap();
    let (mut owner, c, h) = HistorySessionOwner::spawn(history::Config::default()).unwrap();
    load(&c, true);
    run(&c, 100_000);
    settle(&c, &h);
    let bounds = h.bounds().unwrap().unwrap();
    for sample in 0..1000 {
        for operation in ["exact_query", "range_query"] {
            let start = Instant::now();
            let q = if operation == "exact_query" {
                h.exact(Identity {
                    sequence: bounds.1.sequence - sample,
                    ..bounds.1
                })
                .unwrap()
            } else {
                h.forward(RangeRequest {
                    session: bounds.0.session,
                    generation: bounds.0.generation,
                    first: bounds.0.sequence + sample,
                    last: None,
                    limit: 64,
                })
                .unwrap()
            };
            black_box(q.records());
            drop(q);
            writeln!(
                latency,
                "{operation},{sample},{}",
                start.elapsed().as_nanos()
            )
            .unwrap();
        }
        run(&c, Limits::RUN_MAX);
        let start = Instant::now();
        assert_eq!(c.pause().unwrap().state, State::Paused);
        writeln!(
            latency,
            "pause_history_load,{sample},{}",
            start.elapsed().as_nanos()
        )
        .unwrap();
    }
    assert!(owner.shutdown().unwrap().drained);
    drop(owner);
    for sample in 0..1000 {
        let (mut owner, c, _h) = HistorySessionOwner::spawn(history::Config::default()).unwrap();
        load(&c, true);
        run(&c, Limits::RUN_MAX);
        let start = Instant::now();
        let report = owner.shutdown().unwrap();
        assert!(report.drained);
        assert_eq!(report.worker_error, None);
        writeln!(
            latency,
            "shutdown_history_load,{sample},{}",
            start.elapsed().as_nanos()
        )
        .unwrap();
    }
    let data = serde_json::json!({"content":"Batch83 technical test content; measured cycle/churn workloads, not a release soak", "warmups":3,"samples":20,"boundaries_per_sample":COUNT,"million_actual_pipeline_cycles":1_000_000,"actual_generations":5000,"small_budget_functional_attempts":100_000,"queries_each":1000,"pause_samples":1000,"shutdown_samples":1000,"observation_size":std::mem::size_of::<Observation>(),"functional_change_size":std::mem::size_of::<mipsion::trace::RegisterChange>(),"fixed_reserve":history::FIXED_RESERVE,"fixed_measured":plateau.fixed_measured,"ring_capacity":plateau.ring_capacity,"ring_bytes":plateau.ring_bytes,"million_retained":plateau.retained,"million_evicted":plateau.evicted,"worst_case_bytes":plateau.worst_case_bytes,"actual_retained_bytes":plateau.retained_bytes,"churn_expired_through":churn.expired_through,"history_requested_stack_bytes":2*1024*1024,"query_pool_max_bytes":512*1024,"pending_record_max_nested_bytes":512,"transient_query_build_bytes":"within its reserved 128 KiB lease; <=4 leases; no second transfer clone","limitations":"Core/std fixed allocation abort/OOM and allocator/OS overhead are not a recoverable process ceiling; external manual record clones are caller-owned; RSS is separately sampled"});
    fs::write(
        out.join("workload.json"),
        serde_json::to_vec_pretty(&data).unwrap(),
    )
    .unwrap();
    println!(
        "Batch83 history technical measurements completed: {}",
        out.display()
    );
}
