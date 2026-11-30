//! Two-pass assembly for flat, little-endian MIPS32 Release 2 images.

mod directive;
mod encoder;
mod error;
mod lexer;
mod metadata;
mod operand;
mod parser;
mod symbol;

pub use error::{Diagnostic, ErrorKind, SourceLocation};
pub use metadata::{
    AssemblyWithMetadata, InstructionMapping, InstructionOrigin, MAX_SOURCE_MAP_BYTES, SourceMap,
    SourceSpan, StatementMapping,
};

use directive::Directive;
use operand::Symbols;
use symbol::{Section, assign_sections, define_symbols, next_address};

const MAX_IMAGE_SIZE: usize = 256 * 1024 * 1024;

/// A flat memory image with text first, followed by word-aligned data.
#[derive(Debug, PartialEq, Eq)]
pub struct Assembly {
    pub bytes: Vec<u8>,
    pub load_address: u32,
    pub text_size: usize,
    pub data_offset: usize,
    pub symbols: std::collections::BTreeMap<String, u32>,
}

/// Assemble with the specified word-aligned base address. The first source
/// error is returned with a one-based line and UTF-8 byte column.
pub fn assemble(source: &str, load_address: u32) -> Result<Assembly, Diagnostic> {
    assemble_internal(source, load_address, None).map(|(assembly, _)| assembly)
}

/// Assemble and record static source associations from emitted instruction bytes.
/// Metadata uses a separate 64 MiB allocation budget. Source errors take precedence.
pub fn assemble_with_metadata(
    source: &str,
    load_address: u32,
) -> Result<AssemblyWithMetadata, Diagnostic> {
    let (assembly, source_map) =
        assemble_internal(source, load_address, Some(MAX_SOURCE_MAP_BYTES))?;
    Ok(AssemblyWithMetadata {
        assembly,
        source_map: source_map.expect("metadata requested"),
    })
}

fn assemble_internal(
    source: &str,
    load_address: u32,
    metadata_budget: Option<usize>,
) -> Result<(Assembly, Option<SourceMap>), Diagnostic> {
    let start = SourceLocation { line: 1, column: 1 };
    if load_address & 3 != 0 {
        return Err(start.error(ErrorKind::Misaligned, "load address must be word-aligned"));
    }
    let body = assign_sections(parser::parse(source)?)?;
    let mut symbols = Symbols::new();
    let base = u64::from(load_address);
    let mut address = base;
    let mut entries = Vec::new();
    let mut text_size = 0;
    let mut data_offset = 0;

    for section in [Section::Text, Section::Data] {
        if section == Section::Data {
            text_size = (address - base) as usize;
            if body.iter().any(|(kind, _)| *kind == Section::Data) {
                address = address.next_multiple_of(4);
            }
            data_offset = (address - base) as usize;
        }
        for (_, line) in body.iter().filter(|(kind, _)| *kind == section) {
            define_symbols(line, address, &mut symbols)?;
            let Some(statement) = &line.statement else {
                continue;
            };
            let directive = if statement.name.starts_with('.') {
                Some(Directive::parse(statement, address)?)
            } else {
                if section == Section::Data {
                    return Err(statement
                        .location
                        .error(ErrorKind::Layout, "instructions belong in .text"));
                }
                if address & 3 != 0 {
                    return Err(statement.location.error(
                        ErrorKind::Misaligned,
                        "instruction address must be word-aligned",
                    ));
                }
                None
            };
            let size = match &directive {
                Some(directive) => directive.size(statement)?,
                None => encoder::size(statement),
            };
            entries.push((address, statement, directive));
            address = next_address(address, size, load_address, statement)?;
        }
    }

    let length = (address - base) as usize;
    let mut collector = metadata_budget.map(|budget| {
        let counts = entries
            .iter()
            .filter(|(_, _, directive)| directive.is_none())
            .try_fold(
                (0usize, 0usize),
                |(words, statements), (_, statement, _)| {
                    Some((
                        words.checked_add(encoder::size(statement) as usize / 4)?,
                        statements.checked_add(1)?,
                    ))
                },
            );
        metadata::Collector::new(counts, budget)
    });
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| start.error(ErrorKind::Layout, "could not allocate assembly image"))?;
    for (address, statement, directive) in entries {
        bytes.resize((address - base) as usize, 0);
        match directive {
            Some(directive) => directive.emit(statement, &symbols, &mut bytes)?,
            None => {
                let offset = bytes.len();
                encoder::emit(statement, address as u32, &symbols, &mut bytes)?;
                if let Some(collector) = &mut collector {
                    collector.record(statement, address, offset, &bytes[offset..]);
                }
            }
        }
    }
    bytes.resize(length, 0);
    let source_map = collector.map(metadata::Collector::finish).transpose()?;
    Ok((
        Assembly {
            bytes,
            load_address,
            text_size,
            data_offset,
            symbols,
        },
        source_map,
    ))
}

#[cfg(test)]
mod tests;
