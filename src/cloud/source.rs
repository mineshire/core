use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use tokio::sync::mpsc::{channel, Receiver, Sender};

const PIECE: usize = 256 * 1024;
const WAITING: usize = 8;

pub enum Piece {
    Data(Vec<u8>),
    End,
}

pub type Pieces = Receiver<Result<Piece, String>>;

struct Pipe {
    out: Sender<Result<Piece, String>>,
    held: Vec<u8>,
}

impl Pipe {
    fn push(&mut self) -> io::Result<()> {
        if self.held.is_empty() {
            return Ok(());
        }
        let bytes = std::mem::replace(&mut self.held, Vec::with_capacity(PIECE));
        self.out.blocking_send(Ok(Piece::Data(bytes))).map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
    }
}

impl Write for Pipe {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.held.extend_from_slice(bytes);
        if self.held.len() >= PIECE {
            self.push()?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Counted<'a, F: Fn(f64)> {
    input: fs::File,
    done: &'a mut u64,
    told: &'a mut f64,
    total: u64,
    tell: &'a F,
}

impl<F: Fn(f64)> Read for Counted<'_, F> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.input.read(buffer)?;
        *self.done += read as u64;
        let fraction = (*self.done as f64 / self.total.max(1) as f64).min(1.0);
        if fraction - *self.told >= 0.01 {
            *self.told = fraction;
            (self.tell)(fraction);
        }
        Ok(read)
    }
}

fn write_zip(pipe: Pipe, folder: &Path, files: &[PathBuf], tell: &impl Fn(f64)) -> Result<Pipe, String> {
    let fail = |e: String| format!("The backup couldn’t be packed: {e}");
    if !folder.is_dir() {
        return Err(fail("the server folder is gone".into()));
    }
    let total = files.iter().filter_map(|path| fs::metadata(path).ok()).map(|meta| meta.len()).sum();
    let (mut done, mut told) = (0u64, 0.0);
    let mut zip = zip::ZipWriter::new_stream(pipe);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for path in files {
        let relative = path.strip_prefix(folder).map_err(|e| fail(e.to_string()))?.to_string_lossy().replace('\\', "/");
        let Some(input) = crate::paths::open_if_there(path).map_err(|e| fail(e.to_string()))? else { continue };
        let large = input.metadata().map(|m| m.len() > u64::from(u32::MAX)).unwrap_or(false);
        zip.start_file(&relative, options.large_file(large)).map_err(|e| fail(e.to_string()))?;
        let mut counted = Counted { input, done: &mut done, told: &mut told, total, tell };
        io::copy(&mut counted, &mut zip).map_err(|e| fail(e.to_string()))?;
    }
    Ok(zip.finish().map_err(|e| fail(e.to_string()))?.into_inner())
}

pub fn zipped(folder: PathBuf, files: Vec<PathBuf>, tell: impl Fn(f64) + Send + 'static) -> Pieces {
    let (out, pieces) = channel(WAITING);
    std::thread::spawn(move || {
        let pipe = Pipe { out: out.clone(), held: Vec::with_capacity(PIECE) };
        let result = write_zip(pipe, &folder, &files, &tell).and_then(|mut pipe| pipe.push().map_err(|e| e.to_string()));
        let _ = out.blocking_send(result.map(|()| Piece::End));
    });
    pieces
}

pub fn file(path: PathBuf) -> Pieces {
    let (out, pieces) = channel(WAITING);
    std::thread::spawn(move || {
        let result = (|| {
            let mut input = fs::File::open(&path)?;
            loop {
                let mut bytes = Vec::with_capacity(PIECE);
                (&mut input).take(PIECE as u64).read_to_end(&mut bytes)?;
                if bytes.is_empty() || out.blocking_send(Ok(Piece::Data(bytes))).is_err() {
                    return Ok::<(), io::Error>(());
                }
            }
        })();
        let _ = out.blocking_send(result.map(|()| Piece::End).map_err(|e| format!("The backup couldn’t be read: {e}")));
    });
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_streamed_zip_brings_the_folder_back() {
        let base = std::env::temp_dir().join(format!("mineshire-stream-{}", std::process::id()));
        let server = base.join("server");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(server.join("world")).unwrap();
        let heavy: Vec<u8> = (0..PIECE * 40).map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        fs::write(server.join("server.json"), b"{}").unwrap();
        fs::write(server.join("world").join("r.0.0.mca"), &heavy).unwrap();
        fs::write(server.join("world").join("empty"), b"").unwrap();
        let files = vec![server.join("server.json"), server.join("world").join("r.0.0.mca"), server.join("world").join("empty")];

        let mut pieces = zipped(server.clone(), files, |_| {});
        let mut bytes = Vec::new();
        let mut ended = false;
        while let Some(piece) = pieces.blocking_recv() {
            match piece.unwrap() {
                Piece::Data(data) => bytes.extend_from_slice(&data),
                Piece::End => ended = true,
            }
        }
        assert!(ended);
        let archive = base.join("streamed.zip");
        fs::write(&archive, bytes).unwrap();
        let target = base.join("restored");
        fs::create_dir_all(&target).unwrap();
        let stats = crate::restore::apply(&archive, &target, &base.join("trash")).unwrap();
        assert_eq!(stats.added, 3);
        assert_eq!(fs::read(target.join("world").join("r.0.0.mca")).unwrap(), heavy);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_folder_that_cannot_be_read_never_says_it_ended() {
        let base = std::env::temp_dir().join("mineshire-stream-missing");
        let mut pieces = zipped(base.clone(), vec![base.join("gone")], |_| {});
        while let Some(piece) = pieces.blocking_recv() {
            assert!(!matches!(piece, Ok(Piece::End)));
        }
    }
}
