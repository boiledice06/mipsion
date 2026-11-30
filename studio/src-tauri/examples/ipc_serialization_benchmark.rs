//! Batch 84 technical measurement content. No production fixtures or thresholds.
use mipsion::{
    assembler::assemble_with_metadata,
    cpu::Cpu,
    pipeline::{CacheModelConfig, PipelineOptions},
};
use mipsion_studio_probe::{
    history::{self, HistorySessionOwner, RangeRequest},
    ipc::{
        self,
        dto::{self, Decimal, Wire},
        protocol::{Message, Payload},
    },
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
const SOURCE: &str =
    "loop: addiu $t0,$t0,1\nsw $t0,256($zero)\nlw $t1,256($zero)\naddu $t2,$t1,$t0\nb loop\nnop";
fn seed() -> Cpu {
    let mut c = Cpu::new();
    c.write_pc(0);
    c.write_next_pc(4);
    c
}
fn main() {
    let output = PathBuf::from(std::env::args_os().nth(1).expect("technical output path"));
    fs::create_dir_all(&output).unwrap();
    let mut throughput = File::create(output.join("b2-paced.csv")).unwrap();
    writeln!(
        throughput,
        "engine,sample,warmup,boundaries,chunk,elapsed_ns"
    )
    .unwrap();
    let mut conversion = File::create(output.join("conversion.csv")).unwrap();
    writeln!(conversion,"engine,sample,records,conversion_ns,serialization_ns,wire_bytes,json_capacity_bytes,dto_allocated_capacity_bytes,inline_message_bytes").unwrap();
    for pipeline in [false, true] {
        let engine = if pipeline { "pipeline" } else { "functional" };
        let (mut owner, c, h) = HistorySessionOwner::spawn(history::Config::default()).unwrap();
        let assembly = assemble_with_metadata(SOURCE, 0).unwrap();
        let options = PipelineOptions {
            forwarding: true,
            caches: Some(CacheModelConfig::default()),
        };
        c.submit(Command::Load {
            expected_generation: 0,
            spec: LoadSpec {
                program: ProgramImage::assembled(
                    assembly,
                    RevisionTags {
                        source: Some(9007199254740993),
                        assembled: Some(1),
                    },
                )
                .unwrap(),
                initial_cpu: seed(),
                memory_size: 4096,
                engine: if pipeline {
                    EngineConfig::Pipeline(options)
                } else {
                    EngineConfig::Functional
                },
            },
        })
        .unwrap()
        .wait()
        .unwrap();
        for sample in -3..20 {
            c.submit(Command::Reset {
                expected_generation: c.status().generation,
            })
            .unwrap()
            .wait()
            .unwrap();
            let start = Instant::now();
            let mut produced = 0;
            while produced < 100000 {
                let n = (100000 - produced).min(4096);
                c.submit(Command::Run {
                    expected_generation: c.status().generation,
                    max_boundaries: n,
                })
                .unwrap()
                .wait()
                .unwrap();
                c.wait_for(WAIT, |s| s.state != State::Running).unwrap();
                h.wait_through(h.metrics().unwrap().producer_order, WAIT)
                    .unwrap();
                produced += n;
            }
            let elapsed = start.elapsed().as_nanos();
            assert_eq!(c.status().boundaries, 100000);
            writeln!(
                throughput,
                "{engine},{sample},{},100000,4096,{elapsed}",
                sample < 0
            )
            .unwrap();
        }
        let status = c.status();
        let generation = h
            .generation(status.session, status.generation)
            .unwrap()
            .generation
            .unwrap();
        for sample in 0..1000 {
            let lease = h
                .range(RangeRequest {
                    session: status.session,
                    generation: status.generation,
                    first: status.observations - 63,
                    last: Some(status.observations),
                    limit: 64,
                })
                .unwrap();
            let start = Instant::now();
            let (records, allocated) = dto::budget(|| {
                let mut records = dto::vector(lease.records().len())?;
                for r in lease.records() {
                    records.push(r.wire()?);
                }
                Ok((records, dto::allocated_bytes().unwrap()))
            })
            .unwrap();
            let convert = start.elapsed().as_nanos();
            drop(lease);
            let mut message = Message::new(
                status.session,
                1,
                1,
                1,
                1,
                Payload::Observations {
                    status_revision: Decimal(1),
                    producer_as_of: status.wire().unwrap(),
                    history_revision: Decimal(h.metrics().unwrap().revision),
                    generation: generation.wire().unwrap(),
                    records,
                },
            );
            let start = Instant::now();
            let body = message.encode_prefix().unwrap();
            let serialize = start.elapsed().as_nanos();
            let Payload::Observations { records, .. } = &message.payload else {
                unreachable!()
            };
            assert!(
                records.len() <= 64 && body.len() <= ipc::WIRE_BYTES && allocated <= 512 * 1024
            );
            writeln!(
                conversion,
                "{engine},{sample},{},{convert},{serialize},{},{},{allocated},{}",
                records.len(),
                body.len(),
                body.capacity(),
                std::mem::size_of::<Message>()
            )
            .unwrap();
            black_box(body);
        }
        assert!(owner.shutdown().unwrap().drained);
    }
    let workload = serde_json::json!({"technicalTestContent":true,"source":SOURCE,"sourceRevision":"9007199254740993","boundaries":100000,"chunk":4096,"warmups":3,"samples":20,"componentSamples":1000,"componentScope":"Same real final 64-record History slice repeated for isolated conversion/serialization; not native delivery throughput","metadata":"Core private capacities are not exposed; independent conservative 64 MiB allowance, not a measured metadata capacity","parserAndSymbols":"not isolated by this measurement; Core assembly is outside the timed baseline","allocator":"allocated collection capacities are measured; allocator bookkeeping and total process peak are separate"});
    fs::write(
        output.join("workload.json"),
        serde_json::to_vec_pretty(&workload).unwrap(),
    )
    .unwrap();
}
