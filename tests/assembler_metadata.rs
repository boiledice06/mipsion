use mipsion::assembler::{
    Assembly, Diagnostic, ErrorKind, InstructionOrigin, SourceLocation, assemble,
    assemble_with_metadata,
};

fn check(source: &str, base: u32) {
    let plain = assemble(source, base);
    let annotated = assemble_with_metadata(source, base);
    match (plain, annotated) {
        (Ok(plain), Ok(result)) => {
            assert_eq!(plain, result.assembly);
            let map = &result.source_map;
            let mut previous = None;
            for entry in map.instructions() {
                assert_eq!(entry.address() & 3, 0);
                assert_eq!(
                    entry.address() as u64,
                    base as u64 + entry.image_offset() as u64
                );
                assert!(previous.is_none_or(|address| address < entry.address()));
                previous = Some(entry.address());
                let bytes: [u8; 4] = plain.bytes[entry.image_offset()..entry.image_offset() + 4]
                    .try_into()
                    .unwrap();
                assert_eq!(entry.word(), u32::from_le_bytes(bytes));
                assert!(entry.expansion_index() < entry.expansion_count());
                assert_eq!(
                    map.instruction_matching(entry.address(), entry.word()),
                    Some(entry)
                );
                assert!(
                    map.instruction_matching(entry.address(), entry.word() ^ 1)
                        .is_none()
                );
                assert!(map.instruction_at(entry.address() | 1).is_none());
                let span = map.statements()[entry.statement_id()].source();
                assert!(span.start_offset < span.end_offset);
                assert!(source.get(span.start_offset..span.end_offset).is_some());
                assert_eq!(
                    map.instructions_for_span(span),
                    map.instructions_for_line(span.start.line)
                );
                assert_eq!(
                    map.instructions_for_statement(entry.statement_id()),
                    map.instructions_for_line(span.start.line)
                );
            }
            assert_eq!(result, assemble_with_metadata(source, base).unwrap());
            assert!(map.instructions_for_line(0).is_empty());
            assert!(map.instructions_for_statement(usize::MAX).is_empty());
        }
        (Err(plain), Err(annotated)) => assert_eq!(plain, annotated),
        (plain, annotated) => panic!("different outcomes {plain:?} / {annotated:?}"),
    }
}

#[test]
fn explicit_pseudo_words_and_statement_identity() {
    let result =
        assemble_with_metadata("li $t0, 0x12345678\naddu $t1, $t0, $t2", 0x400000).unwrap();
    let entries = result.source_map.instructions();
    assert_eq!(
        entries
            .iter()
            .map(|e| (
                e.address(),
                e.word(),
                e.statement_id(),
                e.expansion_index(),
                e.expansion_count()
            ))
            .collect::<Vec<_>>(),
        [
            (0x400000, 0x3c081234, 0, 0, 2),
            (0x400004, 0x35085678, 0, 1, 2),
            (0x400008, 0x010a4821, 1, 0, 1)
        ]
    );
    assert_eq!(
        result.source_map.statements()[0].origin(),
        InstructionOrigin::PseudoInstruction
    );
    assert_eq!(
        result.source_map.statements()[1].origin(),
        InstructionOrigin::Instruction
    );
    check(
        "top: nop\nmove $t0,$t1\nb end\nbal top\nli $t0,-1\nla $t1,end\nend: nop",
        0x1000,
    );
}

#[test]
fn independent_gnu_200_form_words() {
    let mut source = String::from(".text\n");
    let mut golden = Vec::new();
    for line in include_str!("fixtures/gnu-mips32r2.tsv")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let (word, statement) = line.split_once('\t').unwrap();
        golden.push(u32::from_str_radix(word, 16).unwrap());
        source.push_str(statement);
        source.push('\n');
    }
    source.push_str("target:\n");
    let result = assemble_with_metadata(&source, 0).unwrap();
    assert_eq!(
        result
            .source_map
            .instructions()
            .iter()
            .map(|e| e.word())
            .collect::<Vec<_>>(),
        golden
    );
    assert_eq!(golden.len(), 200);
    check(&source, 0);
}

#[test]
fn bom_tabs_crlf_labels_comments_and_offsets() {
    let source = "\u{feff}\talpha: beta: Li $t0, 1 \t# 😀한글\r\n\tADDU $t1,$t0,$t2 ; é\r\n";
    let result = assemble_with_metadata(source, 0).unwrap();
    let span = result.source_map.statements()[0].source();
    assert_eq!(&source[span.start_offset..span.end_offset], "Li $t0, 1");
    assert_eq!(span.start.line, 1);
    assert_eq!(span.start.column, 15);
    assert_eq!(span.start_offset, 17);
    let span2 = result.source_map.statements()[1].source();
    assert_eq!(
        &source[span2.start_offset..span2.end_offset],
        "ADDU $t1,$t0,$t2"
    );
    assert_eq!(span2.start, SourceLocation { line: 2, column: 2 });
    check(source, 0);
    check("\u{feff}  addiu $t0, $zero, 32768\r\n", 0);
}

#[test]
fn unicode_prefix_whitespace_and_utf16_conversion_contract() {
    let source = "\u{feff}\u{2003}nop # é😀\n.data\n.asciiz \"é😀#;\"";
    let result = assemble_with_metadata(source, 0).unwrap();
    let span = result.source_map.statements()[0].source();
    assert_eq!(span.start.column, 4);
    assert_eq!(span.start_offset, 6);
    let normalized = source
        .strip_prefix('\u{feff}')
        .unwrap()
        .lines()
        .next()
        .unwrap();
    assert!(normalized.is_char_boundary(span.start.column - 1));
    assert_eq!(
        normalized[..span.start.column - 1].encode_utf16().count() + 1,
        2
    );
    let text = "é😀x";
    assert_eq!(&text[6..], "x");
    assert_eq!(text[..6].encode_utf16().count() + 1, 4);
    assert!(!text.is_char_boundary(3));
    assert!(text.get(..99).is_none());
    check(source, 0);
}

#[test]
fn mixed_sections_directives_and_padding_have_no_instruction_entries() {
    let source = ".data\na: .asciiz \"é😀\"\n.text\n.word 0\nx: nop\n.data\n.align 2\nb: .word x\n.text\n.byte 1\n.align 2\ny: li $t0,1";
    let result = assemble_with_metadata(source, 0x1000).unwrap();
    assert_eq!(
        result
            .source_map
            .instructions()
            .iter()
            .map(|e| e.address())
            .collect::<Vec<_>>(),
        [0x1004, 0x100c, 0x1010]
    );
    assert!(result.source_map.instruction_at(0x1000).is_none());
    assert!(result.source_map.instruction_at(0x1008).is_none());
    assert!(result.source_map.instructions_for_line(2).is_empty());
    assert_eq!(result.source_map.instructions_for_line(12).len(), 2);
    check(source, 0x1000);
}

#[test]
fn empty_labels_only_and_section_switches() {
    for source in [
        "",
        "# 😀\r\n\r\n",
        "a: b:",
        ".data\n.text\n.data",
        ".text\n.word 0\n.space 4",
    ] {
        let result = assemble_with_metadata(source, 0).unwrap();
        assert!(result.source_map.instructions().is_empty());
        check(source, 0);
    }
}

#[test]
fn diagnostics_match_existing_first_errors() {
    for source in [
        "j missing",
        "nop\nunknown $0",
        ".data\nnop",
        "a: nop\na: nop",
        ".ascii \"bad",
        ".word 0x100000000",
        ".space 0x10000001",
        "nop\nli $t0,",
        ".byte 1\nnop",
        "a: .data",
        "nop\n.word missing",
        "nop\n.byte 999",
        "li $t0, -2147483649",
    ] {
        check(source, 0);
    }
}

#[test]
fn address_space_and_branch_jump_boundaries() {
    for (source, base) in [
        ("nop", 0xfffffffc),
        ("b 0", 0xfffffffc),
        ("li $t0,1", 0xfffffffc),
        ("nop\nnop", 0xfffffffc),
        ("j 0x10000000", 0x0ffffffc),
        ("b 0x20000", 0),
        ("b 4", 0x20000),
        ("nop", 1),
        (".space 0xffffffff", 0),
        ("nop\na:", 0xfffffffc),
    ] {
        check(source, base);
    }
}

#[test]
fn original_public_structs_remain_constructible() {
    let location = SourceLocation { line: 1, column: 1 };
    let diagnostic = Diagnostic {
        location,
        kind: ErrorKind::Layout,
        message: "fixture".into(),
    };
    assert_eq!(diagnostic.location, location);
    let Assembly {
        bytes,
        load_address,
        text_size,
        data_offset,
        symbols,
    } = Assembly {
        bytes: Vec::new(),
        load_address: 0,
        text_size: 0,
        data_offset: 0,
        symbols: Default::default(),
    };
    assert_eq!(
        (
            bytes.len(),
            load_address,
            text_size,
            data_offset,
            symbols.len()
        ),
        (0, 0, 0, 0, 0)
    );
}
