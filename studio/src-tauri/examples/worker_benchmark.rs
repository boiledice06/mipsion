//! Batch 82 technical verification content. No UI/IPC or application benchmark.
use mipsion::{
    assembler::assemble,
    cpu::Cpu,
    memory::Memory,
    pipeline::{CacheModelConfig, Pipeline, PipelineOptions},
    trace::{CpuSnapshot, TraceEvent},
};
use mipsion_studio_probe::simulation::*;
use std::{
    fs::{self, File},
    hint::black_box,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};

const BOUNDARIES: u64 = 100_000;
const WARMUPS: usize = 3;
const SAMPLES: usize = 20;
const WAIT: Duration = Duration::from_secs(60);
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
fn run(c: &Controller, count: u64) {
    c.submit(Command::Run {
        expected_generation: c.status().generation,
        max_boundaries: count,
    })
    .unwrap()
    .wait()
    .unwrap();
}
fn direct(pipeline: bool, observed: bool) -> u128 {
    let bytes = image();
    let mut memory = Memory::new(4096);
    mipsion::loader::load_raw(&mut memory, 0, &bytes).unwrap();
    let mut cpu = seed();
    if pipeline {
        let mut engine = Pipeline::with_options(cpu, memory, options());
        let start = Instant::now();
        for _ in 0..BOUNDARIES {
            if observed {
                black_box(engine.cycle_observed().unwrap());
            } else {
                black_box(engine.cycle().unwrap());
            }
        }
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(engine.cycles(), BOUNDARIES);
        black_box(engine);
        elapsed
    } else {
        let start = Instant::now();
        for n in 1..=BOUNDARIES {
            if observed {
                let before = CpuSnapshot::capture(&cpu);
                cpu.step(&mut memory);
                black_box(TraceEvent::capture(n, &before, &cpu));
            } else {
                cpu.step(&mut memory);
            }
        }
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(cpu.exception_count(), 0);
        black_box(cpu);
        elapsed
    }
}
fn worker(pipeline: bool) -> (u128, Metrics) {
    let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
    load(&c, pipeline);
    let start = Instant::now();
    run(&c, BOUNDARIES);
    for sequence in 1..=BOUNDARIES {
        let record = reader
            .recv_timeout(WAIT)
            .expect("all required observations delivered");
        assert_eq!((record.generation, record.sequence), (1, sequence));
        black_box(record);
    }
    let status = c.wait_for(WAIT, |s| s.state != State::Running).unwrap();
    let elapsed = start.elapsed().as_nanos();
    assert_eq!(status.boundaries, BOUNDARIES);
    assert_eq!(status.stop, Some(StopReason::ExecutionLimit));
    if pipeline {
        assert_eq!(status.cycles, Some(BOUNDARIES));
    }
    let metrics = c.metrics();
    owner.shutdown().unwrap();
    (elapsed, metrics)
}
fn main() {
    let out = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .expect("output directory argument");
    fs::create_dir_all(&out).unwrap();
    let mut throughput = File::create(out.join("throughput.csv")).unwrap();
    writeln!(throughput,"engine,mode,sample,boundaries,elapsed_ns,observations,queue_high_water,observation_heap_high_water").unwrap();
    for pipeline in [false, true] {
        for mode in ["direct", "direct_observed", "worker_owned_observations"] {
            for sample in 0..WARMUPS + SAMPLES {
                let (ns, metrics) = if mode == "worker_owned_observations" {
                    worker(pipeline)
                } else {
                    (
                        direct(pipeline, mode == "direct_observed"),
                        Metrics::default(),
                    )
                };
                if sample >= WARMUPS {
                    writeln!(
                        throughput,
                        "{},{},{},{},{},{},{},{}",
                        if pipeline { "pipeline" } else { "functional" },
                        mode,
                        sample - WARMUPS,
                        BOUNDARIES,
                        ns,
                        if mode == "direct" { 0 } else { BOUNDARIES },
                        metrics.observation_high_water,
                        metrics.observation_heap_high_water
                    )
                    .unwrap();
                }
            }
        }
    }
    let mut latency = File::create(out.join("latency.csv")).unwrap();
    writeln!(
        latency,
        "operation,sample,elapsed_ns,flow_at_request,boundaries_at_request,boundaries_at_ack"
    )
    .unwrap();
    let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
    load(&c, true);
    let drainer = std::thread::spawn(move || {
        while let Some(record) = reader.recv_timeout(WAIT) {
            black_box(record);
        }
    });
    for sample in 0..1000 {
        run(&c, Limits::RUN_MAX);
        let before = c.status();
        let start = Instant::now();
        let after = c.pause().unwrap();
        let ns = start.elapsed().as_nanos();
        assert_eq!(after.state, State::Paused);
        writeln!(
            latency,
            "pause,{sample},{ns},{:?},{},{}",
            before.flow, before.boundaries, after.boundaries
        )
        .unwrap();
    }
    for sample in 0..100 {
        run(&c, 100);
        c.wait_for(WAIT, |s| s.state != State::Running).unwrap();
        let start = Instant::now();
        c.submit(Command::Reset {
            expected_generation: c.status().generation,
        })
        .unwrap()
        .wait()
        .unwrap();
        writeln!(
            latency,
            "reset,{sample},{},Idle,0,0",
            start.elapsed().as_nanos()
        )
        .unwrap();
        let start = Instant::now();
        load(&c, true);
        writeln!(
            latency,
            "load,{sample},{},Idle,0,0",
            start.elapsed().as_nanos()
        )
        .unwrap();
    }
    let metrics = c.metrics();
    owner.shutdown().unwrap();
    drainer.join().unwrap();
    for sample in 0..100 {
        let (mut owner, c, reader) = WorkerOwner::spawn().unwrap();
        load(&c, true);
        if sample % 2 == 0 {
            run(&c, 100_000);
            c.wait_for(WAIT, |s| s.flow == Flow::WaitingForObservation)
                .unwrap();
        }
        let before = c.status();
        let start = Instant::now();
        let status = owner.shutdown().unwrap();
        let ns = start.elapsed().as_nanos();
        assert!(owner.is_joined());
        assert_eq!(status.state, State::Closed);
        // Required observations remain drainable after join.
        while reader.try_recv().is_some() {}
        writeln!(
            latency,
            "shutdown_join,{sample},{ns},{:?},{},{}",
            before.flow, before.boundaries, status.boundaries
        )
        .unwrap();
    }
    let summary = serde_json::json!({"content":"Batch82 technical test content", "boundaries_per_sample":BOUNDARIES,
        "warmups":WARMUPS,"samples":SAMPLES,"pause_samples":1000,"reset_samples":100,"load_samples":100,"shutdown_join_samples":100,
        "core_dependencies":0,"command_high_water":metrics.command_high_water,"reply_high_water":metrics.reply_high_water,
        "observation_high_water":metrics.observation_high_water,"observation_heap_high_water":metrics.observation_heap_high_water,
        "command_slots_bytes":metrics.command_slots_bytes,"observation_slots_bytes":metrics.observation_slots_bytes,
        "reply_slots_upper_bound_bytes":metrics.reply_slots_upper_bound_bytes,
        "ordinary_nested_payload_upper_bound_bytes":metrics.ordinary_nested_payload_upper_bound_bytes,
        "priority_slots_upper_bound_bytes":metrics.priority_slots_upper_bound_bytes,
        "cache_logical_bytes":metrics.cache_logical_bytes,"cache_max_resident_lines":metrics.cache_max_resident_lines,"cache_max_resident_sets":metrics.cache_max_resident_sets,
        "cache_heap_allowance_bytes":metrics.cache_heap_allowance_bytes,"fixed_structures_allowance_bytes":metrics.fixed_structures_allowance_bytes,
        "requested_stack_bytes":metrics.requested_stack_bytes,"transaction_model_peak_bytes":metrics.transaction_model_peak_bytes,
        "modeled_memory_bytes":metrics.modeled_memory_bytes,"retained_image_bytes":metrics.retained_image_bytes,
        "source_map_allowance":metrics.retained_source_map_allowance,"transaction_buffer_peak":metrics.transaction_buffer_peak,
        "memory_limitation":"buffer model excludes cache node and allocator overhead; not total-process ceiling"});
    fs::write(
        out.join("workload.json"),
        serde_json::to_vec_pretty(&summary).unwrap(),
    )
    .unwrap();
    println!("Batch82 benchmark completed: {}", out.display());
}
