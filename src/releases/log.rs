use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::Path,
};

const TAIL: u64 = 64 * 1024;

/// Read the end of one file snapshot and scrub the whole tail together.
pub(super) fn read(path: &Path, previous: Option<&str>) -> io::Result<(String, Option<String>)> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok((String::new(), (previous != Some("")).then(String::new)));
        }
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    let size = meta.len();
    let tag = format!(
        "{}:{size}:{}:{}",
        meta.ino(),
        meta.ctime(),
        meta.ctime_nsec()
    );
    if previous == Some(tag.as_str()) {
        return Ok((tag, None));
    }
    file.seek(SeekFrom::Start(size.saturating_sub(TAIL)))?;
    let mut bytes = Vec::new();
    file.take(size.min(TAIL)).read_to_end(&mut bytes)?;
    let log = crate::vault::scrub::scrub_owned(String::from_utf8_lossy(&bytes).into_owned());
    Ok((tag, Some(log)))
}
