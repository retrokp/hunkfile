use crate::{
    Block, BlockReader, BlockWriter, Config, Error, ExtSymbol, ExtSymbolValue, Header, Hunk,
    MemType, Result, convert_latin1_to_string, convert_str_to_latin1, from_longword,
    from_longword32, to_longword_rounded_up, to_longword64_strict, usize_from_u32,
};
extern crate alloc;
use alloc::collections::BTreeMap;
use std::io::{Read, Seek, Write};

/// Overlay node.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug, Default)]
pub struct OverlayNode {
    /// Overlay data for the overlay manager (overlay supervisor).
    pub overlay_data: Vec<u8>,
    /// Overlay header.
    pub header: Header,
    /// Overlay's hunks.
    pub hunks: Vec<Hunk>,
}

/// `UnitOrLib` is a wrapper for `Unit` or `Lib`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug)]
pub enum UnitOrLib {
    /// Unit.
    Unit(Unit),
    /// Static link library.
    Lib(Lib),
}

/// `Unit` is one object file.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug, Default)]
pub struct Unit {
    /// Name of the unit.
    pub name: String,
    /// A list of hunks.
    pub hunks: Vec<Hunk>,
}

/// Static link library.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug, Default)]
pub struct Lib {
    /// Program units.
    pub units: Vec<LibUnit>,
}

/// `LibUnit` is one program unit in `Lib`. Program units contain hunks.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug, Default)]
pub struct LibUnit {
    /// Name of the unit.
    pub name: String,
    /// A list of hunks.
    pub hunks: Vec<LibHunk>,
}

impl From<&LibUnit> for Unit {
    /// Converts `LibUnit` to `Unit`. Names are converted to `Name` blocks and
    /// definitions are merged to `Ext` blocks.
    fn from(value: &LibUnit) -> Self {
        let mut hunks = vec![];
        for hunk in &value.hunks {
            let mut blocks = hunk.blocks.clone();
            if !hunk.name.is_empty() {
                blocks.insert(
                    0,
                    Block::Name {
                        name: hunk.name.clone(),
                    },
                );
            }
            if !hunk.defs.is_empty() {
                merge_or_append_ext_block(&mut blocks, &hunk.defs);
            }
            hunks.push(Hunk { blocks });
        }
        Unit {
            name: value.name.clone(),
            hunks,
        }
    }
}

fn merge_or_append_ext_block(blocks: &mut Vec<Block>, defs: &[ExtSymbol]) {
    for block in blocks.iter_mut() {
        if let Block::Ext { symbols } = block {
            symbols.extend_from_slice(defs);
            return;
        }
    }
    blocks.push(Block::Ext {
        symbols: defs.to_vec(),
    });
}

impl TryFrom<&Unit> for LibUnit {
    type Error = Error;

    /// Converts `Unit` to `LibUnit`. The `Name` block is converted to a name field and
    /// `Ext` block symbols are copied to `defs` and `refs`.
    fn try_from(value: &Unit) -> core::result::Result<Self, Self::Error> {
        let mut new_hunks = vec![];
        for hunk in &value.hunks {
            let mut prog_blocks = vec![];
            let mut prog_name = String::new();
            let mut prog_refs = vec![];
            let mut prog_defs = vec![];
            for block in &hunk.blocks {
                match block {
                    Block::Name { name } => {
                        prog_name = name.clone();
                        continue;
                    }
                    Block::Code { .. }
                    | Block::Data { .. }
                    | Block::Bss { .. }
                    | Block::Reloc32 { .. }
                    | Block::Reloc16 { .. }
                    | Block::Reloc8 { .. }
                    | Block::Symbol { .. }
                    | Block::Debug { .. }
                    | Block::DRel32 { .. }
                    | Block::DRel16 { .. }
                    | Block::DRel8 { .. }
                    | Block::Reloc32Short { .. }
                    | Block::RelReloc32 { .. }
                    | Block::AbsReloc16 { .. }
                    | Block::Advisory { .. } => {}
                    Block::Ext { symbols } => {
                        let mut prog_symbols = vec![];
                        for symbol in symbols {
                            match &symbol.value {
                                ExtSymbolValue::Symb { .. }
                                | ExtSymbolValue::Def { .. }
                                | ExtSymbolValue::Abs { .. }
                                | ExtSymbolValue::Res { .. } => {
                                    prog_defs.push(symbol.clone());
                                }
                                ExtSymbolValue::Ref32 { .. }
                                | ExtSymbolValue::Common { .. }
                                | ExtSymbolValue::Ref16 { .. }
                                | ExtSymbolValue::Ref8 { .. }
                                | ExtSymbolValue::DRef32 { .. }
                                | ExtSymbolValue::DRef16 { .. }
                                | ExtSymbolValue::DRef8 { .. }
                                | ExtSymbolValue::RelRef32 { .. }
                                | ExtSymbolValue::RelCommon { .. }
                                | ExtSymbolValue::AbsRef16 { .. }
                                | ExtSymbolValue::AbsRef8 { .. } => {
                                    prog_refs.push(symbol.name.clone());
                                    prog_symbols.push(symbol.clone());
                                }
                            }
                        }
                        if !prog_symbols.is_empty() {
                            prog_blocks.push(Block::Ext {
                                symbols: prog_symbols,
                            });
                        }
                        continue;
                    }
                    Block::End
                    | Block::Header { .. }
                    | Block::Overlay { .. }
                    | Block::Break
                    | Block::Unit { .. }
                    | Block::Lib { .. }
                    | Block::Index { .. } => {
                        return Err(Error::UnexpectedBlock(block.raw_type_value()));
                    }
                }
                prog_blocks.push(block.clone());
            }
            new_hunks.push(LibHunk {
                name: prog_name,
                refs: prog_refs,
                defs: prog_defs,
                blocks: prog_blocks,
            });
        }
        Ok(LibUnit {
            name: value.name.clone(),
            hunks: new_hunks,
        })
    }
}

/// `LibHunk` is one hunk in `LibUnit`.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug, Default)]
pub struct LibHunk {
    /// Name of the hunk.
    pub name: String,
    /// References. These are names of the references in `blocks`.
    pub refs: Vec<String>,
    /// Definitions.
    pub defs: Vec<ExtSymbol>,
    /// Blocks.
    pub blocks: Vec<Block>,
}

/// `HunkFile` is an abstraction over hunks and blocks in a hunk file.
/// Amiga hunk files are either executables or object/library files.
///
/// Executables have a header and hunks containing code, data, relocation data
/// and metadata. Executables have optional overlays for runtime loading of
/// additional code and data. Most executables don't use overlays.
///
/// Object/library files may contain sevaral concatenated translation units or libraries.
///
/// # Examples
///
/// Using `HunkFile` for reading and writing:
///
/// ```no_run
/// let bufreader = std::io::BufReader::new(std::fs::File::open("test.lib")
///     .expect("can't open file"));
/// let hfile = hunkfile::HunkFile::read_from_stream(bufreader, hunkfile::Config::default())
///     .expect("can't read file");
/// let mut memory_buf = std::io::Cursor::new(vec![]);
/// hfile.write(&mut memory_buf, hunkfile::Config::default())
///     .expect("can't write");
/// ```
///
/// Writing a simple Amiga executable to a memory buffer:
///
/// ```
/// # use hunkfile::{Result, Block, Config, HunkFile, Hunk, MemType};
/// # fn example() -> Result<()> {
///let code_block = Block::Code { mem_type: MemType::Any, code: vec![ 0x4e, 0x75 ] }; // "RTS"
///let data_block = Block::Data {
///    mem_type: MemType::Any, data: vec![0x41, 0x4d, 0x49, 0x47, 0x41, 0x00],
///};
///let hunks = vec![ Hunk { blocks: vec![ code_block ] }, Hunk { blocks: vec![ data_block ] } ];
///let hfile = HunkFile::new_executable(hunks)?;
///let mut memory_buf = std::io::Cursor::new(vec![]);
///hfile.write(&mut memory_buf, Config::default())?;
/// # Ok(())
/// # }
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug)]
pub enum HunkFile {
    /// Executable. The root node (primary node) is made of `header` and `hunks`.
    /// `overlays` contains overlay nodes and it is empty if there's no overlays.
    Executable {
        /// Primary node header.
        header: Header,
        /// Primary node hunks.
        hunks: Vec<Hunk>,
        /// A list of overlay nodes, typically empty.
        overlays: Vec<OverlayNode>,
    },
    /// A list of object units and libraries.
    ObjectLib { unitlibs: Vec<UnitOrLib> },
}

impl HunkFile {
    /// Creates a new executable `HunkFile`.
    ///
    /// The header is created based on the hunks and their blocks. The memory types of the blocks
    /// are copied to the header and then memory types of the blocks are cleared
    /// (set to `MemType::Any`).
    ///
    /// The returned executable has no overlays.
    pub fn new_executable(mut hunks: Vec<Hunk>) -> Result<HunkFile> {
        let header = Header::new_from_hunks(&hunks)?;
        // clear mem_type in hunks
        for hunk in &mut hunks {
            for block in &mut hunk.blocks {
                match block {
                    Block::Code { mem_type, code: _ } => *mem_type = MemType::Any,
                    Block::Data { mem_type, data: _ } => *mem_type = MemType::Any,
                    Block::Bss {
                        mem_type,
                        length_in_bytes: _,
                    } => *mem_type = MemType::Any,
                    _ => {}
                }
            }
        }
        Ok(HunkFile::Executable {
            header,
            hunks,
            overlays: vec![],
        })
    }

    /// Creates a new `HunkFile` by reading it from `stream`. `stream` must implement `Read`.
    ///
    /// The overall structure of the file is validated. However, values in blocks are
    /// not validated.
    ///
    /// [`Config::map_reloc32short`] is automatically set to `true` for executables
    /// and `false` for object/library files.
    pub fn read_from_stream<R: Read>(stream: R, config: Config) -> Result<HunkFile> {
        let mut reader = BlockPeekable::new(BlockReader::new(stream, config)?);
        // ideally this should check that the 4 first bytes match HEADER, UNIT or LIB
        let block = match reader.next() {
            Some(Ok(val)) => val,
            Some(Err(e)) => {
                // make errors a bit more descriptive
                match e {
                    Error::IoError(_) => {
                        return Err(e);
                    }
                    // text files may look like hunk files which start with
                    // a too large advisory block, map its error to a better error
                    Error::SizeTooLarge(_) => {
                        return Err(Error::UnrecognizedHunkFormat);
                    }
                    // unknown block type means that the file doesn't start with HEADER, UNIT or LIB
                    Error::UnknownBlockType(_) => {
                        return Err(Error::UnrecognizedHunkFormat);
                    }
                    _ => {
                        return Err(e);
                    }
                }
            }
            None => {
                return Err(Error::UnrecognizedHunkFormat);
            }
        };
        match &block {
            Block::Header { header } => {
                let cfg = Config {
                    map_reloc32short: true,
                    fix_lib_index_refs: reader.get_mut().config().fix_lib_index_refs,
                };
                reader.get_mut().set_config(cfg);
                read_executable(reader, header.clone())
            }
            Block::Unit { .. } | Block::Lib { .. } => {
                let cfg = Config {
                    map_reloc32short: false,
                    fix_lib_index_refs: reader.get_mut().config().fix_lib_index_refs,
                };
                reader.get_mut().set_config(cfg);
                read_units_libs(reader, block)
            }
            _ => Err(Error::UnrecognizedHunkFormat),
        }
    }

    /// Writes this `HunkFile` to `stream`, which must implement `Write + Seek`.
    ///
    /// The writer checks that `End`, `Unit`, `Header`, `Overlay`, `Break`, `Lib` or `Index` blocks
    /// are not used, because they are automatically added. Otherwise, it doesn't validate
    /// the correct block order or values in blocks.
    pub fn write<W: Write + Seek>(&self, stream: W, config: Config) -> Result<()> {
        let writer = BlockWriter::new(stream, config)?;
        match self {
            HunkFile::Executable {
                header,
                hunks,
                overlays,
            } => write_executable(writer, header, hunks, overlays)?,
            HunkFile::ObjectLib { unitlibs: units } => write_objectlib(writer, units)?,
        };
        Ok(())
    }
}

fn read_executable<R: Read>(mut reader: BlockPeekable<R>, header: Header) -> Result<HunkFile> {
    let mut overlays = vec![];
    let mut hunks = vec![];
    let mut blocks = vec![];
    while let Some(b) = reader.next() {
        let block = match b {
            Ok(b) => b,
            Err(e) => {
                return Err(e);
            }
        };
        let block_type = block.raw_type_value();
        match &block {
            Block::Name { .. }
            | Block::Code { .. }
            | Block::Data { .. }
            | Block::Bss { .. }
            | Block::Reloc32 { .. }
            | Block::Symbol { .. }
            | Block::Debug { .. }
            | Block::DRel32 { .. }
            | Block::Reloc32Short { .. }
            | Block::RelReloc32 { .. }
            | Block::Advisory { .. } => {}
            Block::End => {
                hunks.push(Hunk {
                    blocks: blocks.clone(),
                });
                blocks.clear();
                continue;
            }
            Block::Overlay { data } => {
                // hunk without the End block: append blocks as an extra hunk
                if !blocks.is_empty() {
                    hunks.push(Hunk {
                        blocks: blocks.clone(),
                    });
                    blocks.clear();
                }
                overlays = read_overlays(reader, data.clone())?;
                break;
            }
            Block::Unit { .. }
            | Block::Reloc16 { .. }
            | Block::Reloc8 { .. }
            | Block::Ext { .. }
            | Block::Header { .. }
            | Block::Break
            | Block::DRel16 { .. }
            | Block::DRel8 { .. }
            | Block::Lib { .. }
            | Block::Index { .. }
            | Block::AbsReloc16 { .. } => {
                return Err(Error::UnexpectedBlock(block_type));
            }
        }
        blocks.push(block);
    }
    // hunk without the End block: append blocks as an extra hunk
    // note: code, data or bss hunks without End give errors on Amiga, but additional hunks
    // without End are not errors, so allow hunks without Ends
    if !blocks.is_empty() {
        hunks.push(Hunk { blocks });
    }
    Ok(HunkFile::Executable {
        header,
        hunks,
        overlays,
    })
}

fn read_overlays<R: Read>(
    mut reader: BlockPeekable<R>,
    mut overlay_data: Vec<u8>,
) -> Result<Vec<OverlayNode>> {
    let mut overlays = vec![];
    let mut hunks = vec![];
    let mut blocks = vec![];

    let mut header = match reader.next() {
        Some(Ok(Block::Header { header })) => header,
        Some(Ok(b)) => {
            return Err(Error::UnexpectedBlock(b.raw_type_value()));
        }
        Some(Err(e)) => {
            return Err(e);
        }
        None => {
            return Err(Error::UnexpectedEof("header not found for overlay"));
        }
    };

    loop {
        let block = match reader.next() {
            Some(Ok(b)) => b,
            Some(Err(e)) => {
                return Err(e);
            }
            None => {
                // some overlays don't end with Break (they just end),
                // so process end-of-stream the same way as Break
                Block::Break
            }
        };
        let block_type = block.raw_type_value();
        match &block {
            Block::Name { .. }
            | Block::Code { .. }
            | Block::Data { .. }
            | Block::Bss { .. }
            | Block::Reloc32 { .. }
            | Block::Symbol { .. }
            | Block::Debug { .. }
            | Block::DRel32 { .. }
            | Block::Reloc32Short { .. }
            | Block::RelReloc32 { .. }
            | Block::Advisory { .. } => {}
            Block::End => {
                hunks.push(Hunk {
                    blocks: blocks.clone(),
                });
                blocks.clear();
                continue;
            }
            Block::Break => {
                // hunk without the End block: append blocks as an extra hunk
                if !blocks.is_empty() {
                    hunks.push(Hunk {
                        blocks: blocks.clone(),
                    });
                    blocks.clear();
                }
                let node = OverlayNode {
                    overlay_data: overlay_data.clone(),
                    header: header.clone(),
                    hunks: hunks.clone(),
                };
                overlays.push(node);
                hunks.clear();
                // read next overlay and its header
                overlay_data = match reader.next() {
                    Some(Ok(Block::Overlay { data })) => data,
                    Some(Ok(b)) => {
                        return Err(Error::UnexpectedBlock(b.raw_type_value()));
                    }
                    Some(Err(e)) => {
                        return Err(e);
                    }
                    None => {
                        // end of stream ends reading overlays
                        return Ok(overlays);
                    }
                };
                header = match reader.next() {
                    Some(Ok(Block::Header { header })) => header,
                    Some(Ok(b)) => {
                        return Err(Error::UnexpectedBlock(b.raw_type_value()));
                    }
                    Some(Err(e)) => {
                        return Err(e);
                    }
                    None => {
                        return Err(Error::UnexpectedEof("header not found for overlay"));
                    }
                };
                continue;
            }
            Block::Unit { .. }
            | Block::Reloc16 { .. }
            | Block::Reloc8 { .. }
            | Block::Ext { .. }
            | Block::Header { .. }
            | Block::Overlay { .. }
            | Block::DRel16 { .. }
            | Block::DRel8 { .. }
            | Block::Lib { .. }
            | Block::Index { .. }
            | Block::AbsReloc16 { .. } => {
                return Err(Error::UnexpectedBlock(block_type));
            }
        }
        blocks.push(block);
    }
}

fn read_units_libs<R: Read>(mut reader: BlockPeekable<R>, first_block: Block) -> Result<HunkFile> {
    let mut units = vec![];
    let mut current = Some(Ok(first_block));
    while let Some(cur) = current {
        match cur {
            Ok(Block::Unit { unit_name }) => {
                units.push(UnitOrLib::Unit(read_unit(&mut reader, unit_name)?));
            }
            Ok(Block::Lib { byte_size }) => {
                units.push(UnitOrLib::Lib(read_lib(&mut reader, byte_size)?));
            }
            Ok(b) => {
                return Err(Error::UnexpectedBlock(b.raw_type_value()));
            }
            Err(e) => {
                return Err(e);
            }
        }
        current = reader.next();
    }
    Ok(HunkFile::ObjectLib { unitlibs: units })
}

fn read_unit<R: Read>(reader: &mut BlockPeekable<R>, unit_name: String) -> Result<Unit> {
    let mut hunks = vec![];
    let mut blocks = vec![];
    loop {
        let block = match reader.next() {
            Some(Ok(b)) => b,
            Some(Err(e)) => {
                return Err(e);
            }
            None => {
                return Err(Error::UnexpectedEof("the end block not found for unit"));
            }
        };
        let block_type = block.raw_type_value();
        match &block {
            Block::Name { .. }
            | Block::Code { .. }
            | Block::Data { .. }
            | Block::Bss { .. }
            | Block::Reloc32 { .. }
            | Block::Reloc16 { .. }
            | Block::Reloc8 { .. }
            | Block::Ext { .. }
            | Block::Symbol { .. }
            | Block::Debug { .. }
            | Block::DRel32 { .. }
            | Block::DRel16 { .. }
            | Block::DRel8 { .. }
            | Block::Reloc32Short { .. }
            | Block::RelReloc32 { .. }
            | Block::AbsReloc16 { .. }
            | Block::Advisory { .. } => {}
            Block::End => {
                hunks.push(Hunk {
                    blocks: blocks.clone(),
                });
                blocks.clear();
                let peeked = reader.peek();
                if peeked.is_none()
                    || matches!(peeked, Some(Ok(Block::Unit { unit_name: _ })))
                    || matches!(peeked, Some(Ok(Block::Lib { byte_size: _ })))
                {
                    return Ok(Unit {
                        name: unit_name,
                        hunks,
                    });
                }
                continue;
            }
            Block::Unit { .. }
            | Block::Header { .. }
            | Block::Overlay { .. }
            | Block::Break
            | Block::Lib { .. }
            | Block::Index { .. } => {
                return Err(Error::UnexpectedBlock(block_type));
            }
        }
        blocks.push(block);
    }
}

fn read_lib<R: Read>(reader: &mut BlockPeekable<R>, byte_size: u32) -> Result<Lib> {
    let mut lib_data = vec![0u8; usize_from_u32(byte_size)?];
    reader.read_exact(&mut lib_data)?;
    let index_data = match reader.next() {
        Some(Ok(Block::Index { data })) => data,
        Some(Ok(b)) => return Err(Error::UnexpectedBlock(b.raw_type_value())),
        Some(Err(e)) => {
            return Err(e);
        }
        None => return Err(Error::UnexpectedEof("index not found for lib")),
    };
    let units = parse_lib_and_index_data(&lib_data, &index_data, reader.reader.config())?;
    Ok(Lib { units })
}

/// Parses index data, which should begin with the size of the string block.
fn parse_lib_and_index_data(
    lib_data: &[u8],
    index_data: &[u8],
    config: &Config,
) -> Result<Vec<LibUnit>> {
    // get string table
    let mut pos: usize = 0;
    let slen = usize::from(get_u16(index_data, &mut pos)?);
    if slen + 2 > index_data.len() {
        return Err(Error::InvalidValue(
            "index data is too short",
            u64::try_from(index_data.len()).unwrap_or(0),
        ));
    }
    let string_table = &index_data[2..(2 + slen)];
    pos += slen;

    // get translation units (program units)
    let mut units = vec![];
    // the index data may not be a multiple of 4 - in that case it has been padded with 2 zero bytes
    // so check if pos+2<len (and not pos<len)
    while pos + 2 < index_data.len() {
        let unit_name = get_string(string_table, get_u16(index_data, &mut pos)?, false)?;
        let offset_in_lib = from_longword(usize::from(get_u16(index_data, &mut pos)?))?;
        let hunk_count = get_u16(index_data, &mut pos)?;
        if offset_in_lib > lib_data.len() {
            return Err(Error::InvalidValue(
                "invalid hunk offset",
                u64::try_from(offset_in_lib).unwrap_or(0),
            ));
        }
        let mut lib_reader = BlockReader::new(&lib_data[offset_in_lib..], config.clone())?;
        let lib_hunks = read_lib_hunks(&mut lib_reader, hunk_count)?;

        let mut hunks = vec![];
        for hunk_index in 0..usize::from(hunk_count) {
            let hunk_name = get_string(string_table, get_u16(index_data, &mut pos)?, false)?;
            // code/data block size - not stored
            let _hunk_size = from_longword32(u32::from(get_u16(index_data, &mut pos)?))?;
            // mem type and hunk type are not stored anywhere, the writer derives them from blocks
            let _memtype_hunktype = get_u16(index_data, &mut pos)?;
            let ref_count = get_u16(index_data, &mut pos)?;
            let mut refs = vec![];
            for _ in 0..ref_count {
                let ref_name = get_string(
                    string_table,
                    get_u16(index_data, &mut pos)?,
                    config.fix_lib_index_refs,
                )?;
                refs.push(ref_name);
            }
            let mut defs = vec![];
            let def_count = get_u16(index_data, &mut pos)?;
            for _ in 0..def_count {
                let def_name = get_string(string_table, get_u16(index_data, &mut pos)?, false)?;
                let def_value = u32::from(get_u16(index_data, &mut pos)?);
                let def_value_h1 = get_u8(index_data, &mut pos)?;
                let def_flags = get_u8(index_data, &mut pos)?;
                let sym_type = def_flags & 0b0011_1111;
                let value = match sym_type {
                    0 => ExtSymbolValue::Symb { value: def_value },
                    1 => ExtSymbolValue::Def { value: def_value },
                    2 => {
                        let sign_bits = if def_flags & 0b0100_0000 != 0 {
                            0xff00_0000
                        } else {
                            0
                        };
                        ExtSymbolValue::Abs {
                            value: def_value | (u32::from(def_value_h1) << 16) | sign_bits,
                        }
                    }
                    3 => ExtSymbolValue::Res { value: def_value },
                    _ => {
                        return Err(Error::UnknownExtType(sym_type));
                    }
                };
                defs.push(ExtSymbol {
                    name: def_name,
                    value,
                });
            }
            // get code/data etc blocks from lib
            let Some(hunk) = lib_hunks.get(hunk_index) else {
                return Err(Error::InvalidValue(
                    "library hunk not found",
                    u64::try_from(hunk_index).unwrap_or(0),
                ));
            };
            // prepend with name
            hunks.push(LibHunk {
                name: hunk_name,
                refs,
                defs,
                blocks: hunk.blocks.clone(),
            });
        }
        units.push(LibUnit {
            name: unit_name,
            hunks,
        });
    }
    Ok(units)
}

fn read_lib_hunks<R: Read>(reader: &mut BlockReader<R>, hunk_count: u16) -> Result<Vec<Hunk>> {
    let mut hunks = vec![];
    for _ in 0..hunk_count {
        let mut blocks = vec![];
        loop {
            let b = reader.next();
            let block = match b {
                Some(Ok(b)) => b,
                Some(Err(e)) => {
                    return Err(e);
                }
                None => {
                    return Err(Error::UnexpectedEof("the end block not found for lib"));
                }
            };
            let id = block.raw_type_value();
            match &block {
                Block::Name { .. }
                | Block::Code { .. }
                | Block::Data { .. }
                | Block::Bss { .. }
                | Block::Reloc32 { .. }
                | Block::Reloc16 { .. }
                | Block::Reloc8 { .. }
                | Block::Ext { .. }
                | Block::Symbol { .. }
                | Block::Debug { .. }
                | Block::DRel32 { .. }
                | Block::DRel16 { .. }
                | Block::DRel8 { .. }
                | Block::Reloc32Short { .. }
                | Block::RelReloc32 { .. }
                | Block::AbsReloc16 { .. }
                | Block::Advisory { .. } => {}
                Block::End => {
                    break;
                }
                Block::Unit { .. }
                | Block::Header { .. }
                | Block::Overlay { .. }
                | Block::Break
                | Block::Lib { .. }
                | Block::Index { .. } => return Err(Error::UnexpectedBlock(id)),
            }
            blocks.push(block);
        }
        hunks.push(Hunk { blocks });
    }
    Ok(hunks)
}

/// Get a string from the string table.
fn get_string(string_table: &[u8], offset: u16, fix_nuls: bool) -> Result<String> {
    let mut offset = usize::from(offset);
    if offset >= string_table.len() {
        return Err(Error::InvalidValue(
            "invalid string table offset",
            u64::try_from(offset).unwrap_or(0),
        ));
    }
    // there's something dodgy in some .lib files: they have ref string offsets pointing
    // to nul-terminators (sas/c 6.50 seems to write those .lib files, see
    // testfiles/hellofunc.lib / __XCOVF)
    // to fix it, if the offset is not the first empty string (offset 0) and it is pointing to
    // a nul-terminator, then move it by one to get the string
    if fix_nuls && offset > 0 && string_table[offset] == 0 {
        offset += 1;
    }
    let mut end_offset = offset;
    // this allows last string to not be nul-terminated
    while end_offset < string_table.len() && string_table[end_offset] != 0 {
        end_offset += 1;
    }
    let s = convert_latin1_to_string(&string_table[offset..end_offset]);
    Ok(s)
}

fn get_u8(buffer: &[u8], pos: &mut usize) -> Result<u8> {
    if *pos + 1 > buffer.len() {
        return Err(Error::InvalidValue(
            "index data is too short",
            u64::try_from(buffer.len()).unwrap_or(0),
        ));
    }
    let val = buffer[*pos];
    *pos += 1;
    Ok(val)
}

fn get_u16(buffer: &[u8], pos: &mut usize) -> Result<u16> {
    if *pos + 2 > buffer.len() {
        return Err(Error::InvalidValue(
            "index data is too short",
            u64::try_from(buffer.len()).unwrap_or(0),
        ));
    }
    let val = (u16::from(buffer[*pos]) << 8) | u16::from(buffer[*pos + 1]);
    *pos += 2;
    Ok(val)
}

fn write_executable<W: Write + Seek>(
    mut writer: BlockWriter<W>,
    header: &Header,
    hunks: &[Hunk],
    overlays: &[OverlayNode],
) -> Result<()> {
    writer.write_block(&Block::Header {
        header: header.clone(),
    })?;
    write_hunks(&mut writer, hunks)?;

    // overlays
    for overlay in overlays {
        writer.write_block(&Block::Overlay {
            data: overlay.overlay_data.clone(),
        })?;
        writer.write_block(&Block::Header {
            header: overlay.header.clone(),
        })?;
        write_hunks(&mut writer, &overlay.hunks)?;
        writer.write_block(&Block::Break)?;
    }
    Ok(())
}

fn write_objectlib<W: Write + Seek>(mut writer: BlockWriter<W>, units: &[UnitOrLib]) -> Result<()> {
    for unit in units {
        match unit {
            UnitOrLib::Unit(unit) => write_unit(&mut writer, unit)?,
            UnitOrLib::Lib(lib) => write_lib(&mut writer, lib)?,
        }
    }
    Ok(())
}

fn write_unit<W: Write + Seek>(writer: &mut BlockWriter<W>, unit: &Unit) -> Result<()> {
    writer.write_block(&Block::Unit {
        unit_name: unit.name.clone(),
    })?;
    write_hunks(writer, &unit.hunks)?;
    Ok(())
}

/// Used to store hunk info when writing libraries.
struct HunkLibData {
    offset: u16,
    hunk_size: u16,
    hunk_type: u16,
}

fn write_lib<W: Write + Seek>(writer: &mut BlockWriter<W>, lib: &Lib) -> Result<()> {
    let mut hunk_lib_data = vec![];

    // Write lib with zero size: its size is updated when BlockWriter writes the index.
    // Store hunk offsets, sizes and types for index.
    writer.write_block(&Block::Lib { byte_size: 0 })?;
    let lib_start_pos = writer.get_mut().stream_position()?;
    for unit in &lib.units {
        for hunk in &unit.hunks {
            // hunk offset, size and type are stored in `hunk_lib_data` for the Index block
            let hunk_pos = writer.get_mut().stream_position()?;
            let hunk_offset = u16::try_from(to_longword64_strict(hunk_pos - lib_start_pos)?)
                .map_err(|_| Error::SizeTooLarge("hunk offset is beyond 65535 longwords"))?;
            let Some(first_block) = hunk.blocks.first() else {
                return Err(Error::InvalidValue("no blocks in a hunk", 0));
            };
            // TODO: are hunk_size and hunk_type correct? should they be taken from some other
            // block in the hunk if the first block isn't code, data or bss?
            let Ok(hunk_size) = u16::try_from(to_longword_rounded_up(first_block.byte_size()?))
            else {
                return Err(Error::SizeTooLarge(
                    "hunk size is larger than 65535 longwords",
                ));
            };
            let mt = first_block.mem_type().unwrap_or(MemType::Any);
            if let MemType::Custom(cval) = mt {
                return Err(Error::InvalidValue(
                    "custom memory types are not supported",
                    u64::from(cval),
                ));
            }
            let Ok(mem_type) = u16::try_from(mt.raw_value() >> 16) else {
                return Err(Error::ValueOverflow);
            };
            let Ok(hunk_type) = u16::try_from(first_block.raw_type_value()) else {
                return Err(Error::UnknownBlockType(first_block.raw_type_value()));
            };
            hunk_lib_data.push(HunkLibData {
                offset: hunk_offset,
                hunk_size,
                hunk_type: mem_type | hunk_type,
            });
            // write hunk blocks
            for block in &hunk.blocks {
                check_block_type(block)?;
                writer.write_block(block)?;
            }
            writer.write_block(&Block::End)?;
        }
    }

    // collect strings
    let mut index_strings = BTreeMap::new();
    for unit in &lib.units {
        index_strings.insert(unit.name.clone(), 0u16);
        for hunk in &unit.hunks {
            index_strings.insert(hunk.name.clone(), 0u16);
            for rf in &hunk.refs {
                index_strings.insert(rf.clone(), 0u16);
            }
            for df in &hunk.defs {
                index_strings.insert(df.name.clone(), 0u16);
            }
        }
    }
    // empty string is always the first one in the string table
    index_strings.insert(String::new(), 0);

    // write string table and update string offsets
    let mut string_table = vec![];
    string_table.extend_from_slice(&[0]); // the first string is always an empty string
    for (s, offset) in &mut index_strings {
        if s.is_empty() {
            continue;
        }
        // update string offset
        *offset = match u16::try_from(string_table.len()) {
            Ok(o) => o,
            Err(_) => {
                return Err(Error::SizeTooLarge("string table full (max 65535 bytes)"));
            }
        };
        let mut cstr = convert_str_to_latin1(s)?;
        cstr.push(0); // nul-terminated
        string_table.extend_from_slice(&cstr);
    }
    // make string table even
    if string_table.len() & 1 == 1 {
        string_table.push(0);
    }

    // write string table
    let mut index_data = std::io::Cursor::new(vec![0u8; 20]);
    write_u16(
        &mut index_data,
        u16::try_from(string_table.len())
            .map_err(|_| Error::SizeTooLarge("string table full (max 65535 bytes)"))?,
    )?;
    index_data.write_all(&string_table)?;

    // write index data with units, hunks and refs/defs
    for unit in &lib.units {
        write_u16(
            &mut index_data,
            get_string_offset(&index_strings, &unit.name)?,
        )?;
        // first hunk offset in lib
        write_u16(&mut index_data, hunk_lib_data[0].offset)?;
        // hunk count
        write_u16(
            &mut index_data,
            u16::try_from(unit.hunks.len())
                .map_err(|_| Error::SizeTooLarge("more than 65535 hunks"))?,
        )?;
        for hunk in &unit.hunks {
            // get hunk data stored when the Lib block was written
            let hunk_lib_data = hunk_lib_data.remove(0);
            // hunk name
            write_u16(
                &mut index_data,
                get_string_offset(&index_strings, &hunk.name)?,
            )?;
            // hunk size
            write_u16(&mut index_data, hunk_lib_data.hunk_size)?;
            // hunk type and memory type
            write_u16(&mut index_data, hunk_lib_data.hunk_type)?;
            // references
            write_u16(
                &mut index_data,
                u16::try_from(hunk.refs.len())
                    .map_err(|_| Error::SizeTooLarge("more than 65535 references"))?,
            )?;
            for rf in &hunk.refs {
                write_u16(&mut index_data, get_string_offset(&index_strings, rf)?)?;
            }
            // definitions
            write_u16(
                &mut index_data,
                u16::try_from(hunk.defs.len())
                    .map_err(|_| Error::SizeTooLarge("more than 65535 definitions"))?,
            )?;
            for df in &hunk.defs {
                write_u16(
                    &mut index_data,
                    get_string_offset(&index_strings, &df.name)?,
                )?;
                match df.value {
                    ExtSymbolValue::Symb { value }
                    | ExtSymbolValue::Def { value }
                    | ExtSymbolValue::Res { value } => {
                        write_u16(
                            &mut index_data,
                            u16::try_from(value).map_err(|_| {
                                Error::InvalidValue("symbol value is too large", u64::from(value))
                            })?,
                        )?;
                        write_u16(&mut index_data, u16::from(df.value.to_raw_value()))?;
                    }
                    ExtSymbolValue::Abs { value } => {
                        let signed_value = value.cast_signed();
                        #[allow(clippy::manual_range_contains)]
                        if signed_value < -0xffffff || signed_value > 0xffffff {
                            return Err(Error::InvalidValue(
                                "symbol value is too large",
                                u64::from(value),
                            ));
                        }
                        let sign = if signed_value < 0 { 0b0100_0000 } else { 0 };
                        write_u16(&mut index_data, (value & 0xffff) as u16)?; // lowest value bytes
                        let valtype = ((value & 0xff0000) >> 8) as u16 // highest value byte
                            | sign  // value sign bit
                            | 2; // Abs type
                        write_u16(&mut index_data, valtype)?;
                    }
                    _ => {
                        return Err(Error::InvalidValue(
                            "library definitions contains a reference",
                            u64::from(df.value.to_raw_value()),
                        ));
                    }
                }
            }
        }
    }
    debug_assert!(hunk_lib_data.is_empty());

    writer.write_block(&Block::Index {
        data: index_data.into_inner(),
    })?;
    Ok(())
}

fn check_block_type(block: &Block) -> Result<()> {
    match block {
        Block::Name { .. }
        | Block::Code { .. }
        | Block::Data { .. }
        | Block::Bss { .. }
        | Block::Reloc32 { .. }
        | Block::Reloc16 { .. }
        | Block::Reloc8 { .. }
        | Block::Ext { .. }
        | Block::Symbol { .. }
        | Block::Debug { .. }
        | Block::DRel32 { .. }
        | Block::DRel16 { .. }
        | Block::DRel8 { .. }
        | Block::Reloc32Short { .. }
        | Block::RelReloc32 { .. }
        | Block::AbsReloc16 { .. }
        | Block::Advisory { .. } => Ok(()),
        Block::End
        | Block::Unit { .. }
        | Block::Header { .. }
        | Block::Overlay { .. }
        | Block::Break
        | Block::Lib { .. }
        | Block::Index { .. } => Err(Error::UnexpectedBlock(block.raw_type_value())),
    }
}

fn write_u16<W: Write>(w: &mut W, value: u16) -> Result<()> {
    w.write_all(&value.to_be_bytes())?;
    Ok(())
}

/// Get a string byte offset in the string table.
fn get_string_offset(string_table: &BTreeMap<String, u16>, s: &str) -> Result<u16> {
    string_table.get(s).copied().ok_or(Error::InvalidString)
}

fn write_hunks<W: Write + Seek>(writer: &mut BlockWriter<W>, hunks: &[Hunk]) -> Result<()> {
    for hunk in hunks {
        for block in &hunk.blocks {
            check_block_type(block)?;
            writer.write_block(block)?;
        }
        writer.write_block(&Block::End)?;
    }
    Ok(())
}

/// `BlockPeekable` is like `BlockReader`, but it can also peek to the next block like
/// `std::io::Peekable` and has `read_exact()`.
struct BlockPeekable<R: Read> {
    reader: BlockReader<R>,
    peeked: Option<Result<Block>>,
}

impl<R: Read> BlockPeekable<R> {
    pub fn new(reader: BlockReader<R>) -> Self {
        Self {
            reader,
            peeked: None,
        }
    }

    pub fn peek(&mut self) -> Option<&Result<Block>> {
        if self.peeked.is_none() {
            self.peeked = self.reader.next();
        }
        self.peeked.as_ref()
    }

    pub fn read_exact(&mut self, buf: &mut [u8]) -> Result<()> {
        Ok(self.reader.get_mut().read_exact(buf)?)
    }

    pub fn get_mut(&mut self) -> &mut BlockReader<R> {
        &mut self.reader
    }
}

impl<R: Read> Iterator for BlockPeekable<R> {
    type Item = Result<Block>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.peeked.is_some() {
            self.peeked.take()
        } else {
            self.reader.next()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_u8() {
        let mut pos = 0;
        assert!(get_u8(&[], &mut pos).is_err());
        assert_eq!(pos, 0);
        pos = 0;
        assert!(matches!(get_u8(&[9], &mut pos), Ok(9)));
        assert_eq!(pos, 1);
        pos = 1;
        assert!(get_u8(&[9], &mut pos).is_err());
        assert_eq!(pos, 1);
    }

    #[test]
    fn test_get_u16() {
        let mut pos = 0;
        assert!(get_u16(&[], &mut pos).is_err());
        assert_eq!(pos, 0);
        pos = 0;
        assert!(get_u16(&[1], &mut pos).is_err());
        assert_eq!(pos, 0);
        pos = 0;
        assert!(matches!(get_u16(&[1, 2], &mut pos), Ok(258)));
        assert_eq!(pos, 2);
        pos = 2;
        assert!(get_u16(&[1, 2], &mut pos).is_err());
        assert_eq!(pos, 2);
    }

    #[test]
    fn test_get_string() {
        let string_table = &[0, b'A', 0, b'B', b'b', 0];
        assert_eq!(
            get_string(string_table, 0, false).unwrap_or("fail".to_string()),
            ""
        );
        assert_eq!(
            get_string(string_table, 1, false).unwrap_or("fail".to_string()),
            "A"
        );
        assert_eq!(
            get_string(string_table, 2, false).unwrap_or("fail".to_string()),
            ""
        );
        // this tests the dodgy string offset
        assert_eq!(
            get_string(string_table, 2, true).unwrap_or("fail".to_string()),
            "Bb"
        );
        assert_eq!(
            get_string(string_table, 3, false).unwrap_or("fail".to_string()),
            "Bb"
        );
        assert_eq!(
            get_string(string_table, 4, false).unwrap_or("fail".to_string()),
            "b"
        );
        assert_eq!(
            get_string(string_table, 5, false).unwrap_or("fail".to_string()),
            ""
        );
        assert!(get_string(string_table, 6, false).is_err());
    }

    #[test]
    fn test_libunit_from_unit() {
        let unit = Unit {
            name: "testunit".to_string(),
            hunks: vec![
                Hunk {
                    blocks: vec![
                        Block::Name {
                            name: "seg1".to_string(),
                        },
                        Block::Ext {
                            symbols: vec![
                                ExtSymbol {
                                    name: "df".to_string(),
                                    value: ExtSymbolValue::Def { value: 12 },
                                },
                                ExtSymbol {
                                    name: "rf".to_string(),
                                    value: ExtSymbolValue::Ref32 { offsets: vec![0] },
                                },
                            ],
                        },
                        Block::Code {
                            mem_type: MemType::Any,
                            code: vec![0x4e, 0x75],
                        },
                    ],
                },
                Hunk {
                    blocks: vec![
                        Block::Name {
                            name: "seg2".to_string(),
                        },
                        Block::Data {
                            mem_type: MemType::Chip,
                            data: vec![1, 2, 3, 4],
                        },
                    ],
                },
            ],
        };
        let prog_unit = LibUnit::try_from(&unit).expect("fail");
        assert_eq!(prog_unit.name, "testunit".to_string());
        assert_eq!(
            prog_unit.hunks,
            vec![
                LibHunk {
                    name: "seg1".to_string(),
                    refs: vec!["rf".to_string()],
                    defs: vec![ExtSymbol {
                        name: "df".to_string(),
                        value: ExtSymbolValue::Def { value: 12 }
                    },],
                    blocks: vec![
                        Block::Ext {
                            symbols: vec![ExtSymbol {
                                name: "rf".to_string(),
                                value: ExtSymbolValue::Ref32 { offsets: vec![0] }
                            },]
                        },
                        Block::Code {
                            mem_type: MemType::Any,
                            code: vec![0x4e, 0x75]
                        },
                    ],
                },
                LibHunk {
                    name: "seg2".to_string(),
                    refs: vec![],
                    defs: vec![],
                    blocks: vec![Block::Data {
                        mem_type: MemType::Chip,
                        data: vec![1, 2, 3, 4]
                    },],
                },
            ]
        );
    }
}
