//! Dependency-free Batch 81 audit driver. See docs/ASSEMBLER_SOURCE_MAP.md.
use std::{env, fs, hint::black_box, time::Instant};
use mipsion::assembler::assemble;
#[cfg(metadata)]
use mipsion::assembler::{assemble_with_metadata, InstructionMapping, StatementMapping};

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.get(1).map(String::as_str) == Some("snapshot") {
        let source = fs::read_to_string(&args[2]).unwrap();
        let base = args[3].parse::<u32>().unwrap();
        #[cfg(metadata)]
        if args.get(4).map(String::as_str) == Some("metadata") {
            println!("{:?}", assemble_with_metadata(&source, base).map(|result| result.assembly));
            return;
        }
        println!("{:?}", assemble(&source, base));
        return;
    }
    println!("workload,mode,source_bytes,statements,words,image_bytes,metadata_bytes_estimate,median_ns,min_ns,max_ns,lookup_ns");
    for (name, source) in [
        ("small", "nop\n".repeat(8)),
        ("large", "addu $t1,$t0,$t2\n".repeat(20_000)),
        ("pseudo", "li $t0,0x12345678\n".repeat(10_000)),
        ("mixed", format!(".data\n.space 65536\n.text\n{}", "nop\n".repeat(5_000))),
        ("directives", ".space 8388608\n".to_string()),
        ("symbols", (0..10_000).map(|i| format!("label{i}: nop\n")).collect()),
    ] {
        for mode in ["plain", "metadata"] {
            #[cfg(not(metadata))]
            if mode == "metadata" { continue; }
            let mut samples = Vec::new();
            let mut words = 0;
            let mut image = 0;
            let mut estimate = 0;
            let mut lookup = 0;
            for sample in 0..18 {
                let start = Instant::now();
                #[cfg(metadata)]
                if mode == "metadata" {
                    let result = black_box(assemble_with_metadata(black_box(&source), 0).unwrap());
                    if sample >= 3 { samples.push(start.elapsed().as_nanos()); }
                    words = result.source_map.instructions().len();
                    image = result.assembly.bytes.len();
                    let statements = result.source_map.statements().len();
                    estimate = words * std::mem::size_of::<InstructionMapping>()
                        + statements * (std::mem::size_of::<StatementMapping>() + std::mem::size_of::<(usize,usize)>());
                    let tick = Instant::now();
                    for i in 0..10_000 {
                        black_box(result.source_map.instruction_at(((i % words.max(1)) * 4) as u32));
                    }
                    lookup = tick.elapsed().as_nanos() / 10_000;
                    continue;
                }
                let result = black_box(assemble(black_box(&source), 0).unwrap());
                if sample >= 3 { samples.push(start.elapsed().as_nanos()); }
                image = result.bytes.len();
            }
            // Plain-mode metadata columns are zero: no SourceMap was allocated.
            black_box((&mut words, &mut estimate, &mut lookup));
            samples.sort_unstable();
            println!("{name},{mode},{},{},{words},{image},{estimate},{},{},{},{lookup}",
                source.len(),source.lines().count(),samples[7],samples[0],samples[14]);
        }
    }
}
