//! Example showing how to print hunk info. Uses HunkFile.

use hunkfile::{Block, Config, Header, Hunk, HunkFile, MemType};
use std::env;
use std::fs::File;
use std::io::BufReader;

fn main() {
    // open hunk file for reading
    let filename = env::args().nth(1).expect("Filename missing");
    println!("filename: {}", filename);
    let mut bufreader = BufReader::new(File::open(filename).expect("Can't open file"));
    let hfile =
        HunkFile::read_from_stream(&mut bufreader, Config::default()).expect("Hunk read error");

    match hfile {
        HunkFile::Executable {
            header,
            hunks,
            overlays,
        } => {
            println!("Executable (load file):");
            println!("Header:");
            print_header(&header);
            print_hunks(&hunks);
            if !overlays.is_empty() {
                println!("\nOverlays:");
                for (index, overlay) in overlays.iter().enumerate() {
                    println!("\nOverlay #{}:\n", index);
                    println!("Overlay data: {:?}", overlay.overlay_data);
                    println!("Header:");
                    print_header(&overlay.header);
                    print_hunks(&overlay.hunks);
                }
            }
        }
        HunkFile::ObjectLib { unitlibs: units } => {
            println!("Object file or static library:");
            for unit in &units {
                match unit {
                    hunkfile::UnitOrLib::Unit(unit) => {
                        println!("\nObject file (Unit) '{}':", unit.name);
                        print_hunks(&unit.hunks);
                    }
                    hunkfile::UnitOrLib::Lib(lib) => {
                        println!("\nLibrary (Lib):");
                        for unit in &lib.units {
                            println!("\nProgram Unit: '{}'", unit.name);
                            for (hi, hunk) in unit.hunks.iter().enumerate() {
                                println!("\nHunk #{}, '{}':", hi, hunk.name);
                                for rf in &hunk.refs {
                                    println!("  Index Ref '{}'", rf);
                                }
                                for df in &hunk.defs {
                                    println!("  Index Def {:?}", df);
                                }
                                print_blocks(&hunk.blocks);
                            }
                        }
                    }
                }
            }
        }
    }
}

fn print_header(header: &Header) {
    println!("  Resident libraries: {:?}", header.resident_libraries);
    println!(
        "  Memory segments, total: {}, first: {}, last: {}:",
        header.number_of_segments, header.first_loadable, header.last_loadable
    );
    for memseg in &header.mem_segments {
        println!(
            "    {} bytes, memory type: {}",
            memseg.byte_size,
            memtype_to_str(memseg.mem_type)
        );
    }
}

fn print_hunks(hunks: &[Hunk]) {
    for (hunk_index, hunk) in hunks.iter().enumerate() {
        println!("\nHunk #{hunk_index}, blocks:");
        print_blocks(&hunk.blocks);
    }
}

fn print_blocks(blocks: &[Block]) {
    for block in blocks {
        println!();
        match block {
            hunkfile::Block::Unit { unit_name } => {
                println!(
                    "  Unit block ({} / 0x{:x}): {}",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    unit_name
                );
            }
            hunkfile::Block::Name { name } => {
                println!(
                    "  Name block ({} / 0x{:x}): '{}'",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    name
                );
            }
            hunkfile::Block::Code { mem_type, code } => {
                println!(
                    "  Code block ({} / 0x{:x}), size: {} bytes, {} longwords, memory type: {}",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    code.len(),
                    code.len() / 4,
                    memtype_to_str(*mem_type)
                );
            }
            hunkfile::Block::Data { mem_type, data } => {
                println!(
                    "  Data block ({} / 0x{:x}), size: {} bytes, {} longwords, memory type: {}",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    data.len(),
                    data.len() / 4,
                    memtype_to_str(*mem_type)
                );
            }
            hunkfile::Block::Bss {
                mem_type,
                length_in_bytes,
            } => {
                println!(
                    "  BSS block ({} / 0x{:x}), size: {} bytes, {} longwords, memory type: {}",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    length_in_bytes,
                    length_in_bytes / 4,
                    memtype_to_str(*mem_type)
                );
            }
            hunkfile::Block::Reloc32 { relocs } => {
                println!(
                    "  Reloc32 block ({} / 0x{:x}):",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
                for reloc in relocs {
                    println!(
                        "    Base address hunk #{}, {} offsets: {:?}",
                        reloc.hunk_number,
                        reloc.offsets.len(),
                        reloc.offsets
                    );
                }
            }
            hunkfile::Block::Reloc16 { relocs } => {
                println!(
                    "  Reloc16 block ({} / 0x{:x}):",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
                for reloc in relocs {
                    println!(
                        "    Base address hunk #{}, {} offsets: {:?}",
                        reloc.hunk_number,
                        reloc.offsets.len(),
                        reloc.offsets
                    );
                }
            }
            hunkfile::Block::Reloc8 { relocs } => {
                println!(
                    "  Reloc8 block ({} / 0x{:x}):",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
                for reloc in relocs {
                    println!(
                        "    Base address hunk #{}, {} offsets: {:?}",
                        reloc.hunk_number,
                        reloc.offsets.len(),
                        reloc.offsets
                    );
                }
            }
            hunkfile::Block::DRel32 { relocs } => {
                println!(
                    "  DRel32 block ({} / 0x{:x}):",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
                for reloc in relocs {
                    println!(
                        "    Base address hunk #{}, {} offsets: {:?}",
                        reloc.hunk_number,
                        reloc.offsets.len(),
                        reloc.offsets
                    );
                }
            }
            hunkfile::Block::DRel16 { relocs } => {
                println!(
                    "  DRel16 block ({} / 0x{:x}):",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
                for reloc in relocs {
                    println!(
                        "    Base address hunk #{}, {} offsets: {:?}",
                        reloc.hunk_number,
                        reloc.offsets.len(),
                        reloc.offsets
                    );
                }
            }
            hunkfile::Block::DRel8 { relocs } => {
                println!(
                    "  DRel8 block ({} / 0x{:x}):",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
                for reloc in relocs {
                    println!(
                        "    Base address hunk #{}, {} offsets: {:?}",
                        reloc.hunk_number,
                        reloc.offsets.len(),
                        reloc.offsets
                    );
                }
            }
            hunkfile::Block::Symbol { symbols } => {
                println!(
                    "  Symbol block ({} / 0x{:x}), {} entries:",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    symbols.len()
                );
                for symbol in symbols {
                    println!("    0x{:06x} {:?}", symbol.offset, symbol.name);
                }
            }
            hunkfile::Block::Debug { data } => {
                println!(
                    "  Debug block ({} / 0x{:x}), byte length: {}",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    data.len()
                );
            }
            hunkfile::Block::Ext { symbols } => {
                println!(
                    "  Ext block ({} / 0x{:x}), {} entries:",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    symbols.len()
                );
                for symbol in symbols {
                    println!("    {:?}", symbol);
                }
            }
            hunkfile::Block::End => {
                println!(
                    "  End block ({} / 0x{:x})",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
            }
            hunkfile::Block::Header { header } => {
                println!(
                    "  Header block ({} / 0x{:x}):",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
                print_header(header);
            }
            hunkfile::Block::Overlay { data } => {
                println!(
                    "  Overlay block ({} / 0x{:x}), data byte length: {}",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    data.len()
                );
            }
            hunkfile::Block::Break => {
                println!(
                    "  Break block ({} / 0x{:x})",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
            }
            hunkfile::Block::Lib { byte_size: _ } => {
                println!(
                    "  Lib block ({} / 0x{:x})",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
            }
            hunkfile::Block::Index { data } => {
                println!(
                    "  Index block ({} / 0x{:x}), size: {} bytes, {} longwords",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    data.len(),
                    data.len() / 4
                );
            }
            hunkfile::Block::Reloc32Short { relocs } => {
                println!(
                    "  Reloc16 block ({} / 0x{:x}):",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
                for reloc in relocs {
                    println!(
                        "    Base address hunk #{}, {} offsets: {:?}",
                        reloc.hunk_number,
                        reloc.offsets.len(),
                        reloc.offsets
                    );
                }
            }
            hunkfile::Block::RelReloc32 { relocs } => {
                println!(
                    "  RelReloc32 block ({} / 0x{:x}):",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
                for reloc in relocs {
                    println!(
                        "    Base address hunk #{}, {} offsets: {:?}",
                        reloc.hunk_number,
                        reloc.offsets.len(),
                        reloc.offsets
                    );
                }
            }
            hunkfile::Block::AbsReloc16 { relocs } => {
                println!(
                    "  AbsReloc16 block ({} / 0x{:x}):",
                    block.raw_type_value(),
                    block.raw_type_value()
                );
                for reloc in relocs {
                    println!(
                        "    Base address hunk #{}, {} offsets: {:?}",
                        reloc.hunk_number,
                        reloc.offsets.len(),
                        reloc.offsets
                    );
                }
            }
            hunkfile::Block::Advisory {
                block_type: _,
                data,
            } => {
                println!(
                    "  Advisory block ({} / 0x{:x}), byte length: {}",
                    block.raw_type_value(),
                    block.raw_type_value(),
                    data.len()
                );
            }
        }
    }
}

fn memtype_to_str(memtype: MemType) -> String {
    match memtype {
        MemType::Any => "any".to_string(),
        MemType::Chip => "chip".to_string(),
        MemType::Fast => "fast".to_string(),
        MemType::Custom(val) => format!("custom value: {}", val),
    }
}
