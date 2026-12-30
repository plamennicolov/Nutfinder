//! The settings in config.json, next to the program.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::copies::Form;
use crate::error::{Error, Result};
use crate::programs::{is_choosable, Chosen};
use crate::safety::{resolved, Guard};

/// PDF files with more pages, such as books, are left out unless the owner chooses another limit
const PDF_PAGES: usize = 10;
const COPIES_GB: f64 = 5.0;

/// Which model searches with AI
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    /// The owner has not chosen yet
    Ask,
    /// Search without AI
    Off,
    Model(String),
}

impl Choice {
    pub fn json(&self) -> Value {
        match self {
            Self::Ask => json!("ask"),
            Self::Off => Value::Null,
            Self::Model(name) => json!(name),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    path: PathBuf,
    pub source_dirs: Vec<PathBuf>,
    /// Files in these folders and below cannot be deleted. A lock stays when its folder is taken out of the gallery
    pub locked: Vec<PathBuf>,
    pub index_dir: PathBuf,
    /// Where the search models are. All copies of the app on this computer share them, so that each is here only once
    pub models_dir: PathBuf,
    pub model: Choice,
    /// How the ready-made 3D copies are kept, see copies.rs
    pub copies: Form,
    /// None: no limit
    pub copies_limit_gb: Option<f64>,
    /// None: every PDF file is shown
    pub pdf_pages: Option<usize>,
    /// What opens each kind of file, where the owner chose it
    pub programs: Chosen,
}

/// The usual place for what a program keeps for one user of Windows. The tests stay away from it
fn shared_models() -> Option<PathBuf> {
    let place = std::env::var_os("LOCALAPPDATA").filter(|p| !cfg!(test) && !p.is_empty())?;
    Some(Path::new(&place).join("Nutfinder").join("models"))
}

fn read(path: &Path) -> Result<Map<String, Value>> {
    let text = match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        text => text?,
    };
    // Notepad may add a mark at the beginning
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Error::Known("startup_failed", format!("{name} is not valid JSON: {e}"))
    })
}

/// What opens each kind of file, where the owner chose it
fn programs(all: &Map<String, Value>) -> Chosen {
    all.get("programs").and_then(Value::as_object).into_iter().flatten().filter_map(|(kind, v)| {
        let program = serde_json::from_value(v.clone()).ok().filter(|_| is_choosable(kind));
        if program.is_none() {
            log::warn!("config.json: unknown program for {kind} files, using the usual one");
        }
        Some((kind.clone(), program?))
    }).collect()
}

/// The same for a window that shows a single file. It reads the settings of the gallery and never writes them
pub fn chosen_programs(path: &Path) -> Chosen {
    read(path).map(|all| programs(&all)).unwrap_or_default()
}

impl Config {
    /// Relative paths in the file start at `root`, the folder of the program
    pub fn load(path: &Path, root: &Path) -> Result<Self> {
        let all = read(path)?;
        let folder = |v: &Value| v.as_str().map(|d| resolved(&root.join(d)));
        let source_dirs = all.get("source_dirs").and_then(Value::as_array).into_iter().flatten().filter_map(folder);
        let source_dirs: Vec<_> = source_dirs.collect();
        let locks = all.get("locked").map_or(Some(Vec::new()), |v| v.as_array()?.iter().map(folder).collect());
        let locked = locks.unwrap_or_else(|| {
            log::warn!("config.json: the locked folders cannot be read, so all folders are locked");
            source_dirs.clone()
        });
        let copies = all.get("copies").map_or(Some(Form::Plain), |v| Form::chosen(v.as_str()?));
        let limit = match all.get("copies_limit_gb") {
            None => Some(Some(COPIES_GB)),
            Some(Value::Null) => Some(None),
            Some(v) => v.as_f64().filter(|gb| *gb > 0.0).map(Some),
        };
        let (copies, copies_limit_gb) = match (copies, limit) {
            (Some(copies), Some(limit)) => (copies, limit),
            _ => {
                log::warn!("config.json: unknown setting for the 3D copies, using the usual one");
                (Form::Plain, Some(COPIES_GB))
            }
        };
        let pdf_pages = match all.get("pdf_pages") {
            None => Some(PDF_PAGES),
            Some(Value::Null) => None,
            Some(v) => v.as_u64().filter(|n| *n > 0).map(|n| n as usize).or_else(|| {
                log::warn!("config.json: unknown page limit for PDF files, using the usual one");
                Some(PDF_PAGES)
            }),
        };
        let index_dir = folder(all.get("index_dir").unwrap_or(&json!("index"))).unwrap_or_else(|| root.join("index"));
        let models_dir = all.get("models_dir").and_then(folder).or_else(shared_models);
        let config = Self {
            path: path.to_path_buf(),
            source_dirs,
            locked,
            models_dir: models_dir.unwrap_or_else(|| index_dir.join("ai")),
            index_dir,
            model: match all.get("model") {
                None => Choice::Ask,
                Some(Value::String(name)) if name != "ask" => Choice::Model(name.clone()),
                Some(Value::Null) => Choice::Off,
                Some(_) => Choice::Ask,
            },
            copies,
            copies_limit_gb,
            pdf_pages,
            programs: programs(&all),
        };
        std::fs::create_dir_all(Guard::new(&config.source_dirs).writable(&config.index_dir)?)?;
        Ok(config)
    }

    /// A file next to the settings
    pub fn beside(&self, name: &str) -> PathBuf {
        self.path.with_file_name(name)
    }

    /// Write the settings. What else is in the file stays, and the place of the index is written as it was
    pub fn save(&self) -> Result<()> {
        let mut all = read(&self.path)?;
        all.insert("source_dirs".into(), json!(self.source_dirs));
        all.insert("locked".into(), json!(self.locked));
        all.insert("model".into(), self.model.json());
        all.insert("copies".into(), json!(self.copies.name()));
        all.insert("copies_limit_gb".into(), json!(self.copies_limit_gb));
        all.insert("pdf_pages".into(), json!(self.pdf_pages));
        all.insert("programs".into(), json!(self.programs));
        let text = serde_json::to_string_pretty(&all)? + "\n";
        Ok(Guard::new(&self.source_dirs).write(&self.path, text.as_bytes())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> (tempfile::TempDir, Result<Config>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.json"), text).unwrap();
        let config = Config::load(&dir.path().join("config.json"), dir.path());
        (dir, config)
    }

    #[test]
    fn what_is_missing_or_wrong_gets_its_usual_value() {
        let (dir, config) = load("\u{feff}{\"copies\": \"huge\", \"copies_limit_gb\": 2, \"pdf_pages\": true}");
        let config = config.unwrap();
        assert_eq!((config.copies, config.copies_limit_gb, config.pdf_pages), (Form::Plain, Some(5.0), Some(10)));
        assert_eq!(config.model, Choice::Ask);
        assert_eq!(config.index_dir, resolved(dir.path()).join("index"));
        assert_eq!(config.models_dir, config.index_dir.join("ai"));
        let (dir, config) = load(r#"{"models_dir": "shared"}"#);
        assert_eq!(config.unwrap().models_dir, resolved(dir.path()).join("shared"));
        assert!(load("{").1.unwrap_err().to_string().contains("config.json"));
        let config = load(r#"{"copies_limit_gb": null, "pdf_pages": null, "model": null}"#).1.unwrap();
        assert_eq!((config.copies_limit_gb, config.pdf_pages, config.model), (None, None, Choice::Off));
    }

    #[test]
    fn locks_that_cannot_be_read_lock_everything() {
        let locked = |locks: &str| {
            let (dir, config) = load(&format!(r#"{{"source_dirs": ["a", "b"]{locks}}}"#));
            let root = resolved(dir.path());
            config.unwrap().locked.iter().map(|p| p.strip_prefix(&root).unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        assert!(locked("").is_empty());
        assert_eq!(locked(r#", "locked": ["b", "c"]"#), ["b", "c"]);
        for broken in ["null", "true", r#"["b", 1]"#] {
            assert_eq!(locked(&format!(r#", "locked": {broken}"#)), ["a", "b"], "{broken}");
        }
    }

    #[test]
    fn programs_are_kept() {
        let cad = r#"{"name": "CAD", "path": "C:\\CAD.exe"}"#;
        let (dir, config) = load(&format!(r#"{{"programs": {{"step": {cad}, "revo": {cad}, "stl": 3}}}}"#));
        let config = config.unwrap();
        assert_eq!(config.programs.keys().collect::<Vec<_>>(), ["step"]);
        config.save().unwrap();
        assert_eq!(Config::load(&config.path, dir.path()).unwrap().programs, config.programs);
        assert!(load(r#"{"programs": []}"#).1.unwrap().programs.is_empty());
    }

    #[test]
    fn saving_keeps_what_the_app_does_not_know() {
        let (_dir, config) = load(r#"{"index_dir": "index", "mine": 1}"#);
        let mut config = config.unwrap();
        config.model = Choice::Model("x".into());
        config.save().unwrap();
        let all = read(&config.path).unwrap();
        assert_eq!((&all["mine"], &all["index_dir"], &all["model"]), (&json!(1), &json!("index"), &json!("x")));
        config.source_dirs = vec![config.path.parent().unwrap().to_path_buf()];
        assert!(config.save().is_err()); // the settings would be inside a folder with CAD files
    }
}
