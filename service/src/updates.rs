//! New versions from the releases of the app's GitHub repository.
//!
//! The package is only checked and unpacked here; the window's program puts it in place, at once or at its next start.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::web::{self, Failure};

const REPOSITORY: &str = "plamennicolov/Nutfinder";
const PROGRAM: &str = "Nutfinder.exe";
/// What every package must hold
const NEEDED: [&str; 3] = [PROGRAM, "reader/nutfinder-reader.exe", VERSION];
const VERSION: &str = "version.txt";
const SUMS: &str = "SHA256SUMS.txt";
const TOP: &str = "Nutfinder/";
/// File in the folder "update": the unpacked version may be installed at the next start
const READY: &str = "ready";
/// Bytes that an unpacked package may have
const MOST: u64 = 1 << 30;
const PACKAGE_END: &str = if cfg!(target_arch = "aarch64") { "-windows-arm64.zip" } else { "-windows-x64.zip" };
const JSON: &str = "application/vnd.github+json";
const API: &str = "https://api.github.com";
const SITE: &str = "https://github.com";
/// For an answer, and for a whole package
const SHORT: Duration = Duration::from_secs(30);
const LONG: Duration = Duration::from_secs(1800);

#[derive(Clone)]
struct Release {
    version: String,
    tag: String,
    file: String,
    bytes: u64,
    published: String,
    news: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Idle,
    Downloading,
    /// To be installed
    Ready,
    Error,
}

struct State {
    stage: Stage,
    release: Option<Release>,
    error: Value,
    /// The version that is unpacked and waits
    staged: Option<String>,
}

pub struct Updates {
    root: PathBuf,
    current: String,
    /// Addresses of GitHub's service and of its site, which has the files
    api: String,
    site: String,
    state: Mutex<State>,
}

fn problem(code: &'static str, detail: impl ToString) -> Error {
    Error::Known(code, detail.to_string())
}

fn numbers(version: &str) -> Vec<u32> {
    version.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).take(3).collect()
}

impl Updates {
    /// `root`: the folder of the app
    pub fn new(root: PathBuf, current: &str) -> Self {
        Self::at(API, SITE, root, current)
    }

    fn at(api: &str, site: &str, root: PathBuf, current: &str) -> Self {
        let state = State { stage: Stage::Idle, release: None, error: Value::Null, staged: None };
        Self { root, current: current.into(), api: api.into(), site: site.into(), state: Mutex::new(state) }
    }

    fn folder(&self) -> PathBuf {
        self.root.join("update")
    }

    fn is_newer(&self, release: &Release) -> bool {
        numbers(&release.version) > numbers(&self.current)
    }

    pub fn report(&self) -> Value {
        let state = self.state.lock().unwrap();
        let new = state.release.as_ref().filter(|r| self.is_newer(r)).map(|r| {
            json!({"version": r.version, "file": r.file, "bytes": r.bytes, "published": r.published, "news": r.news})
        });
        let done: u64 = if state.stage == Stage::Downloading {
            let files = std::fs::read_dir(self.folder().join("download")).into_iter().flatten().flatten();
            files.filter_map(|f| f.metadata().ok()).map(|about| about.len()).sum()
        } else {
            0
        };
        let stage = ["idle", "downloading", "ready", "error"][state.stage as usize];
        json!({
            "current": self.current, "new": new, "checked": state.release.is_some(),
            "state": stage, "error": state.error, "done": done,
        })
    }

    fn open(&self, url: &str, accept: &str, longest: Duration) -> Result<web::Answer> {
        web::get(url, &[("Accept", accept)], longest).map_err(|e| {
            let code = match e {
                Failure::Status(404) => "no_releases",
                Failure::Status(403 | 429) => "limited", // it answers a number of questions an hour
                _ => "no_answer",
            };
            problem(code, e)
        })
    }

    fn latest(&self) -> Result<Value> {
        let mut answer = self.open(&format!("{}/repos/{REPOSITORY}/releases/latest", self.api), JSON, SHORT)?;
        let text = answer.body_mut().read_to_string().map_err(|e| problem("no_answer", e))?;
        serde_json::from_str(&text).map_err(|e| problem("no_answer", e))
    }

    pub fn check(&self) -> Result<Value> {
        let answer = self.latest()?;
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let assets = answer["assets"].as_array().cloned().unwrap_or_default();
        let package = assets.iter()
            .find(|a| a["name"].as_str().is_some_and(|n| n.starts_with("Nutfinder-") && n.ends_with(PACKAGE_END)))
            .ok_or_else(|| problem("no_releases", "The release has no package for this PC"))?;
        let tag = text(&answer["tag_name"]);
        let release = Release {
            version: tag.trim_start_matches('v').to_string(),
            file: text(&package["name"]),
            bytes: package["size"].as_u64().unwrap_or(0),
            published: text(&answer["published_at"]).chars().take(10).collect(),
            news: text(&answer["body"]).lines().filter_map(|l| l.strip_prefix("- ")).map(|l| l.trim().to_string()).collect(),
            tag,
        };
        self.state.lock().unwrap().release = Some(release);
        Ok(self.report())
    }

    /// Fetch and unpack the new version in the background
    pub fn download(self: &Arc<Self>) -> Result<()> {
        if !self.root.join(PROGRAM).is_file() {
            return Err(problem("not_installed", ""));
        }
        let mut state = self.state.lock().unwrap();
        if state.stage == Stage::Downloading {
            return Ok(());
        }
        let release = state.release.clone().filter(|r| self.is_newer(r)).ok_or_else(|| problem("up_to_date", ""))?;
        if state.stage == Stage::Ready && state.staged.as_ref() == Some(&release.version) {
            return Ok(self.mark_ready(&release.version)?); // it may have been told not to install itself in between
        }
        (state.stage, state.error) = (Stage::Downloading, Value::Null);
        drop(state);
        let mine = self.clone();
        std::thread::spawn(move || {
            let result = mine.fetch(&release).and_then(|()| Ok(mine.mark_ready(&release.version)?));
            let mut state = mine.state.lock().unwrap();
            match result {
                Ok(()) => (state.stage, state.staged) = (Stage::Ready, Some(release.version)),
                Err(e) => {
                    log::error!("the update could not be downloaded: {e}");
                    state.stage = Stage::Error;
                    state.error = json!({"code": e.code().unwrap_or("download_failed"), "detail": e.to_string()});
                }
            }
        });
        Ok(())
    }

    fn mark_ready(&self, version: &str) -> std::io::Result<()> {
        std::fs::write(self.folder().join(READY), version)
    }

    /// The unpacked version waits for the button in the settings instead of the next start
    pub fn not_by_itself(&self) {
        let _ = std::fs::remove_file(self.folder().join(READY));
    }

    fn fetch(&self, release: &Release) -> Result<()> {
        let folder = self.folder();
        if folder.exists() {
            std::fs::remove_dir_all(&folder)?;
        }
        let files = folder.join("download");
        std::fs::create_dir_all(&files)?;
        for name in [SUMS, release.file.as_str()] {
            let url = format!("{}/{REPOSITORY}/releases/download/{}/{name}", self.site, release.tag);
            web::save(self.open(&url, "*/*", LONG)?, &mut std::fs::File::create(files.join(name))?, &|| false)?;
        }
        self.unpack(&files, release)
    }

    fn unpack(&self, files: &Path, release: &Release) -> Result<()> {
        let damaged = |detail: String| problem("damaged", detail);
        let package = files.join(&release.file);
        let line = format!("{}  {}", web::digest(&package)?, release.file);
        if !std::fs::read_to_string(files.join(SUMS))?.lines().any(|l| l == line) {
            return Err(damaged("The checksum does not match".into()));
        }
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&package)?).map_err(|e| damaged(e.to_string()))?;
        let target = self.folder().join("package");
        let mut total = 0;
        for n in 0..zip.len() {
            let mut entry = zip.by_index(n).map_err(|e| damaged(e.to_string()))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().map_err(|e| damaged(e.to_string()))?.replace('\\', "/"); // Windows' own tool writes \ between folders
            let parts: Vec<_> = name.strip_prefix(TOP).unwrap_or_default().split('/').collect();
            if parts.iter().any(|p| matches!(*p, "" | "." | "..") || p.contains(':')) {
                return Err(damaged(format!("Unexpected entry {name}")));
            }
            total += entry.size();
            if total > MOST {
                return Err(damaged("The package is too large".into()));
            }
            let place = parts.iter().fold(target.clone(), |place, part| place.join(part));
            std::fs::create_dir_all(place.parent().unwrap_or(&target))?;
            let size = entry.size();
            // No more than was announced
            std::io::copy(&mut std::io::Read::take(&mut entry, size), &mut std::fs::File::create(&place)?)?;
        }
        if !NEEDED.iter().all(|name| target.join(name).is_file()) {
            return Err(damaged("The package is not complete".into()));
        }
        match std::fs::read_to_string(target.join(VERSION))?.trim() {
            inside if inside == release.version => Ok(()),
            inside => Err(damaged(format!("The package holds version {inside}, not {}", release.version))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Weak;

    const FILE: &str = if cfg!(target_arch = "aarch64") { "Nutfinder-0.9.0-windows-arm64.zip" } else { "Nutfinder-0.9.0-windows-x64.zip" };

    /// Stands in for GitHub
    #[derive(Default)]
    struct Site {
        pages: Mutex<HashMap<String, Vec<u8>>>,
        /// Answer everything with this number
        refuse: Mutex<Option<u16>>,
        asked: Mutex<Vec<String>>,
    }

    fn serve(site: Weak<Site>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || for stream in listener.incoming() {
            let (mut stream, Some(site)) = (stream.unwrap(), site.upgrade()) else { return };
            let head: Vec<String> = BufReader::new(&stream).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
            let path = head[0].split(' ').nth(1).unwrap().to_string();
            site.asked.lock().unwrap().push(path.clone());
            let page = site.pages.lock().unwrap().get(&path).cloned();
            let status = site.refuse.lock().unwrap().unwrap_or(if page.is_some() { 200 } else { 404 });
            let body = page.unwrap_or_default();
            write!(stream, "HTTP/1.1 {status} x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).unwrap();
            let _ = stream.write_all(&body);
        });
        address
    }

    fn package(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    const GOOD: [(&str, &str); 3] = [("Nutfinder/Nutfinder.exe", "new"), ("Nutfinder/reader\\nutfinder-reader.exe", "r"),
        ("Nutfinder/version.txt", "0.9.0\n")];

    struct Fixture {
        dir: tempfile::TempDir,
        site: Arc<Site>,
        updates: Arc<Updates>,
    }

    impl Fixture {
        fn new() -> Self {
            let (dir, site) = (tempfile::tempdir().unwrap(), Arc::new(Site::default()));
            std::fs::write(dir.path().join(PROGRAM), "old").unwrap();
            let address = serve(Arc::downgrade(&site));
            let updates = Arc::new(Updates::at(&address, &address, dir.path().into(), "0.6.0"));
            let all = Self { dir, site, updates };
            all.release("v0.9.0", &package(&GOOD), None);
            all
        }

        fn release(&self, tag: &str, zip: &[u8], sum: Option<&str>) {
            let path = self.dir.path().join("x.zip");
            std::fs::write(&path, zip).unwrap();
            let sum = sum.map_or_else(|| web::digest(&path).unwrap(), String::from);
            let asset = |name: &str| json!({"name": name, "size": zip.len()});
            let about = json!({"tag_name": tag, "published_at": "2027-01-02T03:04:05Z", "body": "Text\n\n- First **news**\n- Second\n",
                "assets": [asset(FILE), asset(SUMS)]});
            let file = |name: &str| format!("/{REPOSITORY}/releases/download/{tag}/{name}");
            *self.site.pages.lock().unwrap() = HashMap::from([
                (format!("/repos/{REPOSITORY}/releases/latest"), about.to_string().into_bytes()),
                (file(FILE), zip.to_vec()), (file(SUMS), format!("{sum}  {FILE}\n").into_bytes()),
            ]);
        }

        fn fetch(&self) -> Value {
            self.updates.check().unwrap();
            self.updates.download().unwrap();
            while self.updates.report()["state"] == "downloading" {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.updates.report()
        }

        fn read(&self, name: &str) -> Option<String> {
            std::fs::read_to_string(self.dir.path().join(name)).ok()
        }

        fn asked(&self) -> usize {
            self.site.asked.lock().unwrap().len()
        }
    }

    #[test]
    fn a_new_version_is_fetched_and_checked_but_not_installed() {
        let all = Fixture::new();
        let report = all.updates.check().unwrap();
        assert_eq!((&report["new"]["version"], &report["new"]["news"]), (&json!("0.9.0"), &json!(["First **news**", "Second"])));
        let report = all.fetch();
        assert_eq!(report["state"], "ready");
        assert_eq!(all.read("update/package/Nutfinder.exe").as_deref(), Some("new"));
        assert_eq!((all.read(PROGRAM).as_deref(), all.read("update/ready").as_deref()), (Some("old"), Some("0.9.0")));
        let count = all.asked();
        all.updates.not_by_itself();
        assert_eq!(all.read("update/ready"), None);
        all.updates.download().unwrap(); // it is there already, and waits for the next start again
        assert_eq!((all.read("update/ready").as_deref(), all.asked()), (Some("0.9.0"), count));
    }

    #[test]
    fn the_same_or_an_older_version_is_not_offered() {
        let all = Fixture::new();
        for tag in ["v0.6.0", "v0.5.9"] {
            all.release(tag, b"", None);
            assert!(all.updates.check().unwrap()["new"].is_null());
            assert_eq!(all.updates.download().unwrap_err().code(), Some("up_to_date"));
        }
        std::fs::remove_file(all.dir.path().join(PROGRAM)).unwrap();
        assert_eq!(all.updates.download().unwrap_err().code(), Some("not_installed")); // a copy from the source code
    }

    #[test]
    fn a_wrong_package_is_refused() {
        let with = |more: (&'static str, &'static str)| package(&[&GOOD[..], &[more]].concat());
        for (zip, sum) in [
            (package(&GOOD), Some("0000")), (package(&GOOD[..2]), None), (b"no zip".to_vec(), None),
            (package(&[GOOD[0], GOOD[1], ("Nutfinder/version.txt", "0.8.0")]), None),
            (with(("Nutfinder/../../evil.txt", "x")), None), (with(("other.txt", "x")), None), (with(("Nutfinder/C:x", "x")), None),
        ] {
            let all = Fixture::new();
            all.release("v0.9.0", &zip, sum);
            let report = all.fetch();
            assert_eq!([&report["state"], &report["error"]["code"]], ["error", "damaged"]);
            assert!(all.read("evil.txt").is_none() && all.read("update/ready").is_none());
            assert_eq!(all.read(PROGRAM).as_deref(), Some("old"));
        }
    }

    #[test]
    fn a_refusal_of_github_is_told_apart_from_no_release() {
        let all = Fixture::new();
        let code = || all.updates.check().unwrap_err().code().unwrap();
        for (status, wanted) in [(403, "limited"), (429, "limited"), (500, "no_answer")] {
            *all.site.refuse.lock().unwrap() = Some(status);
            assert_eq!(code(), wanted);
        }
        *all.site.refuse.lock().unwrap() = None;
        all.site.pages.lock().unwrap().clear();
        assert_eq!(code(), "no_releases");
    }
}
