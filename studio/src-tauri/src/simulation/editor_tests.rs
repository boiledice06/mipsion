use super::*;
use mipsion::{assembler::assemble_with_metadata, cpu::Cpu};

#[test]
fn source_mapping_is_bounded_and_preserves_pseudo_expansion_and_word_identity() {
    let assembled = assemble_with_metadata(
        "\u{feff}# 한😀\r\n.text\r\nmain: li $t0, 0x12345678 # comment\r\nnop",
        0,
    )
    .unwrap();
    let words: Vec<_> = assembled
        .source_map
        .instructions()
        .iter()
        .map(|m| (m.address(), m.word()))
        .collect();
    let image = ProgramImage::assembled(
        assembled,
        RevisionTags {
            source: Some(19),
            assembled: Some(25),
        },
    )
    .unwrap();
    let a = image.source_mapping(words[0].0, words[0].1);
    let b = image.source_mapping(words[1].0, words[1].1);
    assert_eq!(a.span, b.span);
    assert_eq!(a.span.unwrap().start.line, 3);
    assert_eq!((a.expansion_index, a.expansion_count), (0, 2));
    assert_eq!((b.expansion_index, b.expansion_count), (1, 2));
    assert!(
        image
            .source_mapping(words[0].0, words[0].1 ^ 1)
            .span
            .is_none()
    );
    assert!(image.source_mapping(1, words[0].1).span.is_none());
    assert_eq!(a.revisions.source, Some(19));
    assert!(std::mem::size_of_val(&a) < 128);
}

#[test]
fn source_mapping_query_is_read_only_and_rejects_stale_loaded_generation() {
    let (_owner, controller, _reader) = WorkerOwner::spawn().unwrap();
    let assembled = assemble_with_metadata("li $t0, 0x12345678\nnop", 0).unwrap();
    let word = assembled.source_map.instructions()[0].word();
    let mut cpu = Cpu::new();
    cpu.write_pc(0);
    cpu.write_next_pc(4);
    let status = controller
        .submit(Command::Load {
            expected_generation: 0,
            spec: LoadSpec {
                program: ProgramImage::assembled(
                    assembled,
                    RevisionTags {
                        source: Some(7),
                        assembled: Some(8),
                    },
                )
                .unwrap(),
                initial_cpu: cpu,
                memory_size: 4096,
                engine: EngineConfig::Functional,
            },
        })
        .unwrap()
        .wait()
        .unwrap()
        .status;
    let reply = controller
        .submit(Command::SourceMapping {
            expected_generation: status.generation,
            loaded_revision: status.loaded_revision,
            address: 0,
            word,
        })
        .unwrap()
        .wait()
        .unwrap();
    assert_eq!(reply.status, status);
    assert_eq!(reply.mapping.unwrap().revisions.assembled, Some(8));
    assert_eq!(
        controller
            .submit(Command::SourceMapping {
                expected_generation: status.generation,
                loaded_revision: status.loaded_revision + 1,
                address: 0,
                word
            })
            .unwrap()
            .wait(),
        Err(Error::StaleGeneration)
    );
    assert_eq!(
        controller
            .submit(Command::SourceMapping {
                expected_generation: status.generation + 1,
                loaded_revision: status.loaded_revision,
                address: 0,
                word
            })
            .unwrap()
            .wait(),
        Err(Error::StaleGeneration)
    );
    assert_eq!(controller.status(), status);
}
