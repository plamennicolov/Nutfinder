//! nutfinder-reader, our program that reads the CAD files, see reader/. It runs in a process of its own, because a broken
//! file can crash or hang the libraries that it uses.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::error::{Error, Result};
use crate::kinds::{ending, is_known, is_scan};
use crate::process::Program;
use crate::revo;

const TIMEOUT: Duration = Duration::from_secs(180);
/// For a file that becomes a STEP file, which is then read again
const LONG_TIMEOUT: Duration = Duration::from_secs(600);
const LOOK: Duration = Duration::from_millis(200);
const CRASHED: &str = "The converter crashed on this file";

/// The other programs that take part
#[derive(Clone, Debug)]
pub struct Programs {
    reader: PathBuf,
    /// Reads SolidWorks files, Inventor parts and some Rhino files: https://github.com/cadmpeg/cadmpeg (Apache License
    /// 2.0), built with only the formats that the app needs, see tools/src/cadmpeg.rs
    cadmpeg: Option<PathBuf>,
}

impl Programs {
    /// `root`: the folder of the app
    pub fn find(root: &Path) -> Self {
        let place = |variable: &str, name: &str, folders: &[&str]| {
            let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
            std::env::var_os(variable).map(PathBuf::from)
                .or_else(|| folders.iter().map(|f| root.join(f).join(&name)).find(|p| p.is_file()))
        };
        let built = if cfg!(target_arch = "aarch64") { "build/reader-arm64" } else { "build/reader-x64" };
        Self {
            reader: place("NUTFINDER_READER", "nutfinder-reader", &["reader", built]).unwrap_or_default(),
            cadmpeg: place("NUTFINDER_CADMPEG", "cadmpeg", &["."]),
        }
    }
}

/// The newest Blender on this PC
fn blender() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND.get_or_init(|| {
        let mut found = Vec::new();
        for base in ["ProgramFiles", "ProgramW6432"].iter().filter_map(std::env::var_os) {
            for entry in std::fs::read_dir(Path::new(&base).join("Blender Foundation")).into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let version: Vec<u32> = name.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
                let program = entry.path().join("blender.exe");
                if name.starts_with("Blender ") && program.is_file() {
                    found.push((version, program));
                }
            }
        }
        found.into_iter().max().map(|(_, program)| program)
    }).as_deref()
}

struct Answer {
    about: Value,
    picture: Vec<u8>,
    styles: [Vec<u8>; 3],
    model: Vec<u8>,
}

/// What the files of a model become
#[derive(Default)]
pub struct Converted {
    pub facts: Map<String, Value>,
    /// A WebP file
    pub picture: Vec<u8>,
    /// The same in the other styles, in the order of library::STYLES. Empty if the picture has no lines
    pub styles: [Vec<u8>; 3],
    /// A GLB file
    pub model: Vec<u8>,
    /// The outermost points, see reader/src/outline.rs. Empty for what has no shape
    pub outline: Vec<i16>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Wanted {
    /// Neither pictures nor a model
    Facts,
    Picture,
    Model,
    /// The picture stored in the file if it has no model that can be shown
    ModelOrPicture,
    Both,
}

/// A part of a page, from 0 to 1, as the page is turned
#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub page: usize,
    pub width: u32,
    /// Left, top, right and bottom
    pub area: [f64; 4],
    pub turn: u8,
}

struct Running {
    program: Program,
    answers: Receiver<Answer>,
    folder: PathBuf,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.program.stop();
        for _ in 0..10 { // Windows may hold the files of a program that was stopped for a moment
            match std::fs::remove_dir_all(&self.folder) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(LOOK),
                _ => return,
            }
        }
        log::warn!("{} could not be removed; the next start does it", self.folder.display());
    }
}

/// One process of the program. It starts when it is first needed, and again after a crash or if it took too long or too
/// much memory
pub struct Reader {
    programs: Programs,
    /// Where its own work folder goes, so that nothing is left when it is stopped in the middle
    work: PathBuf,
    /// Bytes it may use
    memory: u64,
    /// For one file
    longest: Duration,
    running: Option<Running>,
}

fn listen(mut out: impl BufRead, send: impl Fn(Answer) -> bool) -> std::io::Result<()> {
    loop {
        let mut line = String::new();
        if out.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let about: Value = serde_json::from_str(&line)?;
        let mut take = |name: &str| {
            let mut data = vec![0; about[name].as_u64().unwrap_or(0) as usize];
            out.read_exact(&mut data).map(|()| data)
        };
        let picture = take("picture")?;
        let styles = [take("plain")?, take("wire")?, take("hidden")?];
        let model = take("model")?;
        if !send(Answer { about, picture, styles, model }) {
            return Ok(());
        }
    }
}

fn numbers(list: Value) -> Vec<i16> {
    serde_json::from_value(list).unwrap_or_default()
}

impl Reader {
    pub fn new(programs: Programs, work: PathBuf, memory: u64) -> Self {
        Self { programs, work, memory, longest: TIMEOUT, running: None }
    }

    fn start(&self) -> Result<Running> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if !self.programs.reader.is_file() {
            return Err(Error::Known("reader_missing", "The program that reads CAD files is missing".into()));
        }
        let folder = self.work.join(format!("reader-{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&folder)?;
        let mut command = Command::new(&self.programs.reader);
        command.arg(&folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut program = Program::start(&mut command)
            .map_err(|e| Error::Known("reader_not_started", e.to_string()))?; // no file is to blame
        let out = program.child.stdout.take().expect("asked for above");
        let (send, answers) = channel();
        std::thread::spawn(move || {
            if let Err(e) = listen(BufReader::new(out), |answer| send.send(answer).is_ok()) {
                log::warn!("the reader answered with nonsense: {e}");
            }
        });
        Ok(Running { program, answers, folder })
    }

    /// Err(File) if the file cannot be shown. The text says why
    fn ask(&mut self, request: &Value, cancelled: &dyn Fn() -> bool) -> Result<Answer> {
        if self.running.as_mut().is_none_or(|r| r.program.has_ended()) {
            self.running = None;
            self.running = Some(self.start()?);
        }
        let running = self.running.as_mut().expect("started above");
        let given = running.program.child.stdin.as_mut().expect("asked for at the start").write_all(format!("{request}\n").as_bytes());
        let begin = Instant::now();
        let failed = loop {
            if given.is_err() {
                break Error::File(CRASHED.into());
            }
            match running.answers.recv_timeout(LOOK) {
                Ok(answer) => match answer.about["error"].as_str() {
                    Some(reason) => return Err(Error::File(reason.into())),
                    None => return Ok(answer),
                },
                Err(RecvTimeoutError::Disconnected) => break Error::File(CRASHED.into()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if cancelled() {
                break Error::Cancelled;
            }
            if begin.elapsed() > self.longest {
                break Error::File(format!("Converting took longer than {} seconds", self.longest.as_secs()));
            }
            if running.program.memory() > self.memory {
                break Error::File("Converting needed too much memory".into());
            }
        };
        self.running = None;
        Err(failed)
    }

    pub fn stop(&mut self) {
        self.running = None;
    }

    /// Draw one triangle. If that fails, no file is to blame
    pub fn check_graphics(&mut self) -> Result<()> {
        self.ask(&json!({"check": true}), &|| false).map(drop).map_err(|e| match e {
            Error::File(reason) => Error::Known("no_graphics", format!("The graphics driver could not draw a test picture ({reason})")),
            e => e,
        })
    }

    /// Of a PDF file with more than `most_pages` pages only the pages are counted
    pub fn convert(&mut self, path: &Path, wanted: Wanted, most_pages: Option<usize>, cancelled: &dyn Fn() -> bool) -> Result<Converted> {
        let end = ending(&path.to_string_lossy());
        if !is_known(&end) {
            return Err(Error::File(format!("Unsupported file type {end}")));
        }
        if std::fs::metadata(path)?.len() == 0 {
            return Err(Error::File("The file is empty".into()));
        }
        let mut request = json!({
            "source": path, "ext": end, "picture": matches!(wanted, Wanted::Picture | Wanted::Both), "model": !matches!(wanted, Wanted::Picture | Wanted::Facts),
            "cadmpeg": self.programs.cadmpeg, "blender": blender(), "most_pages": most_pages,
        });
        let mut known = Map::new();
        if is_scan(&end) { // the picture that the program saved of it is shown if it cannot be read
            request["scan"] = json!(true);
            request["preview"] = json!(revo::picture(path));
            match revo::read(path) {
                Ok((model, facts)) => {
                    request["ext"] = json!("ply");
                    request["source"] = json!(model);
                    known = facts;
                }
                Err(reason) => request["failed"] = json!(reason),
            }
        }
        let answer = match self.ask(&request, cancelled) {
            Err(Error::File(reason)) if reason == CRASHED && matches!(wanted, Wanted::Picture | Wanted::Both) => {
                request["failed"] = json!(reason); // the file may still have a picture stored in it
                self.ask(&request, cancelled)?
            }
            Err(Error::File(reason)) if wanted == Wanted::ModelOrPicture => {
                (request["failed"], request["picture"]) = (json!(reason), json!(true));
                self.ask(&request, cancelled)?
            }
            answer => answer?,
        };
        let Value::Object(mut facts) = answer.about["facts"].clone() else {
            return Err(Error::File(CRASHED.into()));
        };
        if !facts.contains_key("picture_only") {
            facts.extend(known);
        }
        let outline = facts.remove("outline").map(numbers).unwrap_or_default();
        Ok(Converted { facts, picture: answer.picture, styles: answer.styles, model: answer.model, outline })
    }

    /// The file as a STEP file, which is the model of the answer
    pub fn step(&mut self, path: &Path, cancelled: &dyn Fn() -> bool) -> Result<Converted> {
        self.longest = LONG_TIMEOUT;
        let request = json!({"source": path, "ext": ending(&path.to_string_lossy()), "cadmpeg": self.programs.cadmpeg, "step": true});
        let answer = self.ask(&request, cancelled);
        self.longest = TIMEOUT;
        let Answer { mut about, model, .. } = answer?;
        match about["facts"].take() {
            Value::Object(facts) if !model.is_empty() => Ok(Converted { facts, model, ..Converted::default() }),
            _ => Err(Error::File(CRASHED.into())),
        }
    }

    fn simple(&mut self, path: &Path, what: &str, value: Value) -> Result<Answer> {
        let mut request = json!({"source": path, "ext": ending(&path.to_string_lossy())});
        request[what] = value;
        self.ask(&request, &|| false)
    }

    /// The outermost points of a 3D copy, a GLB file
    pub fn outline(&mut self, copy: &Path) -> Result<Vec<i16>> {
        Ok(numbers(self.ask(&json!({"source": copy, "ext": "glb"}), &|| false)?.about["facts"]["outline"].take()))
    }

    /// Names that the author gave to the parts inside a file, for the search
    pub fn names(&mut self, path: &Path) -> Result<Value> {
        Ok(self.simple(path, "names", json!(true))?.about["names"].take())
    }

    /// The width and height of each page of a PDF file in millimetres, or of a drawing in its own units
    pub fn pages(&mut self, path: &Path) -> Result<Value> {
        Ok(self.simple(path, "pages", json!(true))?.about["pages"].take())
    }

    /// A part of a page as a PNG file
    pub fn draw(&mut self, path: &Path, part: &Part) -> Result<Vec<u8>> {
        let part = json!({"page": part.page, "width": part.width, "area": part.area, "turn": part.turn});
        Ok(self.simple(path, "draw", part)?.picture)
    }

    /// Turn a thumbnail counter-clockwise by quarters
    pub fn turn(&mut self, thumbnail: &Path, quarters: u8) -> Result<Vec<u8>> {
        Ok(self.simple(thumbnail, "quarters", json!(quarters))?.picture)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A stand-in for the program: a script. The file "wait" makes it hang
    fn reader(dir: &Path) -> Reader {
        let program = dir.join("reader.sh");
        let script = format!("#!/bin/sh\nwhile read -r line; do\n[ -e {0}/wait ] && exec sleep 60\n[ -e {0}/crash ] && exit 1\n\
            echo '{{\"facts\": {{\"triangles\": 12}}, \"picture\": 3}}'; printf abc\ndone\n", dir.display());
        // Written by another process, because a file that this one had open for writing may not be started at once
        assert!(Command::new("sh").arg("-c").arg("printf '%s' \"$1\" > \"$2\" && chmod +x \"$2\"").arg("sh").arg(script).arg(&program)
            .status().unwrap().success());
        std::fs::write(dir.join("a.stl"), "solid").unwrap();
        Reader::new(Programs { reader: program, cadmpeg: None }, dir.join("work"), u64::MAX)
    }

    #[test]
    fn a_reader_that_cannot_start_is_no_fault_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let (work, program) = (dir.path().join("work"), dir.path().join("reader"));
        std::fs::write(dir.path().join("a.stl"), "solid").unwrap();
        let code = |found: Result<Converted>| found.err().unwrap().code();
        let mut reader = Reader::new(Programs { reader: program.clone(), cadmpeg: None }, work, u64::MAX);
        let file = dir.path().join("a.stl");
        assert_eq!(code(reader.convert(&file, Wanted::Picture, None, &|| false)), Some("reader_missing"));
        std::fs::write(&program, "").unwrap(); // no program
        assert_eq!(code(reader.convert(&file, Wanted::Picture, None, &|| false)), Some("reader_not_started"));
        assert_eq!(reader.check_graphics().unwrap_err().code(), Some("reader_not_started"));
    }

    #[test]
    fn a_reader_that_hangs_crashes_or_takes_too_much_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let mut reader = reader(dir.path());
        let file = dir.path().join("a.stl");
        let convert = |reader: &mut Reader, cancelled: bool| reader.convert(&file, Wanted::Picture, None, &|| cancelled);
        let reason = |result: Result<Converted>| match result {
            Err(Error::File(reason)) => reason,
            _ => panic!("this should have failed"),
        };
        assert_eq!(convert(&mut reader, false).unwrap().picture, b"abc");

        std::fs::write(dir.path().join("wait"), "").unwrap();
        assert!(matches!(convert(&mut reader, true), Err(Error::Cancelled)));
        reader.longest = Duration::ZERO;
        assert!(reason(convert(&mut reader, false)).contains("longer than"));
        reader.longest = TIMEOUT;
        reader.memory = 1;
        assert!(reason(convert(&mut reader, false)).contains("memory"));
        reader.memory = u64::MAX;
        std::fs::rename(dir.path().join("wait"), dir.path().join("crash")).unwrap();
        assert_eq!(reason(convert(&mut reader, false)), CRASHED);

        std::fs::remove_file(dir.path().join("crash")).unwrap();
        assert_eq!(convert(&mut reader, false).unwrap().facts["triangles"], 12);
        reader.stop();
        assert_eq!(std::fs::read_dir(dir.path().join("work")).unwrap().count(), 0);
    }
}
