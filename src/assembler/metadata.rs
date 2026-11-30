//! Static source associations. All collections are privately owned and read-only.
use super::{Assembly, Diagnostic, ErrorKind, SourceLocation, encoder, parser::Statement};
use std::{mem::size_of, ops::Range};

/// Maximum combined allocated capacity of the three SourceMap vectors.
/// Allocator bookkeeping, input, parser/layout, symbols and image are separate.
pub const MAX_SOURCE_MAP_BYTES: usize = 64 * 1024 * 1024;

/// An assembly image and the static associations for that exact image.
#[derive(Debug, PartialEq, Eq)]
pub struct AssemblyWithMetadata {
    pub assembly: Assembly,
    pub source_map: SourceMap,
}

/// Half-open statement span. Columns match BOM-stripped diagnostics; offsets
/// index the original UTF-8 input, including its BOM and CRLF bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceSpan {
    pub start: SourceLocation,
    pub end: SourceLocation,
    pub start_offset: usize,
    pub end_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstructionOrigin {
    Instruction,
    PseudoInstruction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionMapping {
    address: u32,
    image_offset: usize,
    word: u32,
    statement_id: usize,
    expansion_index: u32,
    expansion_count: u32,
}

impl InstructionMapping {
    pub fn address(&self) -> u32 {
        self.address
    }
    pub fn image_offset(&self) -> usize {
        self.image_offset
    }
    pub fn word(&self) -> u32 {
        self.word
    }
    pub fn statement_id(&self) -> usize {
        self.statement_id
    }
    pub fn expansion_index(&self) -> u32 {
        self.expansion_index
    }
    pub fn expansion_count(&self) -> u32 {
        self.expansion_count
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementMapping {
    source: SourceSpan,
    origin: InstructionOrigin,
    instructions: Range<usize>,
}

impl StatementMapping {
    pub fn source(&self) -> SourceSpan {
        self.source
    }
    pub fn origin(&self) -> InstructionOrigin {
        self.origin
    }
    pub fn instruction_range(&self) -> Range<usize> {
        self.instructions.clone()
    }
}

/// Instruction and statement order is ascending image address. Statement IDs
/// are local to this assembly. Source-line ordering is indexed independently.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SourceMap {
    instructions: Vec<InstructionMapping>,
    statements: Vec<StatementMapping>,
    lines: Vec<(usize, usize)>,
}

impl SourceMap {
    pub fn instructions(&self) -> &[InstructionMapping] {
        &self.instructions
    }
    pub fn statements(&self) -> &[StatementMapping] {
        &self.statements
    }

    /// Exact aligned address lookup, O(log N). Data and padding return None.
    pub fn instruction_at(&self, address: u32) -> Option<&InstructionMapping> {
        self.instructions
            .binary_search_by_key(&address, |entry| entry.address)
            .ok()
            .map(|index| &self.instructions[index])
    }

    /// Static word match. Runtime provenance also requires loaded revision identity.
    pub fn instruction_matching(&self, address: u32, word: u32) -> Option<&InstructionMapping> {
        self.instruction_at(address)
            .filter(|entry| entry.word == word)
    }

    /// All emitted words for the single instruction statement on this line, O(log S).
    pub fn instructions_for_line(&self, line: usize) -> &[InstructionMapping] {
        self.lines
            .binary_search_by_key(&line, |&(line, _)| line)
            .ok()
            .map_or(&[], |index| {
                self.instructions_for_statement(self.lines[index].1)
            })
    }

    pub fn instructions_for_statement(&self, id: usize) -> &[InstructionMapping] {
        self.statements
            .get(id)
            .map_or(&[], |entry| &self.instructions[entry.instructions.clone()])
    }

    /// Exact span equality, including absolute offsets, O(log S).
    pub fn instructions_for_span(&self, span: SourceSpan) -> &[InstructionMapping] {
        let entries = self.instructions_for_line(span.start.line);
        entries
            .first()
            .filter(|entry| self.statements[entry.statement_id].source == span)
            .map_or(&[], |_| entries)
    }
}

const LIMIT: &str = "source map exceeds 64 MiB metadata limit";
const ALLOCATION: &str = "could not allocate source map";
const INVARIANT: &str = "invalid emitted source map interval";

#[cfg(test)]
std::thread_local! {
    static RESERVE_FAILURE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

fn reserve<T>(values: &mut Vec<T>, count: usize) -> Result<(), ()> {
    #[cfg(test)]
    if RESERVE_FAILURE.with(|state| match state.get() {
        Some(0) => true,
        Some(left) => {
            state.set(Some(left - 1));
            false
        }
        None => false,
    }) {
        return Err(());
    }
    values.try_reserve_exact(count).map_err(|_| ())
}

fn capacity_bytes(words: usize, statements: usize, lines: usize) -> Option<usize> {
    words
        .checked_mul(size_of::<InstructionMapping>())?
        .checked_add(statements.checked_mul(size_of::<StatementMapping>())?)?
        .checked_add(lines.checked_mul(size_of::<(usize, usize)>())?)
}

pub(super) struct Collector {
    map: SourceMap,
    failure: Option<&'static str>,
}

impl Collector {
    pub(super) fn new(counts: Option<(usize, usize)>, budget: usize) -> Self {
        let mut collector = Self {
            map: SourceMap::default(),
            failure: None,
        };
        let Some((words, statements)) = counts else {
            collector.fail(LIMIT);
            return collector;
        };
        if capacity_bytes(words, statements, statements).is_none_or(|bytes| bytes > budget) {
            collector.fail(LIMIT);
            return collector;
        }
        // Each vector reserves once. No per-statement or per-word allocations occur.
        if reserve(&mut collector.map.instructions, words).is_err()
            || reserve(&mut collector.map.statements, statements).is_err()
            || reserve(&mut collector.map.lines, statements).is_err()
        {
            collector.fail(ALLOCATION);
            return collector;
        }
        if capacity_bytes(
            collector.map.instructions.capacity(),
            collector.map.statements.capacity(),
            collector.map.lines.capacity(),
        )
        .is_none_or(|bytes| bytes > budget)
        {
            collector.fail(LIMIT);
        }
        collector
    }

    fn fail(&mut self, message: &'static str) {
        self.failure = Some(message);
        self.map = SourceMap::default();
    }

    pub(super) fn record(
        &mut self,
        statement: &Statement<'_>,
        address: u64,
        offset: usize,
        bytes: &[u8],
    ) {
        if self.failure.is_some() {
            return;
        }
        let Some(span) = statement
            .line_offset
            .checked_add(statement.location.column - 1)
            .zip(statement.line_offset.checked_add(statement.end_column - 1))
            .map(|(start_offset, end_offset)| SourceSpan {
                start: statement.location,
                end: SourceLocation {
                    line: statement.location.line,
                    column: statement.end_column,
                },
                start_offset,
                end_offset,
            })
        else {
            self.fail(INVARIANT);
            return;
        };
        let count = bytes.len() / 4;
        let valid = bytes.len() as u64 == encoder::size(statement)
            && bytes.len().is_multiple_of(4)
            && address.is_multiple_of(4)
            && u32::try_from(address).is_ok()
            && address
                .checked_add(bytes.len() as u64)
                .is_some_and(|end| end <= (1u64 << 32))
            && offset.checked_add(bytes.len()).is_some()
            && count <= u32::MAX as usize
            && self
                .map
                .instructions
                .len()
                .checked_add(count)
                .is_some_and(|n| n <= self.map.instructions.capacity())
            && self.map.statements.len() < self.map.statements.capacity()
            && self.map.lines.len() < self.map.lines.capacity();
        if !valid {
            self.fail(INVARIANT);
            return;
        }
        let id = self.map.statements.len();
        let first = self.map.instructions.len();
        for (index, word) in bytes.as_chunks::<4>().0.iter().enumerate() {
            self.map.instructions.push(InstructionMapping {
                address: (address + (index * 4) as u64) as u32,
                image_offset: offset + index * 4,
                word: u32::from_le_bytes(*word),
                statement_id: id,
                expansion_index: index as u32,
                expansion_count: count as u32,
            });
        }
        self.map.statements.push(StatementMapping {
            source: span,
            origin: if matches!(
                statement.name.as_str(),
                "nop" | "move" | "b" | "bal" | "li" | "la"
            ) {
                InstructionOrigin::PseudoInstruction
            } else {
                InstructionOrigin::Instruction
            },
            instructions: first..self.map.instructions.len(),
        });
        self.map.lines.push((span.start.line, id));
    }

    pub(super) fn finish(mut self) -> Result<SourceMap, Diagnostic> {
        if let Some(message) = self.failure {
            return Err(SourceLocation { line: 1, column: 1 }.error(ErrorKind::Layout, message));
        }
        // Unstable sorting has no allocation, and each source line is unique.
        self.map.lines.sort_unstable_by_key(|&(line, _)| line);
        Ok(self.map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_allocation_failure_releases_capacity_and_preserves_diagnostics() {
        for fail_after in 0..3 {
            RESERVE_FAILURE.with(|state| state.set(Some(fail_after)));
            let collector = Collector::new(Some((2, 1)), MAX_SOURCE_MAP_BYTES);
            assert_eq!(collector.map.instructions.capacity(), 0);
            assert_eq!(collector.map.statements.capacity(), 0);
            assert_eq!(collector.map.lines.capacity(), 0);
            assert_eq!(collector.finish().unwrap_err().message, ALLOCATION);
            RESERVE_FAILURE.with(|state| state.set(Some(fail_after)));
            let source = "nop\nj missing";
            let result = super::super::assemble_internal(source, 0, Some(MAX_SOURCE_MAP_BYTES));
            assert_eq!(
                result.unwrap_err(),
                super::super::assemble(source, 0).unwrap_err()
            );
            RESERVE_FAILURE.with(|state| state.set(None));
        }
    }

    #[test]
    fn checked_capacity_budget_and_zero_instruction_map() {
        assert_eq!(capacity_bytes(usize::MAX, 1, 1), None);
        assert!(Collector::new(Some((0, 0)), 0).finish().is_ok());
        let size = capacity_bytes(2, 1, 1).unwrap();
        assert!(Collector::new(Some((2, 1)), size).finish().is_ok());
        assert_eq!(
            Collector::new(Some((2, 1)), size - 1)
                .finish()
                .unwrap_err()
                .message,
            LIMIT
        );
        assert_eq!(
            Collector::new(None, MAX_SOURCE_MAP_BYTES)
                .finish()
                .unwrap_err()
                .message,
            LIMIT
        );
    }

    #[test]
    fn metadata_failure_keeps_source_error_precedence() {
        let invalid = "nop\nj missing";
        assert_eq!(
            super::super::assemble_internal(invalid, 0, Some(0)).unwrap_err(),
            super::super::assemble(invalid, 0).unwrap_err()
        );
        let error = super::super::assemble_internal("nop", 0, Some(0)).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Layout);
        assert_eq!(error.message, LIMIT);
    }

    #[test]
    fn failed_collector_never_reserves_again() {
        let mut collector = Collector::new(Some((1, 1)), 0);
        let parsed = super::super::parser::parse("nop").unwrap();
        let statement = parsed[0].statement.as_ref().unwrap();
        for _ in 0..10 {
            collector.record(statement, 0, 0, &[0; 4]);
            assert_eq!(collector.map.instructions.capacity(), 0);
            assert_eq!(collector.map.statements.capacity(), 0);
            assert_eq!(collector.map.lines.capacity(), 0);
        }
        assert_eq!(collector.finish().unwrap_err().message, LIMIT);
    }
}
