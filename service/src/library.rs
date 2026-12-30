//! The index: a SQLite database, and a copy of it in memory that every request reads.
//!
//! Changes are applied to both at once, so new files show up one by one instead of after a full reload.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use half::f16;
use half::slice::HalfFloatSliceExt;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Map, Value};

use crate::copies::{Copies, Sizes};
use crate::error::{Error, Result};
use crate::kinds::ending;
use crate::safety::Guard;
use crate::scan::{is_under, Found};

/// Raised when thumbnails should look different: every file is then prepared again
pub(crate) const RENDER_VERSION: u32 = 11;

/// The other pictures of a file, next to its thumbnail: without outlines, and as wireframes without and with the hidden edges
pub const STYLES: [&str; 3] = ["plain", "wire", "hidden"];

/// Each entry brings the database one version further (PRAGMA user_version). An entry that has shipped is never changed
pub const VERSIONS: [&str; 5] = [
    "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT);
    CREATE TABLE files (
        id        INTEGER PRIMARY KEY AUTOINCREMENT,
        path      TEXT UNIQUE NOT NULL,
        size      INTEGER NOT NULL,
        mtime_ns  INTEGER NOT NULL,
        status    TEXT NOT NULL,        -- see Status
        error     TEXT,
        facts     TEXT,                 -- JSON: size, unit, parts, triangles, volume
        revision  INTEGER NOT NULL DEFAULT 0  -- raised with every new thumbnail, so that no old one is shown
    );
    CREATE TABLE vectors (
        file_id   INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
        kind      TEXT NOT NULL,
        vector    BLOB NOT NULL,
        PRIMARY KEY (file_id, kind)
    );",
    "CREATE TABLE copies (              -- bytes that a 3D copy takes in each form, stored or not
        file_id   INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
        plain     INTEGER NOT NULL,
        compact   INTEGER NOT NULL
    );",
    "CREATE TABLE vectors_by_model (    -- each search model keeps its own, so that changing back takes no time
        model     TEXT NOT NULL,        -- its signature, see models.rs
        file_id   INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
        kind      TEXT NOT NULL,        -- see Kind
        vector    BLOB NOT NULL,        -- numbers of 16 bits, length 1
        PRIMARY KEY (model, file_id, kind)
    );
    INSERT INTO vectors_by_model SELECT value, file_id, kind, vector FROM vectors, meta WHERE key = 'model';
    DROP TABLE vectors;
    DELETE FROM meta WHERE key = 'model';",
    "ALTER TABLE files ADD COLUMN label TEXT;", // see File::label
    "CREATE TABLE outlines (            -- where a part will be in the 3D view, for the time until it is loaded
        file_id   INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
        points    BLOB NOT NULL         -- see reader/src/outline.rs, numbers of 16 bits. Empty: there are none
    );",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Waits for its thumbnail
    Pending,
    Ready,
    Failed,
    /// Only in the cloud
    Online,
    /// A PDF file with too many pages
    Long,
}

impl Status {
    const ALL: [Self; 5] = [Self::Pending, Self::Ready, Self::Failed, Self::Online, Self::Long];

    pub fn name(self) -> &'static str {
        ["pending", "ready", "failed", "online", "long"][self as usize]
    }

    fn named(name: &str) -> Self {
        Self::ALL.into_iter().find(|s| s.name() == name).unwrap_or(Self::Pending)
    }
}

/// What a vector was made of
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The name of the file and its notes
    Name,
    /// The thumbnail, as a search model sees it
    Picture,
    /// The thumbnail, as shapes.rs sees it. It needs no model, so it is stored under this name instead
    Shape,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Name, Self::Picture, Self::Shape];
    const SEEN: [Self; 2] = [Self::Picture, Self::Shape];

    fn name(self) -> &'static str {
        ["name", "view0", "view_shape"][self as usize]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub id: i64,
    pub path: String,
    pub size: i64,
    pub mtime_ns: i64,
    pub status: Status,
    pub error: Option<String>,
    pub facts: Map<String, Value>,
    pub revision: i64,
    /// For a scan inside a project: where it would be if it were a file with its own name
    pub label: Option<String>,
}

impl File {
    pub fn new(id: i64, found: &Found) -> Self {
        let status = if found.online_only { Status::Online } else { Status::Pending };
        Self {
            id, status, path: found.path.clone(), size: found.size, mtime_ns: found.mtime_ns, error: None,
            facts: Map::new(), revision: 0, label: found.label.clone(),
        }
    }

    /// The path to show and to search in
    pub fn shown(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.path)
    }

    pub fn name(&self) -> String {
        Path::new(self.shown()).file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn ending(&self) -> String {
        ending(&self.path)
    }

    pub fn folder(&self) -> &Path {
        Path::new(&self.path).parent().unwrap_or(Path::new(""))
    }

    pub fn number(&self, fact: &str) -> Option<f64> {
        self.facts.get(fact).and_then(Value::as_f64)
    }

    pub fn has(&self, fact: &str) -> bool {
        self.facts.contains_key(fact)
    }
}

pub type Files = Vec<Arc<File>>;
pub type Vector = Arc<[f32]>;

/// What a scan changed
#[derive(Debug, Default, PartialEq)]
pub struct Counts {
    pub new: usize,
    pub changed: usize,
    pub moved: usize,
    pub removed: usize,
}

#[derive(Default)]
pub struct Followed {
    /// (old path, new path) of the files that were found in another place
    pub moved: Vec<(String, String)>,
    /// Paths that were new
    pub added: HashSet<String>,
}

struct Inner {
    con: Connection,
    files: BTreeMap<i64, Arc<File>>,
    sizes: HashMap<i64, Sizes>,
    /// Of the model in use, and the shapes
    vectors: HashMap<Kind, HashMap<i64, Vector>>,
    /// Signature of the search model in use
    model: Option<String>,
    change: u64,
}

pub struct Library {
    folder: PathBuf,
    guard: Arc<Guard>,
    pub copies: Copies,
    inner: Mutex<Inner>,
}

fn open(path: &Path) -> Result<Connection> {
    let con = Connection::open(path)?;
    con.busy_timeout(Duration::from_secs(15))?;
    con.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;")?;
    let version: usize = con.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    if version > VERSIONS.len() {
        return Err(Error::Known("startup_failed", "The index was made by a newer version of the app".into()));
    }
    for (n, script) in VERSIONS.iter().enumerate().skip(version) {
        con.execute_batch(&format!("BEGIN; {script} PRAGMA user_version={}; COMMIT;", n + 1))?;
    }
    Ok(con)
}

fn read_files(con: &Connection) -> Result<BTreeMap<i64, Arc<File>>> {
    let mut all = con.prepare("SELECT id, path, size, mtime_ns, status, error, facts, revision, label FROM files")?;
    let files = all.query_map([], |r| {
        let facts: Option<String> = r.get(6)?;
        Ok(File {
            id: r.get(0)?, path: r.get(1)?, size: r.get(2)?, mtime_ns: r.get(3)?,
            status: Status::named(&r.get::<_, String>(4)?), error: r.get(5)?,
            facts: facts.and_then(|f| serde_json::from_str(&f).ok()).unwrap_or_default(),
            revision: r.get(7)?, label: r.get(8)?,
        })
    })?;
    Ok(files.map(|f| f.map(|f| (f.id, Arc::new(f)))).collect::<Result<_, _>>()?)
}

/// The number of a file in the name of one of the app's own files, such as 12 in 12.webp
fn number_in(name: &str, ends: &[&str]) -> Option<i64> {
    ends.iter().find_map(|end| name.strip_suffix(end)?.parse().ok())
}

impl Library {
    pub fn open(folder: &Path, guard: Arc<Guard>) -> Result<Self> {
        for name in ["thumbs", "models", "work"] {
            std::fs::create_dir_all(guard.writable(&folder.join(name))?)?;
        }
        let con = open(&folder.join("index.db"))?;
        let files = read_files(&con)?;
        let sizes = con.prepare("SELECT file_id, plain, compact FROM copies")?
            .query_map([], |r| Ok((r.get(0)?, Sizes { plain: r.get::<_, i64>(1)? as u64, compact: r.get::<_, i64>(2)? as u64 })))?
            .collect::<Result<_, _>>()?;
        let library = Self {
            folder: folder.to_path_buf(),
            copies: Copies::new(folder.join("models"), guard.clone()),
            guard,
            inner: Mutex::new(Inner { con, files, sizes, vectors: HashMap::new(), model: None, change: 0 }),
        };
        library.sweep();
        library.renew()?;
        Ok(library)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// For what the readers need while they work
    pub fn work(&self) -> PathBuf {
        self.folder.join("work")
    }

    pub fn thumb(&self, id: i64) -> PathBuf {
        self.folder.join("thumbs").join(format!("{id}.webp"))
    }

    /// The thumbnail in another style. Only files whose thumbnail has lines have it
    pub fn styled_thumb(&self, id: i64, style: &str) -> PathBuf {
        self.folder.join("thumbs").join(format!("{id}.{style}.webp"))
    }

    /// Remove the app's own files that nobody needs any more: those of files that have left the index, and what was being
    /// written when the app was stopped
    fn sweep(&self) {
        let inner = self.lock();
        for (place, ends) in [("thumbs", &[".plain.webp", ".wire.webp", ".hidden.webp", ".webp"][..]), ("models", &[".glb.gz", ".small"][..])] {
            for entry in std::fs::read_dir(self.folder.join(place)).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let unfinished = [".tmp", ".part", ".glb"].iter().any(|end| name.ends_with(end));
                if unfinished || number_in(&name, ends).is_some_and(|id| !inner.files.contains_key(&id)) {
                    let _ = self.guard.remove(&entry.path());
                }
            }
        }
        for entry in std::fs::read_dir(self.work()).into_iter().flatten().flatten() {
            let _ = match entry.file_type() {
                Ok(kind) if kind.is_dir() => self.guard.remove_folder(&entry.path()),
                _ => self.guard.remove(&entry.path()),
            };
        }
    }

    /// Prepare every file again if this version of the app does it in another way
    fn renew(&self) -> Result<()> {
        let version = RENDER_VERSION.to_string();
        self.apply(|inner, tx| {
            let last: Option<String> = tx.query_row("SELECT value FROM meta WHERE key='render'", [], |r| r.get(0)).optional()?;
            if last.as_ref() != Some(&version) {
                let done = |f: &&Arc<File>| matches!(f.status, Status::Ready | Status::Failed | Status::Long);
                let ids: Vec<_> = inner.files.values().filter(done).map(|f| f.id).collect();
                self.reset(inner, tx, &ids)?;
                tx.execute("INSERT OR REPLACE INTO meta VALUES ('render', ?)", [&version])?;
            }
            Ok(())
        })
    }

    // ---- changes ----

    /// Change the memory and the database together
    fn apply<T>(&self, act: impl FnOnce(&mut Parts, &Transaction) -> Result<T>) -> Result<T> {
        let mut inner = self.lock();
        let Inner { con, files, sizes, vectors, model, change } = &mut *inner;
        let tx = con.transaction()?;
        let result = act(&mut Parts { files, sizes, vectors, model, change }, &tx)?;
        tx.commit()?;
        Ok(result)
    }

    /// Write the log of recent changes into the database, or it stays several times larger than the index
    pub fn tidy(&self) -> Result<()> {
        Ok(self.lock().con.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?)
    }

    /// Vectors of different models cannot be compared, so only those of one are loaded. None: search without
    pub fn use_model(&self, signature: Option<&str>) -> Result<()> {
        let mut inner = self.lock();
        let mut vectors: HashMap<Kind, HashMap<i64, Vector>> = HashMap::new();
        let mut all = inner.con.prepare("SELECT file_id, kind, vector FROM vectors_by_model WHERE model IN (?, ?)")?;
        let mut rows = all.query(params![signature, Kind::Shape.name()])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(1)?;
            let Some(kind) = Kind::ALL.into_iter().find(|k| k.name() == name) else { continue };
            let small: Vec<f16> = row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?.as_chunks().0.iter()
                .map(|b| f16::from_le_bytes(*b)).collect();
            vectors.entry(kind).or_default().insert(row.get(0)?, small.to_f32_vec().into());
        }
        drop(rows);
        drop(all);
        inner.vectors = vectors;
        inner.model = signature.map(str::to_string);
        inner.change += 1;
        Ok(())
    }

    pub fn forget_model(&self, signature: &str) -> Result<()> {
        self.lock().con.execute("DELETE FROM vectors_by_model WHERE model=?", [signature])?;
        Ok(())
    }

    /// Remove the app's own thumbnail and 3D copy
    fn clear_outputs(&self, parts: &mut Parts, tx: &Transaction, ids: &[i64]) -> Result<()> {
        for id in ids {
            for thumb in STYLES.map(|s| self.styled_thumb(*id, s)).into_iter().chain([self.thumb(*id)]) {
                let _ = self.guard.remove(&thumb); // if the window is reading it, it is replaced or swept later
            }
            self.copies.drop_except(*id, crate::copies::Form::None);
            parts.sizes.remove(id);
            tx.execute("DELETE FROM copies WHERE file_id=?", [id])?;
        }
        Ok(())
    }

    /// Something about the names of these files changed, such as their notes
    pub fn renamed(&self, ids: &[i64]) -> Result<()> {
        self.apply(|parts, tx| {
            parts.drop_vectors(tx, ids, &[Kind::Name])?;
            *parts.change += 1;
            Ok(())
        })
    }

    fn reset(&self, parts: &mut Parts, tx: &Transaction, ids: &[i64]) -> Result<()> {
        for id in ids {
            if let Some(f) = parts.files.get_mut(id).map(Arc::make_mut) {
                (f.status, f.error, f.facts) = (Status::Pending, None, Map::new());
            }
            tx.execute("UPDATE files SET status='pending', error=NULL, facts=NULL WHERE id=?", [id])?;
        }
        parts.drop_vectors(tx, ids, &Kind::SEEN)?;
        self.clear_outputs(parts, tx, ids)
    }

    /// Take files out of the index, with everything the app made of them
    fn forget(&self, parts: &mut Parts, tx: &Transaction, ids: &[i64]) -> Result<()> {
        parts.drop_vectors(tx, ids, &Kind::ALL)?;
        self.clear_outputs(parts, tx, ids)?;
        for id in ids {
            parts.files.remove(id);
            tx.execute("DELETE FROM files WHERE id=?", [id])?;
        }
        Ok(())
    }

    /// The owner has deleted this file
    pub fn deleted(&self, id: i64) -> Result<()> {
        self.apply(|parts, tx| {
            self.forget(parts, tx, &[id])?;
            *parts.change += 1;
            Ok(())
        })
    }

    /// Bring the index in line with a scan. `kept`: places that could not be read; the files known from there stay
    pub fn sync(&self, found: &[Found], kept: &[PathBuf], retry_failed: bool) -> Result<(Counts, Followed)> {
        self.apply(|parts, tx| {
            let known: HashMap<String, i64> = parts.files.values().map(|f| (f.path.clone(), f.id)).collect();
            let seen: HashSet<&str> = found.iter().map(|f| f.path.as_str()).collect();
            let kept: Vec<_> = kept.iter().map(|p| p.to_string_lossy()).collect();
            let mut gone: Vec<Arc<File>> = parts.files.values()
                .filter(|f| !seen.contains(f.path.as_str()) && !kept.iter().any(|k| f.path == *k || is_under(&f.path, k)))
                .cloned().collect();
            let new: Vec<_> = found.iter().filter(|f| !known.contains_key(&f.path)).collect();
            let moved = match_moved(&gone, &new);
            let mut followed = Followed { moved: Vec::new(), added: new.iter().map(|f| f.path.clone()).collect() };
            for (id, place) in &moved {
                let Some(f) = parts.files.get_mut(id).map(Arc::make_mut) else { continue };
                tx.execute("UPDATE files SET path=? WHERE id=?", params![place.path, id])?;
                followed.moved.push((std::mem::replace(&mut f.path, place.path.clone()), place.path.clone()));
            }
            let ids: Vec<_> = moved.iter().map(|(id, _)| *id).collect();
            gone.retain(|f| !ids.contains(&f.id));
            parts.drop_vectors(tx, &ids, &[Kind::Name])?; // the thumbnail stays valid
            let taken: HashSet<&str> = moved.iter().map(|(_, f)| f.path.as_str()).collect();
            for f in new.iter().filter(|f| !taken.contains(f.path.as_str())) {
                let mut file = File::new(0, f);
                tx.execute("INSERT INTO files(path, size, mtime_ns, status, label) VALUES (?,?,?,?,?)",
                    params![f.path, f.size, f.mtime_ns, file.status.name(), f.label])?;
                file.id = tx.last_insert_rowid();
                parts.files.insert(file.id, Arc::new(file));
            }
            let mut counts = Counts { new: new.len() - moved.len(), moved: moved.len(), removed: gone.len(), changed: 0 };
            let mut other = false; // only the status is new
            for f in found {
                let Some(id) = known.get(&f.path) else { continue };
                let Some(old) = parts.files.get(id).cloned() else { continue };
                if (old.size, old.mtime_ns) != (f.size, f.mtime_ns) {
                    let file = Arc::make_mut(parts.files.get_mut(id).expect("just found"));
                    (file.size, file.mtime_ns) = (f.size, f.mtime_ns);
                    tx.execute("UPDATE files SET size=?, mtime_ns=? WHERE id=?", params![f.size, f.mtime_ns, id])?;
                    self.reset(parts, tx, &[*id])?;
                    counts.changed += 1;
                } else if old.status == Status::Online && !f.online_only
                    || retry_failed && (old.status == Status::Failed || old.has("reason") && !f.online_only)
                {
                    self.reset(parts, tx, &[*id])?;
                    other = true;
                }
                let file = Arc::make_mut(parts.files.get_mut(id).expect("just found"));
                if f.online_only && matches!(file.status, Status::Pending | Status::Failed) {
                    (file.status, other) = (Status::Online, true);
                    tx.execute("UPDATE files SET status='online' WHERE id=?", [id])?;
                }
            }
            let labels: HashMap<&str, &Option<String>> = found.iter().map(|f| (f.path.as_str(), &f.label)).collect();
            let mut renamed = Vec::new();
            for f in parts.files.values_mut() {
                match labels.get(f.path.as_str()) {
                    Some(label) if **label != f.label => {
                        Arc::make_mut(f).label = (*label).clone();
                        tx.execute("UPDATE files SET label=? WHERE id=?", params![label, f.id])?;
                        renamed.push(f.id);
                    }
                    _ => {}
                }
            }
            parts.drop_vectors(tx, &renamed, &[Kind::Name])?;
            self.forget(parts, tx, &gone.iter().map(|f| f.id).collect::<Vec<_>>())?;
            if other || !renamed.is_empty() || counts != Counts::default() {
                *parts.change += 1;
            }
            Ok((counts, followed))
        })
    }

    /// Change a file, unless it changed or left the library since `file` was read. Returns whether it did
    fn update(&self, file: &File, act: impl FnOnce(&mut File)) -> Result<bool> {
        self.apply(|parts, tx| {
            let Some(f) = parts.files.get_mut(&file.id).filter(|f| is_same(f, file)).map(Arc::make_mut) else {
                return Ok(false);
            };
            act(f);
            tx.execute("UPDATE files SET status=?, error=?, facts=?, revision=? WHERE id=?",
                params![f.status.name(), f.error, Value::Object(f.facts.clone()).to_string(), f.revision, f.id])?;
            *parts.change += 1;
            Ok(true)
        })
    }

    pub fn is_current(&self, file: &File) -> bool {
        self.lock().files.get(&file.id).is_some_and(|f| is_same(f, file))
    }

    /// Record a finished thumbnail
    pub fn converted(&self, file: &File, facts: Map<String, Value>, status: Status) -> Result<bool> {
        self.update(file, |f| {
            (f.status, f.error, f.facts) = (status, None, facts);
            f.revision += 1;
        })
    }

    pub fn failed(&self, file: &File, error: &str) -> Result<bool> {
        self.update(file, |f| (f.status, f.error) = (Status::Failed, Some(error.chars().take(500).collect())))
    }

    /// OneDrive took the file away since the scan
    pub fn moved_to_cloud(&self, file: &File) -> Result<bool> {
        self.update(file, |f| (f.status, f.error) = (Status::Online, None))
    }

    /// The names of the parts inside a file, for files from before version 0.8
    pub fn named(&self, file: &File, names: Value) -> Result<bool> {
        self.update(file, |f| drop(f.facts.insert("names".into(), names)))
    }

    /// The thumbnail of a drawing was turned, so the search model has to look at it again
    pub fn turned(&self, file: &File, turn: u8) -> Result<bool> {
        let done = self.update(file, |f| {
            f.facts.insert("turn".into(), json!(turn));
            f.revision += 1;
        })?;
        self.apply(|parts, tx| parts.drop_vectors(tx, &[file.id], &Kind::SEEN))?;
        Ok(done)
    }

    /// Leave out the PDF files with more than `most` pages, and take back those that fit. None: all fit. What is known
    /// about a file stays, so that changing the limit does not read everything again
    pub fn limit_pages(&self, most: Option<usize>) -> Result<()> {
        self.apply(|parts, tx| {
            let mut changed = false;
            for f in parts.files.values_mut() {
                if !matches!(f.status, Status::Ready | Status::Long) || f.ending() != "pdf" {
                    continue;
                }
                let status = match most {
                    Some(most) if f.number("pages").is_some_and(|n| n > most as f64) => Status::Long,
                    _ if self.thumb(f.id).is_file() => Status::Ready,
                    _ => Status::Pending,
                };
                if status != f.status {
                    Arc::make_mut(f).status = status;
                    tx.execute("UPDATE files SET status=? WHERE id=?", params![status.name(), f.id])?;
                    changed = true;
                }
            }
            *parts.change += u64::from(changed);
            Ok(())
        })
    }

    /// Keep the outermost points of a file, unless it changed since `file` was read
    pub fn outlined(&self, file: &File, points: &[i16]) -> Result<()> {
        self.apply(|parts, tx| {
            if parts.files.get(&file.id).is_some_and(|f| is_same(f, file)) {
                let data: Vec<u8> = points.iter().flat_map(|v| v.to_le_bytes()).collect();
                tx.execute("INSERT OR REPLACE INTO outlines VALUES (?,?)", params![file.id, data])?;
            }
            Ok(())
        })
    }

    pub fn outline(&self, id: i64) -> Result<Vec<i16>> {
        let data: Option<Vec<u8>> = self.lock().con.query_row("SELECT points FROM outlines WHERE file_id=?", [id], |r| r.get(0)).optional()?;
        Ok(data.unwrap_or_default().as_chunks().0.iter().map(|b| i16::from_le_bytes(*b)).collect())
    }

    /// The files whose outermost points were looked for
    pub fn with_outline(&self) -> Result<HashSet<i64>> {
        Ok(self.lock().con.prepare("SELECT file_id FROM outlines")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
    }

    /// Bytes that a 3D copy of this file takes in each form
    pub fn measured(&self, file: &File, sizes: Sizes) -> Result<()> {
        self.apply(|parts, tx| {
            if parts.files.get(&file.id).is_some_and(|f| is_same(f, file)) {
                parts.sizes.insert(file.id, sizes);
                tx.execute("INSERT OR REPLACE INTO copies VALUES (?,?,?)", params![file.id, sizes.plain as i64, sizes.compact as i64])?;
            }
            Ok(())
        })
    }

    pub fn add_vectors(&self, kind: Kind, learned: &[(Arc<File>, Vec<f32>)]) -> Result<()> {
        if learned.iter().any(|(_, v)| v.iter().any(|n| !f16::from_f32(*n).is_finite())) {
            return Err(Error::File("The search model returned invalid numbers".into()));
        }
        self.apply(|parts, tx| {
            let model = if kind == Kind::Shape { Some(kind.name()) } else { parts.model.as_deref() };
            let Some(model) = model else { return Ok(()) };
            for (file, vector) in learned {
                let same = |f: &&Arc<File>| if kind == Kind::Name { f.shown() == file.shown() } else { f.revision == file.revision };
                if parts.files.get(&file.id).filter(same).is_none() {
                    continue; // renamed or prepared again since the vector was started
                }
                let small: Vec<f16> = vector.iter().map(|n| f16::from_f32(*n)).collect();
                let bytes: Vec<u8> = small.iter().flat_map(|n| n.to_le_bytes()).collect();
                tx.execute("INSERT OR REPLACE INTO vectors_by_model VALUES (?,?,?,?)", params![model, file.id, kind.name(), bytes])?;
                parts.vectors.entry(kind).or_default().insert(file.id, small.to_f32_vec().into());
            }
            *parts.change += 1;
            Ok(())
        })
    }

    // ---- reads ----

    /// Raised with every change. The interface refreshes when it moves
    pub fn change(&self) -> u64 {
        self.lock().change
    }

    pub fn files(&self) -> Files {
        self.lock().files.values().cloned().collect()
    }

    pub fn get(&self, id: i64) -> Option<Arc<File>> {
        self.lock().files.get(&id).cloned()
    }

    pub fn with_status(&self, status: Status) -> Files {
        self.lock().files.values().filter(|f| f.status == status).cloned().collect()
    }

    pub fn sizes(&self) -> HashMap<i64, Sizes> {
        self.lock().sizes.clone()
    }

    /// Files that still need a vector. Pictures need a thumbnail first; names never do
    pub fn without_vector(&self, kind: Kind) -> Files {
        let inner = self.lock();
        let known = inner.vectors.get(&kind);
        inner.files.values()
            .filter(|f| !known.is_some_and(|k| k.contains_key(&f.id)) && (kind == Kind::Name || f.status == Status::Ready))
            .cloned().collect()
    }

    pub fn vector(&self, kind: Kind, id: i64) -> Option<Vector> {
        self.lock().vectors.get(&kind)?.get(&id).cloned()
    }

    /// The vectors of these files
    pub fn vectors(&self, kind: Kind, files: &[Arc<File>]) -> Vec<Option<Vector>> {
        let inner = self.lock();
        let known = inner.vectors.get(&kind);
        files.iter().map(|f| known?.get(&f.id).cloned()).collect()
    }
}

/// What is in memory, apart from the connection
struct Parts<'a> {
    files: &'a mut BTreeMap<i64, Arc<File>>,
    sizes: &'a mut HashMap<i64, Sizes>,
    vectors: &'a mut HashMap<Kind, HashMap<i64, Vector>>,
    model: &'a mut Option<String>,
    change: &'a mut u64,
}

impl Parts<'_> {
    /// Forget these vectors of the files, for all models
    fn drop_vectors(&mut self, tx: &Transaction, ids: &[i64], kinds: &[Kind]) -> Result<()> {
        let mut forget = tx.prepare_cached("DELETE FROM vectors_by_model WHERE file_id=? AND kind=?")?;
        for kind in kinds {
            for id in ids {
                if let Some(known) = self.vectors.get_mut(kind) {
                    known.remove(id);
                }
                forget.execute(params![id, kind.name()])?;
            }
        }
        Ok(())
    }
}

fn is_same(now: &File, file: &File) -> bool {
    (now.size, now.mtime_ns) == (file.size, file.mtime_ns)
}

/// A file that vanished and one that appeared with the same type, size and time are the same file, moved or renamed.
/// Only when that leaves no doubt
fn match_moved<'a>(gone: &[Arc<File>], new: &[&'a Found]) -> Vec<(i64, &'a Found)> {
    let mut after: HashMap<_, Vec<&Found>> = HashMap::new();
    for f in new {
        after.entry((ending(&f.path), f.size, f.mtime_ns)).or_default().push(f);
    }
    let mut before: HashMap<_, Vec<i64>> = HashMap::new();
    for f in gone {
        before.entry((f.ending(), f.size, f.mtime_ns)).or_default().push(f.id);
    }
    let mut pairs: Vec<_> = before.iter().filter_map(|(key, ids)| match (ids.as_slice(), after.get(key)?.as_slice()) {
        ([id], [found]) => Some((*id, *found)),
        _ => None,
    }).collect();
    pairs.sort_by_key(|(id, _)| *id);
    pairs
}
