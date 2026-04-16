use crate::{
    Block, Config, Error, ExtSymbol, ExtSymbolValue, Header, MemSegment, MemType, RelocData,
    Result, Symbol, from_longword32, usize_from_u32,
};
use std::io::Read;

/// Reader implementing `Iterator` which reads and returns blocks one by one from a hunk file.
///
/// The returned items are `Option<Result<Block>>`s. Errors are returned if there is
/// an error reading the stream or parsing the hunk format. `None` is returned when the stream ends.
///
/// # Examples
///
/// Low-level reading and writing of blocks:
///
/// ```no_run
/// let bufreader = std::io::BufReader::new(std::fs::File::open("test.lib")
///     .expect("can't open file"));
/// let mut breader = hunkfile::BlockReader::new(bufreader, hunkfile::Config::default())
///     .expect("hunk read error");
/// let mut buf = std::io::Cursor::new(vec![]);
/// let mut bwriter = hunkfile::BlockWriter::new(&mut buf, hunkfile::Config::default())
///     .expect("write error");
/// while let Some(h) = breader.next() {
///     match h {
///         Ok(b) => {
///             println!("block: {:?}", b);
///             bwriter.write_block(&b).expect("write error");
///         },
///         Err(e) => {
///             eprintln!("error: {:?}", e);
///             break;
///         }
///     }
/// }
/// ```
pub struct BlockReader<R> {
    /// Stream implementing Read, underlying reader.
    stream: R,
    /// Config.
    config: Config,
}

impl<R: Read> BlockReader<R> {
    /// Creates a new `BlockReader` to read blocks from `stream`.
    /// The given stream must implement the `Read` trait.
    pub fn new(stream: R, config: Config) -> Result<BlockReader<R>> {
        Ok(BlockReader { stream, config })
    }

    /// Returns the config used by this reader.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Sets the config used by this reader.
    pub(crate) fn set_config(&mut self, config: Config) {
        self.config = config;
    }

    /// Consumes the `BlockReader` returning the wrapped reader.
    pub fn into_inner(self) -> R {
        self.stream
    }

    /// Gets a reference to the underlying reader.
    ///
    /// Care should be taken to avoid modifying the internal state of the underlying reader
    /// as doing so may move the stream position not to point to the next block.
    pub const fn get_ref(&self) -> &R {
        &self.stream
    }

    /// Gets a mutable reference to the underlying reader.
    ///
    /// Care should be taken to avoid modifying the internal state of the underlying reader
    /// as doing so may move the stream position not to point to the next block.
    pub fn get_mut(&mut self) -> &mut R {
        &mut self.stream
    }
}

impl<R: Read> Iterator for BlockReader<R> {
    type Item = Result<Block>;

    fn next(&mut self) -> Option<Self::Item> {
        let block = match read_block(&mut self.stream, &self.config) {
            Ok(Some(b)) => b,
            Ok(None) => {
                return None;
            }
            Err(e) => {
                return Some(Err(e));
            }
        };
        Some(Ok(block))
    }
}

fn read_block(stream: &mut dyn Read, config: &Config) -> Result<Option<Block>> {
    // read the first block type byte first to detect stream end
    let block_type1 = match read_u8(stream) {
        Ok(bt) => u32::from(bt),
        Err(Error::IoError(ref e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Ok(None);
        }
        Err(e) => {
            return Err(e);
        }
    };
    let block_type2 = u32::from(read_u8(stream)?);
    let block_type3 = u32::from(read_u8(stream)?);
    let block_type4 = u32::from(read_u8(stream)?);
    let block_type = (block_type1 << 24) | (block_type2 << 16) | (block_type3 << 8) | block_type4;

    // ignore the 2 top-most bits of block type (they are memory type bits, which
    // are ignored by Amiga loadseg)
    let block = match block_type & 0x3fff_ffff {
        crate::BLOCK_TYPE_UNIT => {
            let unit_name = read_string(stream)?;
            Block::Unit { unit_name }
        }
        crate::BLOCK_TYPE_NAME => {
            let name = read_string(stream)?;
            Block::Name { name }
        }
        crate::BLOCK_TYPE_CODE => {
            // note: derives mem_type from block_type. it can also read custom longword value,
            // which is undocumented and may be wrong.
            let mem_type = read_mem_type(stream, block_type)?;
            let code = read_bytes(stream)?;
            Block::Code { mem_type, code }
        }
        crate::BLOCK_TYPE_DATA => {
            // note: derives mem_type from block_type. it can also read custom longword value,
            // which is undocumented and may be wrong.
            let mem_type = read_mem_type(stream, block_type)?;
            let data = read_bytes(stream)?;
            Block::Data { mem_type, data }
        }
        crate::BLOCK_TYPE_BSS => {
            // note: derives mem_type from block_type. it can also read custom longword value,
            // which is undocumented and may be wrong.
            let mem_type = read_mem_type(stream, block_type)?;
            let len = read_u32(stream)?;
            Block::Bss {
                mem_type,
                length_in_bytes: from_longword32(len)?,
            }
        }
        crate::BLOCK_TYPE_RELOC32 => Block::Reloc32 {
            relocs: read_relocs32(stream)?,
        },
        crate::BLOCK_TYPE_RELOC16 => Block::Reloc16 {
            relocs: read_relocs32(stream)?,
        },
        crate::BLOCK_TYPE_RELOC8 => Block::Reloc8 {
            relocs: read_relocs32(stream)?,
        },
        crate::BLOCK_TYPE_EXT => {
            let mut symbols = vec![];
            loop {
                let typ_namelen = read_u32(stream)?;
                if typ_namelen == 0 {
                    break;
                }
                let type_byte = (typ_namelen >> 24) as u8;
                let name =
                    read_string_with_len(stream, from_longword32(typ_namelen & 0x00ff_ffff)?)?;
                let value = match type_byte {
                    0 => ExtSymbolValue::Symb {
                        value: read_u32(stream)?,
                    },
                    1 => ExtSymbolValue::Def {
                        value: read_u32(stream)?,
                    },
                    2 => ExtSymbolValue::Abs {
                        value: read_u32(stream)?,
                    },
                    3 => ExtSymbolValue::Res {
                        value: read_u32(stream)?,
                    },
                    129 => ExtSymbolValue::Ref32 {
                        offsets: read_symbol_ref_offsets(stream)?,
                    },
                    130 => {
                        let size = read_u32(stream)?;
                        let offsets = read_symbol_ref_offsets(stream)?;
                        ExtSymbolValue::Common { size, offsets }
                    }
                    131 => ExtSymbolValue::Ref16 {
                        offsets: read_symbol_ref_offsets(stream)?,
                    },
                    132 => ExtSymbolValue::Ref8 {
                        offsets: read_symbol_ref_offsets(stream)?,
                    },
                    133 => ExtSymbolValue::DRef32 {
                        offsets: read_symbol_ref_offsets(stream)?,
                    },
                    134 => ExtSymbolValue::DRef16 {
                        offsets: read_symbol_ref_offsets(stream)?,
                    },
                    135 => ExtSymbolValue::DRef8 {
                        offsets: read_symbol_ref_offsets(stream)?,
                    },
                    136 => ExtSymbolValue::RelRef32 {
                        offsets: read_symbol_ref_offsets(stream)?,
                    },
                    137 => {
                        let size = read_u32(stream)?;
                        let offsets = read_symbol_ref_offsets(stream)?;
                        ExtSymbolValue::RelCommon { size, offsets }
                    }
                    138 => ExtSymbolValue::AbsRef16 {
                        offsets: read_symbol_ref_offsets(stream)?,
                    },
                    139 => ExtSymbolValue::AbsRef8 {
                        offsets: read_symbol_ref_offsets(stream)?,
                    },
                    _ => {
                        return Err(Error::UnknownExtType(type_byte));
                    }
                };
                symbols.push(ExtSymbol { name, value });
            }
            Block::Ext { symbols }
        }
        crate::BLOCK_TYPE_SYMBOL => {
            let mut symbols = vec![];
            loop {
                let typ_namelen = read_u32(stream)?;
                if typ_namelen == 0 {
                    break;
                }
                // symbol type is assumed to be EXT_SYMB
                let type_byte = (typ_namelen >> 24) as u8;
                if type_byte != 0 {
                    return Err(Error::InvalidValue(
                        "unsupported symbol type",
                        u64::from(type_byte),
                    ));
                }
                let name =
                    read_string_with_len(stream, from_longword32(typ_namelen & 0x00ff_ffff)?)?;
                if name.is_empty() {
                    break;
                }
                let offset = read_u32(stream)?;
                symbols.push(Symbol { name, offset });
            }
            Block::Symbol { symbols }
        }
        crate::BLOCK_TYPE_DEBUG => {
            let data = read_bytes(stream)?;
            Block::Debug { data }
        }
        crate::BLOCK_TYPE_END => Block::End,
        crate::BLOCK_TYPE_HEADER => Block::Header {
            header: read_header(stream)?,
        },
        crate::BLOCK_TYPE_OVERLAY => {
            // size of the overlay block in longwords
            let overlay_size = read_u32(stream)?
                .checked_add(1)
                .ok_or(Error::ValueOverflow)?;
            let mut data = vec![0u8; usize_from_u32(from_longword32(overlay_size)?)?];
            stream.read_exact(&mut data)?;
            Block::Overlay { data }
        }
        crate::BLOCK_TYPE_BREAK => Block::Break,
        crate::BLOCK_TYPE_DREL32 => {
            // Kickstart 2.0 has a bug reading BLOCK_TYPE_RELOC32SHORT (0x3fc),
            // it expects it to be BLOCK_TYPE_DREL32 (0x3f7)
            if config.map_reloc32short {
                Block::Reloc32Short {
                    relocs: read_relocs16(stream)?,
                }
            } else {
                Block::DRel32 {
                    relocs: read_relocs32(stream)?,
                }
            }
        }
        crate::BLOCK_TYPE_DREL16 => Block::DRel16 {
            relocs: read_relocs32(stream)?,
        },
        crate::BLOCK_TYPE_DREL8 => Block::DRel8 {
            relocs: read_relocs32(stream)?,
        },
        crate::BLOCK_TYPE_LIB => {
            // the lib size value is not used
            let byte_size = from_longword32(read_u32(stream)?)?;
            Block::Lib { byte_size }
        }
        crate::BLOCK_TYPE_INDEX => {
            let data = read_bytes(stream)?;
            Block::Index { data }
        }
        crate::BLOCK_TYPE_RELOC32SHORT => Block::Reloc32Short {
            relocs: read_relocs16(stream)?,
        },
        crate::BLOCK_TYPE_RELRELOC32 => Block::RelReloc32 {
            relocs: read_relocs32(stream)?,
        },
        crate::BLOCK_TYPE_ABSRELOC16 => Block::AbsReloc16 {
            relocs: read_relocs16(stream)?,
        },
        crate::BLOCK_ADVISORY_VALUE.. => {
            let data = read_bytes(stream).map_err(|e| match e {
                Error::SizeTooLarge(_) => Error::SizeTooLarge("invalid size for advisory block"),
                _ => e,
            })?;
            Block::Advisory {
                block_type: block_type & 0x1fff_ffff,
                data,
            }
        }
        _ => {
            return Err(Error::UnknownBlockType(block_type));
        }
    };
    Ok(Some(block))
}

fn read_mem_type(stream: &mut dyn Read, block_type: u32) -> Result<MemType> {
    match block_type & 0xc000_0000 {
        0x0000_0000 => Ok(MemType::Any),
        0x4000_0000 => Ok(MemType::Chip),
        0x8000_0000 => Ok(MemType::Fast),
        _ => Ok(MemType::Custom(read_u32(stream)?)),
    }
}

fn read_header(stream: &mut dyn Read) -> Result<Header> {
    // read library names, the last name has a zero length (empty string)
    let mut resident_libraries = vec![];
    loop {
        let libname = read_string(stream)?;
        if libname.is_empty() {
            break;
        }
        resident_libraries.push(libname);
    }
    let number_of_segments = read_u32(stream)?;
    let first_loadable = read_u32(stream)?;
    let last_loadable = read_u32(stream)?;
    if last_loadable < first_loadable {
        return Err(Error::InvalidValue(
            "header has last loadable value less than first loadable value",
            u64::from(first_loadable),
        ));
    }
    // read hunk sizes
    let mut mem_segments = vec![];
    for _ in 0..(last_loadable - first_loadable + 1) {
        let memtype_and_size = read_u32(stream)?;
        let byte_size = from_longword32(memtype_and_size & 0x1fff_ffff)?;
        let mem_type = match memtype_and_size & 0xc000_0000 {
            0x4000_0000 => MemType::Chip,
            0x8000_0000 => MemType::Fast,
            0xc000_0000 => {
                let flags = read_u32(stream)? & 0xbfff_ffff;
                MemType::Custom(flags)
            }
            _ => MemType::Any,
        };
        mem_segments.push(MemSegment {
            mem_type,
            byte_size,
        });
    }
    Ok(Header {
        resident_libraries,
        number_of_segments,
        first_loadable,
        last_loadable,
        mem_segments,
    })
}

fn read_relocs32(stream: &mut dyn Read) -> Result<Vec<RelocData>> {
    let mut relocs = vec![];
    loop {
        let offset_count = read_u32(stream)?;
        if offset_count == 0 {
            break;
        }
        let hunk_number = read_u32(stream)?;
        let mut offsets = vec![];
        for _ in 0..offset_count {
            let offset = read_u32(stream)?;
            offsets.push(offset);
        }
        relocs.push(RelocData {
            hunk_number,
            offsets,
        });
    }
    Ok(relocs)
}

fn read_relocs16(stream: &mut dyn Read) -> Result<Vec<RelocData>> {
    let mut relocs = vec![];
    let mut bytes_read = 0u32;
    loop {
        let offset_count = read_u16(stream)?;
        bytes_read += 2;
        if offset_count == 0 {
            break;
        }
        let hunk_number = u32::from(read_u16(stream)?);
        bytes_read += 2;
        let mut offsets = vec![];
        for _ in 0..offset_count {
            let offset = read_u16(stream)?;
            bytes_read += 2;
            offsets.push(u32::from(offset));
        }
        relocs.push(RelocData {
            hunk_number,
            offsets,
        });
    }
    // ensure that the next read is at the longword boundary
    if bytes_read & 3 != 0 {
        read_u16(stream)?;
    }
    Ok(relocs)
}

fn read_symbol_ref_offsets(stream: &mut dyn Read) -> Result<Vec<u32>> {
    let count = read_u32(stream)?;
    let mut refs = vec![];
    for _ in 0..count {
        refs.push(read_u32(stream)?);
    }
    Ok(refs)
}

fn read_u8(stream: &mut dyn Read) -> Result<u8> {
    let mut data = [0u8; 1];
    stream.read_exact(&mut data)?;
    Ok(data[0])
}

fn read_u16(stream: &mut dyn Read) -> Result<u16> {
    let mut data = [0u8; 2];
    stream.read_exact(&mut data)?;
    Ok(u16::from_be_bytes(data))
}

fn read_u32(stream: &mut dyn Read) -> Result<u32> {
    let mut data = [0u8; 4];
    stream.read_exact(&mut data)?;
    Ok(u32::from_be_bytes(data))
}

fn read_bytes(stream: &mut dyn Read) -> Result<Vec<u8>> {
    // length in longwords (4 bytes)
    let len = read_u32(stream)?;
    if len == 0 {
        return Ok(Vec::new());
    }
    let byte_len =
        from_longword32(len).map_err(|_| Error::SizeTooLarge("invalid size for byte data"))?;
    let mut s = vec![0u8; usize_from_u32(byte_len)?];
    stream.read_exact(&mut s)?;
    Ok(s)
}

fn read_string_with_len(stream: &mut dyn Read, byte_len: u32) -> Result<String> {
    if byte_len == 0 {
        return Ok(String::new());
    }
    let mut s = vec![0u8; usize_from_u32(byte_len)?];
    stream.read_exact(&mut s)?;
    // remove the null-terminator and any data after it
    for (i, b) in s.iter().enumerate() {
        if *b == 0 {
            s.truncate(i);
            break;
        }
    }
    Ok(crate::convert_latin1_to_string(&s))
}

fn read_string(stream: &mut dyn Read) -> Result<String> {
    // length in longwords (4 bytes)
    let len = read_u32(stream)?;
    let byte_len =
        from_longword32(len).map_err(|_| Error::SizeTooLarge("invalid size for a string"))?;
    read_string_with_len(stream, byte_len)
}
