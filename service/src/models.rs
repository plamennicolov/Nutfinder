//! The search models on offer, and getting one onto this computer. The search works without any of them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::error::{Error, Result};
use crate::hardware::{free_space, SPARE};
use crate::safety::Guard;
use crate::web::{self, Failure};

const SITE: &str = "https://huggingface.co";
/// How often a download that broke off is tried again without getting further
const TRIES: usize = 3;
/// After this time a download begins again where it stopped, in case the connection is dead
const LONGEST: Duration = Duration::from_secs(300);

pub struct Model {
    pub title: &'static str,
    /// Vectors with another signature cannot be compared with those of this model
    pub signature: &'static str,
    repository: &'static str,
    /// A fixed state, so that nobody can change the files later
    revision: &'static str,
    /// The name in the repository, bytes and SHA-256
    pub files: &'static [(&'static str, u64, &'static str)],
    /// Bytes that it needs on the processor
    pub memory: u64,
    /// And on a graphics card
    pub graphics: u64,
}

impl Model {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|(_, size, _)| size).sum()
    }
}

pub const MODELS: [(&str, Model); 2] = [
    ("embeddinggemma-2", Model {
        title: "EmbeddingGemma 2",
        signature: "google/embeddinggemma-2|image_tokens=280",
        repository: "onnx-community/embeddinggemma-2-ONNX",
        revision: "daa72c51243991dfcaf9f9137d2c573d8f7790c0",
        files: &[
            ("tokenizer.json", 32_170_510, "4d777ef5bdc1aa36227abdfb77c3e49e7b9c892d16e1b6bda41c393504828be4"),
            ("onnx/model_fp16.onnx", 425_780, "a49e227d7e0e5f4ee606d79879d084264366367bc6318f344ab179e35d4fd6a4"),
            ("onnx/model_fp16.onnx_data", 542_085_120, "b9dbe09415d77c8686ba6e216a244086f4ada1608238c13f2bfaa587ba627207"),
            ("onnx/vision_encoder_fp16.onnx", 112_253, "3e2b6d5648a3ae61b572cc3ec0a23b13ebfda3b63e3c9c343c593636392a879c"),
            ("onnx/vision_encoder_fp16.onnx_data", 335_513_088, "9f374070808b8b96252f7d04c9c4eae34df60283473fde5a3fbf4d9205495e19"),
        ],
        memory: 2_000_000_000,
        graphics: 2_600_000_000,
    }),
    ("mistral-multimodal-embed-1b", Model {
        title: "Mistral Multimodal Embed",
        signature: "mistralai/mistral-multimodal-embed-1B|int8|448",
        repository: "notnotsamuel/mistral-multimodal-embed-1B-ONNX",
        revision: "0aa315dff6a4ec679fba1fb496b89aef3781827d",
        files: &[
            ("tokenizer.json", 17_078_379, "4cf03ba7a9f5527b5fb6f948b14d683a17a12e152ff9c7195aef3964b2e98471"),
            ("onnx/text_encoder_int8.onnx", 413_522, "e14842971fb0dae6930e1796d84135e45c6b38a4aed92a02b87263296459c9c1"),
            ("onnx/text_encoder_int8.onnx.data", 851_831_808, "3e8a8da9d177981016ee3af19a90fd1f8bfcbf227bdf7c13730a6b467186ebf2"),
            ("onnx/vision_encoder_int8.onnx", 692_868, "31d29ddaeff48e2136d2e5275e56cb520471a832faeca827ec5ea7748c747700"),
            ("onnx/vision_encoder_int8.onnx.data", 461_500_416, "c0d5e24bd965e530c20c88dc4bcf05a7edd6686b958f425120c9b98888d06460"),
        ],
        memory: 3_000_000_000,
        graphics: 1_700_000_000,
    }),
];

pub fn model(name: &str) -> Option<&'static Model> {
    const ALL: &[(&str, Model)] = &MODELS;
    ALL.iter().find(|(n, _)| *n == name).map(|(_, m)| m)
}

/// The folder with the downloaded models, which all copies of the app share
pub struct Store {
    shared: PathBuf,
    /// Where each copy of the app had models of its own until 0.12
    former: PathBuf,
    guard: Arc<Guard>,
}

fn part(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    path.with_file_name(name)
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |about| about.len())
}

fn failed(text: String) -> Error {
    Error::Known("model_download_failed", text)
}

impl Store {
    pub fn new(shared: PathBuf, former: PathBuf, guard: Arc<Guard>) -> Self {
        Self { shared, former, guard }
    }

    /// The shared folder, unless it lies in a folder with CAD files
    pub fn folder(&self) -> PathBuf {
        if self.guard.writable(&self.shared).is_ok() { self.shared.clone() } else { self.former.clone() }
    }

    /// The model in the shared folder, or in the former one as long as it is complete only there
    pub fn path(&self, name: &str) -> PathBuf {
        let (new, old) = (self.folder().join(name), self.former.join(name));
        if !Self::is_complete(name, &new) && Self::is_complete(name, &old) { old } else { new }
    }

    /// Files get their final name only after the check, so their size is enough here
    fn is_complete(name: &str, folder: &Path) -> bool {
        model(name).is_some_and(|m| m.files.iter().all(|(file, bytes, _)| size(&folder.join(file)) == *bytes))
    }

    pub fn has(&self, name: &str) -> bool {
        Self::is_complete(name, &self.path(name))
    }

    /// Move the models that this copy of the app still has for itself to the shared folder. One that is there already
    /// stays in both places. If something fails, the model is used where it is
    pub fn gather(&self, cancelled: &dyn Fn() -> bool) {
        for (name, about) in &MODELS {
            if let Err(e) = self.gather_one(name, about, cancelled) {
                log::warn!("the model {name} stays in {}: {e}", self.former.display());
            }
        }
    }

    fn gather_one(&self, name: &str, about: &Model, cancelled: &dyn Fn() -> bool) -> Result<()> {
        let (new, old) = (self.folder().join(name), self.former.join(name));
        if new == old || !old.is_dir() {
            return Ok(());
        }
        let _one = self.lock(&new, cancelled)?;
        for (file, bytes, digest) in about.files {
            let (from, to) = (old.join(file), new.join(file));
            if cancelled() || size(&to) == *bytes || size(&from) != *bytes {
                continue;
            }
            std::fs::create_dir_all(self.guard.writable(to.parent().unwrap_or(&to))?)?;
            match std::fs::rename(self.guard.writable(&from)?, self.guard.writable(&to)?) {
                Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => self.carry(&from, &to, *bytes, digest)?,
                result => result?,
            }
        }
        // Only what is empty
        let _ = std::fs::remove_dir(old.join("onnx"));
        let _ = std::fs::remove_dir(&old);
        let _ = std::fs::remove_dir(&self.former);
        Ok(())
    }

    /// Move a file to another drive. The old one goes only when the new one is known to be the same
    fn carry(&self, from: &Path, to: &Path, bytes: u64, digest: &str) -> Result<()> {
        if free_space(&self.folder()).is_some_and(|free| free < bytes + SPARE) {
            return Err(failed(format!("Not enough space in {}", self.folder().display())));
        }
        let part = part(to);
        std::fs::copy(from, self.guard.writable(&part)?)?;
        if web::digest(&part)? != *digest {
            self.guard.remove(&part)?;
            return Err(failed(format!("{} is damaged", from.display())));
        }
        std::fs::rename(&part, to)?;
        Ok(self.guard.remove(from)?)
    }

    /// Another copy of the app may be getting the same model: only one does, and the others wait for it
    fn lock(&self, folder: &Path, cancelled: &dyn Fn() -> bool) -> Result<std::fs::File> {
        std::fs::create_dir_all(self.guard.writable(folder)?)?;
        let file = std::fs::File::create(self.guard.writable(&folder.join("lock"))?)?;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
                Err(std::fs::TryLockError::WouldBlock) if cancelled() => return Err(Error::Cancelled),
                Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(300)),
            }
        }
    }

    /// Bytes of a model that are here, finished or not
    pub fn done(&self, name: &str) -> u64 {
        let files = model(name).into_iter().flat_map(|m| m.files).map(|(file, ..)| self.path(name).join(file));
        files.map(|path| size(&path) + size(&part(&path))).sum()
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        self.guard.remove_folder(&self.folder().join(name))?;
        Ok(self.guard.remove_folder(&self.former.join(name))?)
    }

    /// Download what is missing. A download that broke off goes on where it stopped
    pub fn fetch(&self, name: &str, cancelled: &dyn Fn() -> bool) -> Result<()> {
        let about = model(name).ok_or_else(|| failed(format!("There is no model {name}")))?;
        self.fetch_from(SITE, name, about, cancelled)
    }

    fn fetch_from(&self, site: &str, name: &str, about: &Model, cancelled: &dyn Fn() -> bool) -> Result<()> {
        let folder = self.folder();
        let _one = self.lock(&folder.join(name), cancelled)?;
        let missing = about.bytes().saturating_sub(self.done(name));
        if missing > 0 && free_space(&folder).is_some_and(|free| free < missing + SPARE) {
            let gb = about.bytes() as f64 / 1e9;
            return Err(failed(format!("Not enough space for {gb:.1} GB in {}", folder.display())));
        }
        for (file, bytes, digest) in about.files {
            let target = folder.join(name).join(file);
            if size(&target) == *bytes {
                continue;
            }
            std::fs::create_dir_all(self.guard.writable(target.parent().unwrap_or(&target))?)?;
            let part = part(&target);
            let url = format!("{site}/{}/resolve/{}/{file}", about.repository, about.revision);
            let (mut left, mut have) = (TRIES, size(&part));
            while let Err(e) = self.load(&url, &part, *bytes, cancelled) {
                if size(&part) > have {
                    (left, have) = (TRIES, size(&part));
                }
                match e {
                    Error::Cancelled | Error::Known(..) => return Err(e),
                    _ if left == 0 => return Err(failed(e.to_string())),
                    _ => log::warn!("the download of {file} broke off, trying again: {e}"),
                }
                left -= 1;
            }
            if web::digest(&part)? != *digest {
                self.guard.remove(&part)?;
                return Err(failed(format!("{file} arrived damaged")));
            }
            std::fs::rename(&part, &target)?;
        }
        Ok(())
    }

    fn load(&self, url: &str, part: &Path, bytes: u64, cancelled: &dyn Fn() -> bool) -> Result<()> {
        let have = size(part);
        if have == bytes {
            return Ok(());
        }
        let answer = web::get(url, &[("Range", &format!("bytes={have}-"))], LONGEST).map_err(|e| match e {
            Failure::Status(400..500) => failed(e.to_string()),
            e => Error::File(e.to_string()),
        })?;
        let goes_on = answer.status() == 206;
        let mut file = std::fs::File::options().create(true).append(goes_on).write(true).truncate(!goes_on)
            .open(self.guard.writable(part)?)?;
        web::save(answer, &mut file, cancelled)?;
        match file.metadata()?.len() {
            size if size == bytes => return Ok(()),
            size if size > bytes => self.guard.remove(part)?,
            _ => {}
        }
        Err(Error::File("the download is not complete".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Mutex;

    /// A server like the real one. The first `broken` answers stop in the middle
    fn serve(data: &'static [u8], broken: usize) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (site, asked) = (format!("http://{}", listener.local_addr().unwrap()), Arc::new(Mutex::new(Vec::new())));
        let list = asked.clone();
        std::thread::spawn(move || for (n, stream) in listener.incoming().enumerate() {
            let mut stream = stream.unwrap();
            let head: Vec<String> = BufReader::new(&stream).lines().map_while(std::result::Result::ok).take_while(|l| !l.is_empty()).collect();
            let range = head.iter().find_map(|l| l.to_lowercase().strip_prefix("range: ").map(String::from)).unwrap();
            let start: usize = range["bytes=".len()..range.len() - 1].parse().unwrap();
            list.lock().unwrap().push(format!("{} {range}", head[0].split(' ').nth(1).unwrap()));
            let status = if start > 0 { "206 Partial" } else { "200 OK" };
            let body = &data[start..];
            write!(stream, "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).unwrap();
            let _ = stream.write_all(&body[..if n < broken { body.len() / 2 } else { body.len() }]);
        });
        (site, asked)
    }

    const DATA: &[u8] = &[7; 3_000_000];

    fn small(digest: &'static str) -> Model {
        let files: &'static [(&str, u64, &str)] = Box::leak(Box::new([("onnx/a.bin", DATA.len() as u64, digest)]));
        Model { repository: "someone/small", revision: "abc", files, ..MODELS[0].1 }
    }

    fn store(dir: &Path) -> Store {
        Store::new(dir.join("shared"), dir.join("index/ai"), Arc::new(Guard::new(&[])))
    }

    fn right() -> &'static str {
        use sha2::Digest;
        Box::leak(sha2::Sha256::digest(DATA).iter().map(|b| format!("{b:02x}")).collect::<String>().into_boxed_str())
    }

    #[test]
    fn a_download_goes_on_where_it_broke_off() {
        let (dir, (site, asked)) = (tempfile::tempdir().unwrap(), serve(DATA, 5)); // more often than it may stand still
        let (store, about) = (store(dir.path()), small(right()));
        store.fetch_from(&site, "small", &about, &|| false).unwrap();
        assert_eq!(std::fs::read(store.path("small").join("onnx/a.bin")).unwrap(), DATA);
        assert_eq!(asked.lock().unwrap()[..2], ["/someone/small/resolve/abc/onnx/a.bin bytes=0-".to_string(),
            "/someone/small/resolve/abc/onnx/a.bin bytes=1500000-".to_string()]);
        store.fetch_from(&site, "small", &about, &|| false).unwrap();
        assert_eq!(asked.lock().unwrap().len(), 6); // nothing more to do
        store.remove("small").unwrap();
        assert!(!store.path("small").exists());
    }

    /// Files of the right size, but empty
    fn put(folder: &Path, files: &[(&str, u64, &str)]) {
        for (file, bytes, _) in files {
            std::fs::create_dir_all(folder.join(file).parent().unwrap()).unwrap();
            std::fs::File::create(folder.join(file)).unwrap().set_len(*bytes).unwrap();
        }
    }

    #[test]
    fn a_model_of_this_copy_alone_moves_to_the_shared_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (one, name, about) = (store(dir.path()), MODELS[0].0, &MODELS[0].1);
        let (new, old) = (dir.path().join("shared").join(name), dir.path().join("index/ai").join(name));
        put(&old, about.files);
        assert!(one.has(name) && one.path(name) == old); // before the move, or if it fails
        put(&new, &about.files[..1]); // a move that was interrupted
        one.gather(&|| false);
        assert!(one.has(name) && one.path(name) == new && one.done(name) == about.bytes());
        assert!(old.join(about.files[0].0).exists() && !old.join(about.files[1].0).exists());
        let other = Store::new(dir.path().join("shared"), dir.path().join("other/ai"), Arc::new(Guard::new(&[])));
        assert!(other.has(name));
        put(&dir.path().join("other/ai").join(name), about.files);
        other.gather(&|| false);
        assert!(dir.path().join("other/ai").join(name).join(about.files[1].0).exists()); // never deleted by itself
        other.remove(name).unwrap();
        assert!(!other.has(name) && !dir.path().join("other/ai").join(name).exists());
    }

    #[test]
    fn a_model_on_another_drive_is_checked_before_the_old_one_goes() {
        let dir = tempfile::tempdir().unwrap();
        let (store, from, to) = (store(dir.path()), dir.path().join("a.bin"), dir.path().join("b.bin"));
        std::fs::write(&from, DATA).unwrap();
        assert!(store.carry(&from, &to, DATA.len() as u64, "0000").is_err());
        assert!(from.exists() && !to.exists() && !part(&to).exists());
        store.carry(&from, &to, DATA.len() as u64, right()).unwrap();
        assert!(!from.exists() && std::fs::read(&to).unwrap() == DATA);
    }

    #[test]
    fn a_shared_folder_among_cad_files_is_not_used() {
        let dir = tempfile::tempdir().unwrap();
        let guard = Arc::new(Guard::new(&[dir.path().join("cad")]));
        let store = Store::new(dir.path().join("cad/models"), dir.path().join("ai"), guard);
        assert_eq!(store.folder(), dir.path().join("ai"));
        store.gather(&|| false);
        assert!(!dir.path().join("cad").exists());
    }

    #[test]
    fn two_copies_of_the_app_get_a_model_one_after_the_other() {
        let (dir, (site, asked)) = (tempfile::tempdir().unwrap(), serve(DATA, 0));
        let about = small(right());
        std::thread::scope(|s| for _ in 0..2 {
            s.spawn(|| store(dir.path()).fetch_from(&site, "small", &about, &|| false).unwrap());
        });
        assert_eq!(asked.lock().unwrap().len(), 1);
    }

    #[test]
    fn damaged_and_cancelled_downloads() {
        let (dir, (site, _)) = (tempfile::tempdir().unwrap(), serve(DATA, 0));
        let store = store(dir.path());
        let result = store.fetch_from(&site, "small", &small("0000"), &|| false);
        assert_eq!(result.unwrap_err().code(), Some("model_download_failed"));
        assert_eq!(std::fs::read_dir(store.path("small").join("onnx")).unwrap().count(), 0);
        assert!(matches!(store.fetch_from(&site, "small", &small(right()), &|| true), Err(Error::Cancelled)));
        let nobody = "http://127.0.0.1:9";
        assert_eq!(store.fetch_from(nobody, "small", &small(right()), &|| false).unwrap_err().code(), Some("model_download_failed"));
    }
}
