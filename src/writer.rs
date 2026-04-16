use crate::{
    BLOCK_ADVISORY_VALUE, Block, Config, Error, MemType, RelocData, Result, convert_str_to_latin1,
    round_up4_usize, to_longword_rounded_up, to_longword32_rounded_up, to_longword32_strict,
    u16_from_usize, u32_from_usize, usize_from_u32,
};
use std::io::{Seek, SeekFrom, Write};

/// Writes blocks to a stream implementing `Write + Seek`.
///
/// It's the callers responsibility to write all the appropriate blocks (including `Header`,
/// `Unit`, `End`, `Overlay`, `Break`, `Lib` and `Index`) in the correct order.
///
/// # Examples
///
/// Writing a simple Amiga executable:
///
/// ```no_run
/// # use hunkfile::{Result, Hunk, Block, BlockWriter, Config, MemType, Header};
/// # fn example() -> Result<()> {
/// let mut bufwriter = std::io::BufWriter::new(std::fs::File::create("simple")
///     .expect("can't open file"));
/// let mut bwriter = BlockWriter::new(&mut bufwriter, Config::default())
///     .expect("write error");
/// let code_block = Block::Code { mem_type: MemType::Any, code: vec![ 0x4e, 0x75 ] }; // "RTS"
/// let hunks = vec![Hunk {
///     blocks: vec![ code_block.clone() ]
/// }];
/// bwriter.write_block(&Block::Header {
///     header: Header::new_from_hunks(&hunks)?
/// })?;
/// bwriter.write_block(&code_block)?;
/// bwriter.write_block(&Block::End)?;
/// # Ok(())
/// # }
/// ```
pub struct BlockWriter<W>
where
    W: Write + Seek,
{
    /// The underlying writer.
    stream: W,
    /// Config.
    config: Config,
    /// The previous Lib block stream position to update its size.
    previous_lib_pos: Option<u64>,
}

impl<W: Write + Seek> BlockWriter<W> {
    /// Create a new `BlockWriter`. The given stream must implement the `Write + Seek` traits.
    pub fn new(stream: W, config: Config) -> Result<BlockWriter<W>> {
        Ok(BlockWriter {
            stream,
            config,
            previous_lib_pos: None,
        })
    }

    /// Returns the config used by this writer.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Writes one block to the stream.
    ///
    /// There's special processing for writing the `Lib` and `Index` blocks. When the `Index` block
    /// is written, the stream position difference between the previous `Lib` block and
    /// the `Index` block is calculated and the size of the previous `Lib` block is updated.
    /// If the `Index` block is never written, then the size of the `Lib` block is left to zero.
    pub fn write_block(&mut self, block: &Block) -> Result<()> {
        // remember the lib block stream position
        if matches!(*block, Block::Lib { byte_size: _ }) {
            self.previous_lib_pos = Some(self.stream.stream_position()?);
        }
        // index block forces the lib size to be updated
        if matches!(block, Block::Index { data: _ })
            && let Some(lib_pos) = self.previous_lib_pos
        {
            let index_pos = self.stream.stream_position()?;
            let size = u32::try_from(index_pos - lib_pos - 8)
                .map_err(|_| Error::SizeTooLarge("lib size too large"))?;
            if size % 4 != 0 {
                return Err(Error::InvalidValue(
                    "lib size must be a multiple of 4",
                    u64::from(size),
                ));
            }
            self.stream.seek(SeekFrom::Start(lib_pos + 4))?;
            write_u32(&mut self.stream, to_longword32_strict(size)?)?;
            self.stream.seek(SeekFrom::Start(index_pos))?;
            self.previous_lib_pos = None;
        }
        // block type
        let block_type = if self.config.map_reloc32short
            && let Block::Reloc32Short { .. } = block
        {
            // Reloc32Short becomes DRel32
            crate::BLOCK_TYPE_DREL32
        } else if let Block::Advisory {
            block_type,
            data: _,
        } = block
        {
            if *block_type >= BLOCK_ADVISORY_VALUE {
                return Err(Error::InvalidValue(
                    "invalid advisory block type",
                    u64::from(*block_type),
                ));
            }
            block_type | BLOCK_ADVISORY_VALUE
        } else {
            block.raw_type_value()
        };
        // write block type and memory type for some blocks (memory type in blocks is useful
        // in object files but have no effect in executables)
        let mem_type = block.mem_type().unwrap_or(MemType::Any);
        write_u32(
            &mut self.stream,
            block_type | u32_from_usize(mem_type.raw_value())?,
        )?;
        if let MemType::Custom(cval) = mem_type {
            // note: this is undocumented and may be wrong, so it has been disabled.
            // write custom memory type value
            //write_u32(&mut self.stream, cval)?;
            return Err(Error::InvalidValue(
                "blocks with custom memory type are not supported",
                u64::from(cval),
            ));
        }
        // block data
        match block {
            Block::Unit { unit_name } => {
                write_string(&mut self.stream, unit_name)?;
            }
            Block::Name { name } => {
                write_string(&mut self.stream, name)?;
            }
            Block::Code { mem_type: _, code } => {
                let len = to_longword_rounded_up(code.len());
                write_usize(&mut self.stream, len)?;
                write_padded_to_4(&mut self.stream, code)?;
            }
            Block::Data { mem_type: _, data } => {
                let len = to_longword_rounded_up(data.len());
                write_usize(&mut self.stream, len)?;
                write_padded_to_4(&mut self.stream, data)?;
            }
            Block::Bss {
                mem_type: _,
                length_in_bytes,
            } => {
                let len = to_longword32_rounded_up(*length_in_bytes);
                write_u32(&mut self.stream, len)?;
            }
            Block::Reloc32 { relocs } => {
                write_relocs32(&mut self.stream, relocs)?;
            }
            Block::Reloc16 { relocs } => {
                write_relocs32(&mut self.stream, relocs)?;
            }
            Block::Reloc8 { relocs } => {
                write_relocs32(&mut self.stream, relocs)?;
            }
            Block::Ext { symbols } => {
                for symbol in symbols {
                    // write type byte and symbol name
                    let symbol_name_bytes = convert_str_to_latin1(&symbol.name)?;
                    let name_len = to_longword_rounded_up(symbol_name_bytes.len());
                    if name_len > 0x00ff_ffff {
                        return Err(Error::SizeTooLarge("symbol name length too large"));
                    }
                    let typ = u32::from(symbol.value.to_raw_value());
                    let typ_name_len = u32_from_usize(name_len)?;
                    write_u32(&mut self.stream, typ << 24 | typ_name_len)?;
                    write_padded_to_4(&mut self.stream, &symbol_name_bytes)?;
                    // write value
                    match &symbol.value {
                        crate::ExtSymbolValue::Symb { value }
                        | crate::ExtSymbolValue::Def { value }
                        | crate::ExtSymbolValue::Abs { value }
                        | crate::ExtSymbolValue::Res { value } => {
                            write_u32(&mut self.stream, *value)?;
                        }
                        crate::ExtSymbolValue::Ref32 { offsets }
                        | crate::ExtSymbolValue::Ref16 { offsets }
                        | crate::ExtSymbolValue::Ref8 { offsets }
                        | crate::ExtSymbolValue::DRef32 { offsets }
                        | crate::ExtSymbolValue::DRef16 { offsets }
                        | crate::ExtSymbolValue::DRef8 { offsets }
                        | crate::ExtSymbolValue::RelRef32 { offsets }
                        | crate::ExtSymbolValue::AbsRef16 { offsets }
                        | crate::ExtSymbolValue::AbsRef8 { offsets } => {
                            write_usize(&mut self.stream, offsets.len())?;
                            for r in offsets {
                                write_u32(&mut self.stream, *r)?;
                            }
                        }
                        crate::ExtSymbolValue::Common { size, offsets }
                        | crate::ExtSymbolValue::RelCommon { size, offsets } => {
                            write_u32(&mut self.stream, *size)?;
                            write_usize(&mut self.stream, offsets.len())?;
                            for r in offsets {
                                write_u32(&mut self.stream, *r)?;
                            }
                        }
                    }
                }
                write_u32(&mut self.stream, 0x00000000)?; // end of symbols
            }
            Block::Symbol { symbols } => {
                for symbol in symbols {
                    // the top-most byte is used for symbol type, which must always be 0
                    if symbol.name.len() > 0x00ff_ffff {
                        return Err(Error::InvalidValue(
                            "symbol name length is too large",
                            u64::try_from(symbol.name.len()).unwrap_or(0),
                        ));
                    }
                    write_string(&mut self.stream, &symbol.name)?;
                    write_u32(&mut self.stream, symbol.offset)?;
                }
                write_u32(&mut self.stream, 0x00000000)?; // end of symbols
            }
            Block::Debug { data } => {
                write_usize(&mut self.stream, to_longword_rounded_up(data.len()))?;
                write_padded_to_4(&mut self.stream, data)?;
            }
            Block::End => {}
            Block::Header { header } => {
                for reslib_name in &header.resident_libraries {
                    write_string(&mut self.stream, reslib_name)?;
                }
                write_u32(&mut self.stream, 0x00000000)?; // end of resident libraries
                write_u32(&mut self.stream, header.number_of_segments)?;
                write_u32(&mut self.stream, header.first_loadable)?;
                write_u32(&mut self.stream, header.last_loadable)?;
                for segment in &header.mem_segments {
                    let len = usize_from_u32(to_longword32_rounded_up(segment.byte_size))?;
                    let memtype_len = segment.mem_type.raw_value() | len;
                    write_usize(&mut self.stream, memtype_len)?;
                    if let MemType::Custom(cval) = segment.mem_type {
                        write_u32(&mut self.stream, cval)?;
                    }
                }
            }
            Block::Overlay { data } => {
                if data.is_empty() {
                    return Err(Error::InvalidValue("no overlay data", 0));
                }
                let total_size = to_longword_rounded_up(data.len()) - 1;
                write_usize(&mut self.stream, total_size)?;
                write_padded_to_4(&mut self.stream, data)?;
            }
            Block::Break => {}
            Block::DRel32 { relocs } => {
                write_relocs32(&mut self.stream, relocs)?;
            }
            Block::DRel16 { relocs } => {
                write_relocs32(&mut self.stream, relocs)?;
            }
            Block::DRel8 { relocs } => {
                write_relocs32(&mut self.stream, relocs)?;
            }
            Block::Lib { byte_size: _ } => {
                write_u32(&mut self.stream, 0)?;
            }
            Block::Index { data } => {
                write_usize(&mut self.stream, to_longword_rounded_up(data.len()))?;
                write_padded_to_4(&mut self.stream, data)?;
            }
            Block::Reloc32Short { relocs } => {
                write_relocs16(&mut self.stream, relocs)?;
            }
            Block::RelReloc32 { relocs } => {
                write_relocs32(&mut self.stream, relocs)?;
            }
            Block::AbsReloc16 { relocs } => {
                write_relocs16(&mut self.stream, relocs)?;
            }
            Block::Advisory {
                block_type: _,
                data,
            } => {
                let len = to_longword_rounded_up(data.len());
                write_usize(&mut self.stream, len)?;
                write_padded_to_4(&mut self.stream, data)?;
            }
        }
        Ok(())
    }

    /// Writes a `Lib` block with the given size.
    ///
    /// Use this if you don't want to use the `write_block()`'s automatic size calculation.
    /// Writing the `Index` block after this will not make any updates to other blocks.
    pub fn write_lib_block(&mut self, byte_size: u32) -> Result<()> {
        write_u32(&mut self.stream, byte_size)?;
        self.previous_lib_pos = None;
        Ok(())
    }

    /// Flushes the underlying writer.
    pub fn flush(&mut self) -> Result<()> {
        self.stream.flush()?;
        Ok(())
    }

    /// Consumes the `BlockWriter` returning the wrapped writer.
    pub fn into_inner(self) -> W {
        self.stream
    }

    /// Gets a reference to the underlying writer.
    ///
    /// Care should be taken to avoid modifying the internal state of the underlying writer
    /// as doing so may create a corrupted hunk file.
    pub const fn get_ref(&self) -> &W {
        &self.stream
    }

    /// Gets a mutable reference to the underlying writer.
    ///
    /// Care should be taken to avoid modifying the internal state of the underlying writer
    /// as doing so may create a corrupted hunk file.
    pub fn get_mut(&mut self) -> &mut W {
        &mut self.stream
    }
}

fn write_relocs32<W: Write>(stream: &mut W, relocs: &[RelocData]) -> Result<()> {
    for reloc in relocs {
        write_usize(stream, reloc.offsets.len())?;
        write_u32(stream, reloc.hunk_number)?;
        for offset in &reloc.offsets {
            write_u32(stream, *offset)?;
        }
    }
    write_u32(stream, 0x00000000)?; // end of relocs
    Ok(())
}

fn write_relocs16<W: Write>(stream: &mut W, relocs: &[RelocData]) -> Result<()> {
    let mut bytes_written = 0u32;
    for reloc in relocs {
        write_u16(stream, u16_from_usize(reloc.offsets.len())?)?;
        bytes_written += 2;
        write_u16(
            stream,
            u16::try_from(reloc.hunk_number)
                .map_err(|_| Error::SizeTooLarge("reloc hunk number greater than 65535"))?,
        )?;
        bytes_written += 2;
        for offset in &reloc.offsets {
            write_u16(
                stream,
                u16::try_from(*offset).map_err(|_| {
                    Error::InvalidValue("offset value out of range", u64::from(*offset))
                })?,
            )?;
            bytes_written += 2;
        }
    }
    write_u16(stream, 0x0000)?; // end of relocs
    bytes_written += 2;
    if bytes_written & 3 != 0 {
        write_u16(stream, 0x0000)?; // padding to longword
    }
    Ok(())
}

/// Writes `data` so that it is padded with zeros to the next multiple of 4.
fn write_padded_to_4<W: Write>(stream: &mut W, data: &[u8]) -> Result<()> {
    stream.write_all(data)?;
    for _ in data.len()..round_up4_usize(data.len())? {
        stream.write_all(&[0])?;
    }
    Ok(())
}

fn write_u16<W: Write>(stream: &mut W, value: u16) -> Result<()> {
    stream.write_all(&value.to_be_bytes())?;
    Ok(())
}

fn write_u32<W: Write>(stream: &mut W, value: u32) -> Result<()> {
    stream.write_all(&value.to_be_bytes())?;
    Ok(())
}

/// Writes `usize` as a 32-bit integer (4 bytes). Returns an error if value is too large.
fn write_usize<W: Write>(stream: &mut W, value: usize) -> Result<()> {
    let Ok(v32) = u32::try_from(value) else {
        return Err(Error::SizeTooLarge("size too large"));
    };
    stream.write_all(&v32.to_be_bytes())?;
    Ok(())
}

fn write_string<W: Write>(stream: &mut W, s: &str) -> Result<()> {
    let bytes = convert_str_to_latin1(s)?;
    write_usize(stream, to_longword_rounded_up(bytes.len()))?;
    write_padded_to_4(stream, &bytes)?;
    Ok(())
}
