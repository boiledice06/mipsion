# Assembler Source Map

Batch 81 adds `assembler::assemble_with_metadata(source, load_address)`. The existing
`assemble` signature, image layout, instruction encodings and diagnostics are preserved.
Both entry points parse, lay out, resolve and emit once through the same pipeline.

## Public contract

`AssemblyWithMetadata` has `assembly: Assembly` and `source_map: SourceMap`.
`SourceMap` privately owns address-ordered instruction entries, statement entries and
a source-line index. Read-only methods are `instructions()`, `statements()`,
`instruction_at(address)`, `instruction_matching(address, word)`,
`instructions_for_line(line)`, `instructions_for_statement(id)` and
`instructions_for_span(span)`.

`InstructionMapping` exposes address, image_offset, word, statement_id,
expansion_index and expansion_count through methods with those names.
`StatementMapping` exposes source, origin and instruction_range.
`InstructionOrigin` distinguishes Instruction and PseudoInstruction.
SourceMap does not clone the source or instruction image.

Statements are identified by their index in address order, local to one result.
The same source and base produce identical identities. The line index is sorted
independently, so mixed section source order does not determine the lookup order.
Address/word queries return an exact match or None. Line/span queries return a
contiguous instruction slice or an empty slice. Span matching compares all fields.
Address lookup is O(log N), line/span O(log S), statement O(1). Ordered iteration
is O(N). Line zero and unknown IDs return empty slices.

## Coordinates

`SourceSpan { start, end, start_offset, end_offset }` is half-open.
Locations retain one-based lines and UTF-8 byte columns after stripping the initial
BOM. Offsets are zero-based byte positions into the original source, including
the BOM and all original line separators. Mnemonic-to-last-token spans exclude
preceding labels, whitespace and trailing comments. The lexer tracks the actual
last token end, including correctly terminated quoted strings.

For BOM followed by `  nop\r\n`, the span is (1,3)..(1,6), offsets [5,8).
For `é😀x`, x has UTF-8 column 7 and UTF-16 column 4.
The future editor adapter validates a line and byte boundary, takes the prefix
before column-1, and computes `prefix.encode_utf16().count() + 1`.
An editor model retaining the BOM adds one UTF-16 unit on the first line.
Tabs count as one unit. Invalid byte boundaries and out-of-range coordinates
must be rejected. No public conversion helper or editor integration is introduced.

## Emission and validity

Entries come from the exact byte interval appended by a successful instruction
encoder call. Its length is checked against layout size and word alignment;
little-endian words are read from emitted bytes.
li and la always produce two entries with expansion indexes 0 and 1.
nop, move, b and bal produce one entry. All words share their statement identity.
Directive bytes, .word, alignment, section padding, labels and comments generate
no instruction mappings. Instructions always belong to .text.
The final valid starting address is 0xFFFFFFFC.

An address and fetched-word match is necessary for runtime association. Loaded
revision identity and source/assembled/loaded revisions are separate requirements.
Static metadata carries no cycle, retirement, pipeline or dynamic fetch identity.

## Allocation budget and peak memory

`MAX_SOURCE_MAP_BYTES` is 64 MiB. Requested and allocated collection capacities
are checked using checked addition/multiplication and fallible reserve.
Three vectors reserve once before emission: N instructions, S statements and S
line-index pairs. Successful collection performs no per-entry allocation.
Line-index sorting uses allocation-free unstable sorting with unique line keys.

On the measured x64 layout, instruction entries occupy 32 bytes, statement entries
72 bytes and line-index pairs 16 bytes. The retained buffer estimate is
32*N + 88*S bytes, using actual capacities in the implementation budget check.
The SourceMap vector headers are inline storage; allocator bookkeeping is outside
Vec capacity accounting. Benchmarks report size-of-based estimates separately
from measured execution times.

The metadata temporary working set consists of these same buffers plus bounded
stack locals. No second metadata image, growing vector replacement or allocating
sort is used. Parser/layout/symbol tables, the input, output image and allocator
internals remain separate contributors to total process peak memory. The parser
retains two extra usize values per statement for source coordinates even on the
ordinary path. Release comparison with the accepted baseline measures this cost.

If metadata allocation or budget validation fails, the collector drops its buffers
and remembers a static failure reason. Further records allocate no metadata.
The ordinary assembly validation and emission continues. An existing source
Diagnostic wins over this deferred error. Valid source then returns Layout at
(1,1) with either `could not allocate source map` or
`source map exceeds 64 MiB metadata limit`. No partial result is returned.
The existing parser and image allocations retain their established behavior.

## Reproduction

Use Rust 1.91.0. Run the repository's full Core gates and Studio workflow.
The external integration test is `tests/assembler_metadata.rs`.
Allocation-failure tests inject failure at each of the three metadata reserve
operations; ordinary assembly stays independent of these test-only hooks.

```text
cargo +1.91.0 test --locked
cargo +1.91.0 test --locked --release
cargo +1.91.0 build --locked --release
python tools/verify_source_map.py source-map-artifacts
```

The independent audit extracts accepted commit
`16059d973ad069794e971938edf4785b59c42981`, builds its library separately and
compares full Debug-format Assembly/Diagnostic snapshots against both current
entry points for 237 fixtures. GNU golden words independently cover all 200 forms.
Release measurements use six fixed workloads, 3 warm-ups, 15 samples and 10,000
address lookups per metadata sample. CSV files report median/min/max in ns,
source bytes, source-line statement count (including section switches), image
bytes, metadata entries, calculated buffer sizes and lookup cost. Plain-mode
word/metadata columns are zero because that driver does not collect a map.
Counts for emitted words are supplied by the metadata row of the same workload.
No application B0–B4 benchmark is implied.
