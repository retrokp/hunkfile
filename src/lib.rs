//! This crate has few ways to read and write Amiga Hunk file format. The Hunk file format
//! is used by Amiga executables (load files), object files (.o), static libraries (.lib)
//! and shared libraries (.library or .device).
//!
//!  - [`BlockReader`]: Low-level reader returning blocks as they are in the stream.
//!  - [`BlockWriter`]: Low-level writer which writes blocks directly to a stream.
//!  - [`HunkFile`]: High-level model for Amiga executables and object/library files with
//!    methods to read from a stream and to write to a stream.
//!
//! Strings in hunk files are encoded in ISO-8859. The readers in this crate convert ISO-8859 to
//! Rust UTF-8 strings. The writers try to convert UTF-8 to ISO-8859 and return an error
//! if it fails.
//!
//! Terminology: This crate uses these terms:
//!
//!  - Hunk: a group of blocks. For instance, a single hunk can contain a code block,
//!    relocation block and a symbol block.
//!  - Block: a block of code, data, bss, relocation information, symbol information or
//!    other metadata. Each block has a type (999-1022 / 0x3e7-0x3fe) and data.
//!

mod hunkfile;
mod reader;
mod writer;

pub use hunkfile::{HunkFile, Lib, LibHunk, LibUnit, OverlayNode, Unit, UnitOrLib};
pub use reader::BlockReader;
pub use writer::BlockWriter;

const BLOCK_TYPE_UNIT: u32 = 0x3e7; // 999
const BLOCK_TYPE_NAME: u32 = 0x3e8; // 1000
const BLOCK_TYPE_CODE: u32 = 0x3e9; // 1001
const BLOCK_TYPE_DATA: u32 = 0x3ea; // 1002
const BLOCK_TYPE_BSS: u32 = 0x3eb; // 1003
const BLOCK_TYPE_RELOC32: u32 = 0x3ec; // 1004
const BLOCK_TYPE_RELOC16: u32 = 0x3ed; // 1005
const BLOCK_TYPE_RELOC8: u32 = 0x3ee; // 1006
const BLOCK_TYPE_EXT: u32 = 0x3ef; // 1007
const BLOCK_TYPE_SYMBOL: u32 = 0x3f0; // 1008
const BLOCK_TYPE_DEBUG: u32 = 0x3f1; // 1009
const BLOCK_TYPE_END: u32 = 0x3f2; // 1010
const BLOCK_TYPE_HEADER: u32 = 0x3f3; // 1011
const BLOCK_TYPE_OVERLAY: u32 = 0x3f5; // 1013
const BLOCK_TYPE_BREAK: u32 = 0x3f6; // 1014
const BLOCK_TYPE_DREL32: u32 = 0x3f7; // 1015
const BLOCK_TYPE_DREL16: u32 = 0x3f8; // 1016
const BLOCK_TYPE_DREL8: u32 = 0x3f9; // 1017
const BLOCK_TYPE_LIB: u32 = 0x3fa; // 1018
const BLOCK_TYPE_INDEX: u32 = 0x3fb; // 1019
const BLOCK_TYPE_RELOC32SHORT: u32 = 0x3fc; // 1020
const BLOCK_TYPE_RELRELOC32: u32 = 0x3fd; // 1021: new for V39 (KS3.0)
const BLOCK_TYPE_ABSRELOC16: u32 = 0x3fe; // 1022: new for V39 (KS3.0)

const BLOCK_ADVISORY_VALUE: u32 = 0x2000_0000; // bit 29

/// Reading and writing config.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug)]
pub struct Config {
    /// Converts `Block::DRel32` (0x3f7 / 1015) to `Block::Reloc32Short` (0x3fc / 1020)
    /// during reading and converts `Block::Reloc32Short` (0x3fc / 1020) to
    /// `Block::DRel32` (0x3f7 / 1015) during writing.
    ///
    /// Kickstart 2.x (V36-V38) has a bug reading `Reloc32Short` in executables.
    /// It doesn't understand it, but it reads `DRel32` as `Reloc32Short`.
    /// Kickstart 3.x (V39-) can read `Reloc32Short` correctly and also reads `DRel32` to mean
    /// `Reloc32Short`. As a result, many executable hunk files use `DRel32` to mean
    /// the same as `Reloc32Short`.
    ///
    /// This option is `true` by default, because so many executable hunk files use `DRel32` to mean
    /// `Reloc32Short`. This option should be set to `false` for object files and libraries.
    pub map_reloc32short: bool,

    /// Fixes reading library file index references pointing to nul-terminators by using
    /// the string after the nul-terminator. This flag doesn't affect writing.
    ///
    /// Some tools, such as SAS/C, create library index blocks (`Block::Index`) where strings are
    /// pointing to wrong locations in string tables. It's possible to read such files with
    /// this flag set to `true`.
    ///
    /// This flag is `true` by default.
    pub fix_lib_index_refs: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            map_reloc32short: true,
            fix_lib_index_refs: true,
        }
    }
}

/// Memory type: Any, Chip, Fast or Custom.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Debug, Default)]
pub enum MemType {
    /// Any memory type, prefers fast.
    #[default]
    Any,
    /// Chip memory only.
    Chip,
    /// Fast memory only.
    Fast,
    /// Custom memory type value. The lowest 24 bits are passed to `AllocMem()`. The top most
    /// 8 bits are reserved for future. This variant is only for Kickstart 2.0 (V36) and later.
    Custom(u32),
}

impl MemType {
    /// Returns the raw value used in a hunk file
    /// (0x0000_0000, 0x4000_0000, 0x8000_0000, 0xc000_0000).
    fn raw_value(&self) -> usize {
        match self {
            MemType::Any => 0x0000_0000,
            MemType::Chip => 0x4000_0000,
            MemType::Fast => 0x8000_0000,
            MemType::Custom(_) => 0xc000_0000,
        }
    }
}

/// Memory segment to allocate when an executable or overlay is loaded.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug, Default)]
pub struct MemSegment {
    /// Memory segment type.
    pub mem_type: MemType,
    /// Memory allocation size in bytes. Some executables use a larger size than necessary to
    /// allocate extra memory, but the same can be achieved with BSS blocks.
    ///
    /// This value should be at least the size of code, data and BSS blocks in this segment.
    ///
    /// The writer rounds up the byte size to a multiple of 4.
    pub byte_size: u32,
}

/// Header for an executable or overlay.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug, Default)]
pub struct Header {
    /// A list of resident library names. Some rare old files may have these.
    /// This field must be empty for Kickstart 2.0 or later, which don't support this feature.
    pub resident_libraries: Vec<String>,
    /// Maximum number of segments (in primary and overlay nodes).
    pub number_of_segments: u32,
    /// Number of the first segment to load. This should be 0 except for non-root overlay nodes.
    pub first_loadable: u32,
    /// Number of the last segment to load (inclusive). For non-overlaid files, this is
    /// `number_of_segments` - 1.
    pub last_loadable: u32,
    /// Memory segments to allocate. The length should be `last_loadable` - `first_loadable` + 1.
    pub mem_segments: Vec<MemSegment>,
}

impl Header {
    /// Creates a new primary executable header for the given hunks.
    /// The segment sizes are calculated from the hunk code, data and BSS sizes and
    /// they use the memory type indicated in the blocks. If code, data and BSS have different
    /// memory types inside one hunk, then an error is returned.
    pub fn new_from_hunks(hunks: &[Hunk]) -> Result<Header> {
        let mut mem_segments = vec![];
        for hunk in hunks {
            let mut mem_type = None;
            let mut byte_size = 0u32;
            for block in &hunk.blocks {
                let block_mem_type = match block {
                    Block::Code { mem_type, code: _ } => *mem_type,
                    Block::Data { mem_type, data: _ } => *mem_type,
                    Block::Bss {
                        mem_type,
                        length_in_bytes: _,
                    } => *mem_type,
                    _ => {
                        continue;
                    }
                };
                if let Some(mt) = mem_type {
                    if block_mem_type != mt {
                        return Err(Error::InvalidValue(
                            "memory types differ",
                            u64::try_from(mt.raw_value()).unwrap_or(0),
                        ));
                    }
                } else {
                    mem_type = Some(block_mem_type);
                }
                let bs = u32_from_usize(round_up4_usize(block.byte_size()?)?)
                    .map_err(|_| Error::SizeTooLarge("code/data/bss size too large"))?;
                byte_size = byte_size
                    .checked_add(bs)
                    .ok_or(Error::SizeTooLarge("code/data/bss size too large"))?;
            }
            let Some(mtype) = mem_type else {
                return Err(Error::InvalidValue("no code, data or BSS blocks", 0));
            };
            mem_segments.push(MemSegment {
                mem_type: mtype,
                byte_size,
            });
        }
        Ok(Header {
            resident_libraries: vec![],
            number_of_segments: u32_from_usize(hunks.len())?,
            first_loadable: 0,
            last_loadable: (u32_from_usize(hunks.len())? - 1),
            mem_segments,
        })
    }
}

/// Relocation information.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug, Default)]
pub struct RelocData {
    /// Hunk number used as a base address.
    pub hunk_number: u32,
    /// Locations to change, byte offsets.
    pub offsets: Vec<u32>,
}

/// Symbol data.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug, Default)]
pub struct Symbol {
    /// Symbol name.
    pub name: String,
    /// Symbol offset, in bytes.
    pub offset: u32,
}

/// External symbol value can be a definition or a reference to a definition.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug)]
pub enum ExtSymbolValue {
    // Used in symbol blocks.
    Symb {
        value: u32,
    },
    /// Relocatable definition.
    Def {
        value: u32,
    },
    /// Absolute definition.
    Abs {
        value: u32,
    },
    /// Resident library definition.
    Res {
        value: u32,
    },
    /// Reference to a 32-bit definition.
    Ref32 {
        offsets: Vec<u32>,
    },
    /// Reference to a 32-bit definition or empty data.
    Common {
        size: u32,
        offsets: Vec<u32>,
    },
    /// Reference to a 16-bit PC-relative offset.
    Ref16 {
        offsets: Vec<u32>,
    },
    /// Reference to a 8-bit PC-relative offset.
    Ref8 {
        offsets: Vec<u32>,
    },
    /// Reference to a 32-bit offset relative to a base address.
    DRef32 {
        offsets: Vec<u32>,
    },
    /// Reference to a 16-bit offset relative to a base address.
    DRef16 {
        offsets: Vec<u32>,
    },
    /// Reference to a 8-bit offset relative to a base address.
    DRef8 {
        offsets: Vec<u32>,
    },
    /// Reference for 32-bit address.
    RelRef32 {
        offsets: Vec<u32>,
    },
    /// Reference for 32-bit address or empty data.
    RelCommon {
        size: u32,
        offsets: Vec<u32>,
    },
    /// Reference to a 16-bit absolute value.
    AbsRef16 {
        offsets: Vec<u32>,
    },
    /// Reference to a 8-bit absolute value.
    AbsRef8 {
        offsets: Vec<u32>,
    },
}

impl ExtSymbolValue {
    /// Converts the external symbol type to a raw type value.
    fn to_raw_value(&self) -> u8 {
        match self {
            ExtSymbolValue::Symb { .. } => 0,
            ExtSymbolValue::Def { .. } => 1,
            ExtSymbolValue::Abs { .. } => 2,
            ExtSymbolValue::Res { .. } => 3,
            ExtSymbolValue::Ref32 { .. } => 129,
            ExtSymbolValue::Common { .. } => 130,
            ExtSymbolValue::Ref16 { .. } => 131,
            ExtSymbolValue::Ref8 { .. } => 132,
            ExtSymbolValue::DRef32 { .. } => 133,
            ExtSymbolValue::DRef16 { .. } => 134,
            ExtSymbolValue::DRef8 { .. } => 135,
            ExtSymbolValue::RelRef32 { .. } => 136,
            ExtSymbolValue::RelCommon { .. } => 137,
            ExtSymbolValue::AbsRef16 { .. } => 138,
            ExtSymbolValue::AbsRef8 { .. } => 139,
        }
    }
}

/// Definition of external symbol or reference to external symbol.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug)]
pub struct ExtSymbol {
    /// External symbol name.
    pub name: String,
    /// External symbol value.
    pub value: ExtSymbolValue,
}

/// Hunk containing blocks.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug)]
pub struct Hunk {
    /// A list of blocks.
    pub blocks: Vec<Block>,
}

/// Block.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug)]
pub enum Block {
    /// Program unit block for object files/libraries.
    Unit { unit_name: String },
    /// The name of the hunk. AmigaDOS loader doesn't support names longer than 124 characters.
    Name { name: String },
    /// Code loaded into memory.
    ///
    /// If the code length isn't a multiple of 4, the writer pads it with zeros to make it so.
    /// `mem_type` is used for object files and should be set to `MemType::Any` for executables.
    Code { mem_type: MemType, code: Vec<u8> },
    /// Data loaded into memory.
    ///
    /// If the data length isn't a multiple of 4, the writer pads it with zeros to make it so.
    /// `mem_type` is used for object files and should be set to `MemType::Any` for executables.
    Data { mem_type: MemType, data: Vec<u8> },
    /// BSS block with a byte length of uninitialized memory to allocate.
    ///
    /// The length is rounded up to a multiple of 4.
    /// `mem_type` is used for object files and should be set to `MemType::Any` for executables.
    Bss {
        mem_type: MemType,
        length_in_bytes: u32,
    },
    /// 32-bit relocation information containing locations to change in the preceding
    /// relocatable block. Kickstart 2.0 and later support only `relocs` up to 65535 items.
    Reloc32 { relocs: Vec<RelocData> },
    /// 16-bit PC-relative relocation information containing locations to change in the preceding
    /// relocatable block.
    Reloc16 { relocs: Vec<RelocData> },
    /// 8-bit PC-relative relocation information containing locations to change in the preceding
    /// relocatable block.
    Reloc8 { relocs: Vec<RelocData> },
    /// External symbol information.
    Ext { symbols: Vec<ExtSymbol> },
    /// Symbol information.
    Symbol { symbols: Vec<Symbol> },
    /// Debug data.
    ///
    /// If the data length isn't a multiple of 4, the writer pads it with zeros to make it so.
    Debug { data: Vec<u8> },
    /// End.
    End,
    /// Executable or overlay header.
    Header { header: Header },
    /// Overlay block with overlay manager (overlay supervisor) specific data.
    ///
    /// If the data length isn't a multiple of 4, the writer pads it with zeros to make it so.
    Overlay { data: Vec<u8> },
    /// End of the overlay node.
    Break,
    /// 32-bit base-relative relocation information.
    DRel32 { relocs: Vec<RelocData> },
    /// 16-bit base-relative relocation information.
    DRel16 { relocs: Vec<RelocData> },
    /// 8-bit base-relative relocation information.
    DRel8 { relocs: Vec<RelocData> },
    /// The library block. This block can be followed by several code and data blocks separated by
    /// the `End` block. There must be an `Index` block immediately after the `Lib`'s last
    /// `End` block.
    ///
    /// The byte size is the size of the blocks between the `Lib` block and the `Index` block.
    Lib { byte_size: u32 },
    /// Index data for the preceding `Lib` block. `data` includes string table length, string table
    /// data and program units. It doesn't include the index block length.
    ///
    /// If the data length isn't a multiple of 4, the writer pads it with zeros to make it so.
    Index { data: Vec<u8> },
    /// 32-bit relocation information containing locations to change in the preceding
    /// relocatable block. The block is similar to `Reloc32`, except that 16-bit quantities
    /// are used.
    ///
    /// [`map_reloc32short`](Config::map_reloc32short) can be used to map this block type
    /// from/to `DRel32` for Kickstart 2.x (V36-V38).
    Reloc32Short { relocs: Vec<RelocData> },
    /// 32-bit PC-relative displacements for 68020 and later processors.
    /// Only for Kickstart 3.0 (V39) and later.
    RelReloc32 { relocs: Vec<RelocData> },
    /// Relocation information containing locations to change in the preceding
    /// relocatable block. The block uses 16-bit quantities.
    ///
    /// Only for Kickstart 3.0 (V39) and later.
    AbsReloc16 { relocs: Vec<RelocData> },
    /// Advisory blocks have the advisory bit set (bit 29) in their block type.
    /// `block_type` must be less than 0x2000_0000.
    ///
    /// If the data length isn't a multiple of 4, the writer pads it with zeros to make it so.
    ///
    /// Advisory blocks are supported in executables on Kickstart 3.0 (V39) and later,
    /// which ignore them. Earlier Kickstart versions give an error.
    Advisory { block_type: u32, data: Vec<u8> },
}

impl Block {
    /// Returns the block data size for the header memory table.
    fn byte_size(&self) -> Result<usize> {
        match self {
            Block::Code { mem_type: _, code } => Ok(code.len()),
            Block::Data { mem_type: _, data } => Ok(data.len()),
            Block::Bss {
                mem_type: _,
                length_in_bytes,
            } => Ok(usize_from_u32(*length_in_bytes)?),
            _ => Ok(0),
        }
    }

    /// Returns the block memory type.
    fn mem_type(&self) -> Result<MemType> {
        match self {
            Block::Code { mem_type, code: _ } => Ok(*mem_type),
            Block::Data { mem_type, data: _ } => Ok(*mem_type),
            Block::Bss {
                mem_type,
                length_in_bytes: _,
            } => Ok(*mem_type),
            _ => Err(Error::InvalidValue("block has no memory type", 0)),
        }
    }

    /// Returns the block type raw value (999 / 0x3e7 ..).
    pub fn raw_type_value(&self) -> u32 {
        match self {
            Block::Unit { .. } => BLOCK_TYPE_UNIT,
            Block::Name { .. } => BLOCK_TYPE_NAME,
            Block::Code { .. } => BLOCK_TYPE_CODE,
            Block::Data { .. } => BLOCK_TYPE_DATA,
            Block::Bss { .. } => BLOCK_TYPE_BSS,
            Block::Reloc32 { .. } => BLOCK_TYPE_RELOC32,
            Block::Reloc16 { .. } => BLOCK_TYPE_RELOC16,
            Block::Reloc8 { .. } => BLOCK_TYPE_RELOC8,
            Block::Ext { .. } => BLOCK_TYPE_EXT,
            Block::Symbol { .. } => BLOCK_TYPE_SYMBOL,
            Block::Debug { .. } => BLOCK_TYPE_DEBUG,
            Block::End => BLOCK_TYPE_END,
            Block::Header { .. } => BLOCK_TYPE_HEADER,
            Block::Overlay { .. } => BLOCK_TYPE_OVERLAY,
            Block::Break => BLOCK_TYPE_BREAK,
            Block::DRel32 { .. } => BLOCK_TYPE_DREL32,
            Block::DRel16 { .. } => BLOCK_TYPE_DREL16,
            Block::DRel8 { .. } => BLOCK_TYPE_DREL8,
            Block::Lib { .. } => BLOCK_TYPE_LIB,
            Block::Index { .. } => BLOCK_TYPE_INDEX,
            Block::Reloc32Short { .. } => BLOCK_TYPE_RELOC32SHORT,
            Block::RelReloc32 { .. } => BLOCK_TYPE_RELRELOC32,
            Block::AbsReloc16 { .. } => BLOCK_TYPE_ABSRELOC16,
            Block::Advisory { block_type, .. } => *block_type | BLOCK_ADVISORY_VALUE,
        }
    }
}

fn from_longword32(longword: u32) -> Result<u32> {
    longword.checked_mul(4).ok_or(Error::ValueOverflow)
}

fn from_longword(longword: usize) -> Result<usize> {
    longword.checked_mul(4).ok_or(Error::ValueOverflow)
}

/// Converts a byte size to a longword size (rounding up to a multiple of 4 and dividing by 4).
fn to_longword32_rounded_up(byte_size: u32) -> u32 {
    byte_size.div_ceil(4)
}

/// Converts a byte size to a longword size, returns an error if not multiple of 4.
fn to_longword32_strict(byte_size: u32) -> Result<u32> {
    if !byte_size.is_multiple_of(4) {
        return Err(Error::InvalidValue(
            "value must be a multiple of 4",
            u64::from(byte_size),
        ));
    }
    Ok(byte_size / 4)
}

/// Converts a byte size to a longword size, returns an error if not multiple of 4.
fn to_longword64_strict(byte_size: u64) -> Result<u64> {
    if !byte_size.is_multiple_of(4) {
        return Err(Error::InvalidValue(
            "value must be a multiple of 4",
            byte_size,
        ));
    }
    Ok(byte_size / 4)
}

/// Converts a byte size to a longword size (rounding up to a multiple of 4 and dividing by 4).
fn to_longword_rounded_up(byte_size: usize) -> usize {
    byte_size.div_ceil(4)
}

/// Rounds up `value` to a multiple of 4.
fn round_up4_usize(val: usize) -> Result<usize> {
    Ok((val.checked_add(3).ok_or(Error::ValueOverflow)?) & !3)
}

/// Convert `s` from UTF-8 to ISO-8859-1 (Latin1) bytes. Returns an error if a character in `s``
/// can't be converted.
fn convert_str_to_latin1(s: &str) -> Result<Vec<u8>> {
    let mut latin1 = vec![];
    for ch in s.chars() {
        let b = if ch >= 0x80 as char && ch <= 0x9f as char || ch > 0xff as char {
            return Err(Error::InvalidString);
        } else {
            ch as u8
        };
        latin1.push(b);
    }
    Ok(latin1)
}

/// Convert `latin1` from ISO-8859-1 (Latin1) bytes to UTF-8 String.
fn convert_latin1_to_string(latin1: &[u8]) -> String {
    let mut s = String::new();
    for b in latin1 {
        s.push(*b as char);
    }
    s
}

fn usize_from_u32(val: u32) -> Result<usize> {
    usize::try_from(val).map_err(|_| Error::SizeTooLarge("value is too large for usize"))
}

fn u32_from_usize(val: usize) -> Result<u32> {
    u32::try_from(val).map_err(|_| Error::SizeTooLarge("value is too large for 32-bit field"))
}

fn u16_from_usize(val: usize) -> Result<u16> {
    u16::try_from(val).map_err(|_| Error::SizeTooLarge("value is too large for 16-bit field"))
}

/// The sniffed file type.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Debug)]
pub enum FileType {
    /// Executable file (load file).
    Executable,
    /// Object file (the unit block is the first block). The file may have many object files or
    /// libraries concatenated.
    ObjectFile,
    /// Library file (the lib block is the first block). The file may have many libraries or
    /// object files concatenated.
    Library,
}

/// Sniffs the file type by inspecting the first 4 bytes.
///
/// If the file type is unknown or `buf` is less than 4 bytes long, `None` is returned.
pub fn sniff(buf: &[u8]) -> Option<FileType> {
    if buf.len() < 4 {
        return None;
    }
    match u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) {
        BLOCK_TYPE_UNIT => Some(FileType::ObjectFile),
        BLOCK_TYPE_HEADER => Some(FileType::Executable),
        BLOCK_TYPE_LIB => Some(FileType::Library),
        _ => None,
    }
}

/// Error values.
#[derive(Debug)]
pub enum Error {
    /// Unrecognized hunk file format.
    UnrecognizedHunkFormat,
    /// Unknown block type, the value is the block type.
    UnknownBlockType(u32),
    /// Unknown external symbol type.
    UnknownExtType(u8),
    /// Unexpected block found.
    UnexpectedBlock(u32),
    /// The size is too large.
    SizeTooLarge(&'static str),
    /// The string can't be converted from UTF-8 to ISO-8859-1.
    InvalidString,
    /// Invalid value error with an explanation and the value.
    InvalidValue(&'static str, u64),
    /// Invalid value. The value caused an overflow.
    ValueOverflow,
    /// Unexpected end of stream while reading.
    UnexpectedEof(&'static str),
    /// Standard IO error.
    IoError(std::io::Error),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::IoError(e)
    }
}

/// Result type.
pub type Result<T> = core::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_round_up4_usize() {
        assert_eq!(round_up4_usize(0).unwrap_or(9), 0);
        assert_eq!(round_up4_usize(1).unwrap_or(9), 4);
        assert_eq!(round_up4_usize(2).unwrap_or(9), 4);
        assert_eq!(round_up4_usize(3).unwrap_or(9), 4);
        assert_eq!(round_up4_usize(4).unwrap_or(9), 4);
    }

    #[test]
    fn test_to_longword32_strict() {
        assert_eq!(to_longword32_strict(0).unwrap_or(9), 0);
        assert_eq!(to_longword32_strict(1).unwrap_or(9), 9);
        assert_eq!(to_longword32_strict(2).unwrap_or(9), 9);
        assert_eq!(to_longword32_strict(3).unwrap_or(9), 9);
        assert_eq!(to_longword32_strict(4).unwrap_or(9), 1);
        assert_eq!(to_longword32_strict(5).unwrap_or(9), 9);
    }

    #[test]
    fn test_to_longword32_rounded_up() {
        assert_eq!(to_longword32_rounded_up(0), 0);
        assert_eq!(to_longword32_rounded_up(1), 1);
        assert_eq!(to_longword32_rounded_up(2), 1);
        assert_eq!(to_longword32_rounded_up(3), 1);
        assert_eq!(to_longword32_rounded_up(4), 1);
        assert_eq!(to_longword32_rounded_up(5), 2);
    }

    #[test]
    fn test_convert_latin1_to_string() {
        assert_eq!(convert_latin1_to_string(&[b'A', 0xc4]), "AÄ");
    }

    #[test]
    fn test_convert_str_to_latin1() {
        assert_eq!(convert_str_to_latin1("oö").unwrap_or(vec![]), &[b'o', 0xf6]);
        assert!(convert_str_to_latin1("€").is_err());
    }

    #[test]
    fn test_sniff() {
        assert_eq!(sniff(&[]), None);
        assert_eq!(sniff(&[0x00, 0x00, 0x03]), None);
        assert_eq!(sniff(&[0x00, 0x00, 0x03, 0xe7]), Some(FileType::ObjectFile));
        assert_eq!(sniff(&[0x00, 0x00, 0x03, 0xf3]), Some(FileType::Executable));
        assert_eq!(sniff(&[0x00, 0x00, 0x03, 0xfa]), Some(FileType::Library));
        assert_eq!(
            sniff(&[0x00, 0x00, 0x03, 0xf3, 0xff]),
            Some(FileType::Executable)
        );
    }
}
