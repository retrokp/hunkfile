use hunkfile::{Config, Error, HunkFile, Result};

#[test]
fn test_hunkfile() {
    // this doesn't test .lib files, because their string tables would always differ
    assert!(roundtrip_hunkfile("testfiles/sasc/func12.o").is_ok());
    assert!(roundtrip_hunkfile("testfiles/sasc/hello12.o").is_ok());
    assert!(roundtrip_hunkfile("testfiles/sasc/main.o").is_ok());
    assert!(roundtrip_hunkfile("testfiles/sasc/main").is_ok());
    assert!(roundtrip_hunkfile("testfiles/stormc/func12.o").is_ok());
    assert!(roundtrip_hunkfile("testfiles/stormc/hello12.o").is_ok());
    assert!(roundtrip_hunkfile("testfiles/stormc/main.o").is_ok());
    assert!(roundtrip_hunkfile("testfiles/stormc/main").is_ok());
}

/// Reads the file, writes it to memory and checks that it matches the original file.
fn roundtrip_hunkfile(filename: &str) -> Result<()> {
    let original = std::fs::read(filename)?;
    let hfile = HunkFile::read_from_stream(&*original, Config::default())?;

    // write to memory
    let mut buf = std::io::Cursor::new(vec![]);
    hfile.write(&mut buf, Config::default())?;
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
