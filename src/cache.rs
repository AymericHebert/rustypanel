//! LcdWall LCW1 records. Only the index and current packet stay in RAM.
use anyhow::{Result, ensure};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

pub struct Frames {
    file: File,
    index: Vec<(u64, usize, u32)>,
    pub buf: Vec<u8>,
}
impl Frames {
    fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut head = [0; 4];
        file.read_exact(&mut head)?;
        ensure!(&head == b"LCW1", "Invalid frame cache");
        let mut index = vec![];
        let mut offset = 4;
        while offset < size {
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(&mut head)?;
            let delay = u32::from_le_bytes(head);
            file.read_exact(&mut head)?;
            let len = u32::from_le_bytes(head);
            offset += 8;
            ensure!(
                index.len() < 1800 && (1..=1048576).contains(&len) && offset + len as u64 <= size,
                "Invalid frame length"
            );
            index.push((offset, len as usize, delay));
            offset += len as u64;
        }
        ensure!(!index.is_empty(), "No frames decoded");
        Ok(Self {
            file,
            index,
            buf: vec![],
        })
    }
    pub fn len(&self) -> usize {
        self.index.len()
    }
    pub fn read(&mut self, i: usize) -> Result<u32> {
        let (pos, len, delay) = self.index[i];
        self.file.seek(SeekFrom::Start(pos))?;
        self.buf.resize(len, 0);
        self.file.read_exact(&mut self.buf)?;
        Ok(delay)
    }
}
pub fn prepare(
    path: &Path,
    build: impl FnOnce(&mut dyn FnMut(u32, &[u8]) -> Result<()>) -> Result<()>,
) -> Result<Frames> {
    if let Ok(set) = Frames::open(path) {
        if let Ok(f) = File::options().write(true).open(path) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        return Ok(set);
    }
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(b"LCW1")?;
    build(&mut |delay, bytes| {
        tmp.write_all(&delay.to_le_bytes())?;
        tmp.write_all(&(bytes.len() as u32).to_le_bytes())?;
        tmp.write_all(bytes)?;
        Ok(())
    })?;
    let frames = Frames::open(tmp.path())?;
    tmp.persist(path)?;
    let mut entries: Vec<_> = crate::portable::files(dir)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|v| v == "lcw") && p != path)
        .filter_map(|p| {
            let m = p.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), p))
        })
        .collect();
    entries.sort_unstable();
    let mut size = frames.file.metadata()?.len();
    for (_, len, p) in entries.into_iter().rev() {
        size += len;
        if size > 1500 * 1024 * 1024 {
            let _ = fs::remove_file(p);
        }
    }
    Ok(frames)
}
#[test]
fn cache_reuse_and_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.lcw");
    prepare(&p, |put| {
        put(100, b"first")?;
        put(40, b"second")
    })
    .unwrap();
    let mut set = prepare(&p, |_| panic!()).unwrap();
    assert_eq!(set.read(1).unwrap(), 40);
    assert_eq!(set.buf, b"second");
    assert_eq!(set.read(0).unwrap(), 100);
    drop(set);
    fs::write(&p, b"LCW1bad").unwrap();
    assert!(prepare(&p, |_| anyhow::bail!("cancelled")).is_err());
    assert_eq!(prepare(&p, |put| put(0, b"still")).unwrap().len(), 1);
}
