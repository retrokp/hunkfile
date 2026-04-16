use hunkfile::{BlockReader, BlockWriter, Config, Error, Result};

#[test]
fn test_reader_and_writer() {
    assert!(roundtrip_rw("testfiles/sasc/func12.lib").is_ok());
    assert!(roundtrip_rw("testfiles/sasc/func12.o").is_ok());
    assert!(roundtrip_rw("testfiles/sasc/hellofunc.lib").is_ok());
    assert!(roundtrip_rw("testfiles/sasc/hello12.o").is_ok());
    assert!(roundtrip_rw("testfiles/sasc/joined-lib-lib.lib").is_ok());
    assert!(roundtrip_rw("testfiles/sasc/joined-lib-obj.lib").is_ok());
    assert!(roundtrip_rw("testfiles/sasc/joined-obj-lib.lib").is_ok());
    assert!(roundtrip_rw("testfiles/sasc/joined-obj-obj.lib").is_ok());
    assert!(roundtrip_rw("testfiles/sasc/main.o").is_ok());
    assert!(roundtrip_rw("testfiles/sasc/main").is_ok());
    assert!(roundtrip_rw("testfiles/stormc/func12.o").is_ok());
    assert!(roundtrip_rw("testfiles/stormc/hello12.o").is_ok());
    assert!(roundtrip_rw("testfiles/stormc/main.o").is_ok());
    assert!(roundtrip_rw("testfiles/stormc/main").is_ok());
}

/// Reads the file, writes it to memory and checks that it matches the original file.
fn roundtrip_rw(filename: &str) -> Result<()> {
    // open hunk file for reading
    let original = std::fs::read(filename)?;
    let mut hiter = BlockReader::new(&*original, Config::default())?;
    let mut blocks = vec![];
    while let Some(block) = hiter.next() {
        let b = match block {
            Ok(b) => b,
            Err(e) => {
                return Err(e);
            }
        };
        blocks.push(b);
    }

    // write to memory
    let mut buf = std::io::Cursor::new(vec![]);
    let mut writer = BlockWriter::new(&mut buf, Config::default())?;
    for block in &blocks {
        writer.write_block(block)?
    }
    let outdata = buf.into_inner();

    // compare to the original
    if original.len() != outdata.len() {
        return Err(Error::IoError(std::io::Error::other("length differs")));
    }
    for i in 0..original.len().min(outdata.len()) {
        if original[i] != outdata[i] {
            return Err(Error::IoError(std::io::Error::other("data differs")));
        }
    }
    Ok(())
}
