//! The AI search behind a small interface, so that everything else can be tested without it. The model itself runs in a
//! process of its own, see engine/, because a graphics driver can crash everything that uses it.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::models::Store;
use crate::process::Program;

/// A search model that is loaded. It gives vectors of length 1 for texts and pictures
pub trait Engine: Send + Sync {
    /// Where it runs: "gpu" or "cpu"
    fn device(&self) -> &str;
    /// Pictures to look at together
    fn batch(&self) -> usize;
    fn query(&self, text: &str) -> Result<Vec<f32>>;
    fn names(&self, texts: &[String]) -> Result<Vec<Vec<f32>>>;
    /// `paths`: thumbnails
    fn pictures(&self, paths: &[PathBuf]) -> Result<Vec<Vec<f32>>>;
}

/// Loads a downloaded model by its name. It should stop when the function says that nobody wants the model any more
pub type Load = Box<dyn Fn(&Store, &str, &dyn Fn() -> bool) -> Result<Arc<dyn Engine>> + Send + Sync>;

/// A slow processor needs about half a minute to load a model
const LOADING: Duration = Duration::from_secs(300);
const WORKING: Duration = Duration::from_secs(300);
/// Somebody waits for this one
const SEARCHING: Duration = Duration::from_secs(30);
const LOOK: Duration = Duration::from_millis(200);
/// How often the program is started again after a crash
const AGAIN: usize = 3;
/// Searches whose vectors are remembered. The window asks for its list in pieces
const REMEMBERED: usize = 100;

type Vectors = Vec<Vec<f32>>;
type Waiting = Arc<Mutex<Option<HashMap<u64, Sender<Result<Vectors>>>>>>;

fn failed(reason: &str) -> Error {
    Error::Known("model_failed", reason.into())
}

struct Running {
    program: Mutex<Program>,
    input: Mutex<ChildStdin>,
    batch: usize,
    /// Those who wait for an answer. None once the program has ended
    waiting: Waiting,
}

fn read_line(out: &mut impl BufRead) -> Option<Value> {
    let mut line = String::new();
    out.read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

/// Hand the answers to those who wait for them
fn listen(mut out: impl BufRead, waiting: &Waiting) {
    while let Some(about) = read_line(&mut out) {
        let size = |name: &str| about[name].as_u64().unwrap_or(0) as usize;
        let (rows, width) = (size("rows"), size("width"));
        let mut data = vec![0; 4 * rows * width];
        if out.read_exact(&mut data).is_err() {
            break;
        }
        let answer = match about["error"].as_str() {
            Some(reason) => Err(Error::File(reason.into())),
            None => Ok(data.chunks(4 * width.max(1)).map(|row| row.as_chunks().0.iter().map(|v| f32::from_le_bytes(*v)).collect()).collect()),
        };
        let to = waiting.lock().unwrap().as_mut().and_then(|all| all.remove(&about["id"].as_u64()?));
        if let Some(to) = to {
            let _ = to.send(answer);
        }
    }
    *waiting.lock().unwrap() = None; // so that nobody waits any longer
}

impl Running {
    fn start(program: &Path, model: &Path, device: &str, cancelled: &dyn Fn() -> bool) -> Result<Self> {
        let begin = Instant::now();
        let mut command = Command::new(program);
        // Or ONNX Runtime's part for graphics cards sends usage reports to Microsoft. It does not follow with_telemetry(false) in
        // engine/, and it only knows the variables that the process began with
        command.env("ORT_DISABLE_TELEMETRY", "1");
        command.arg(model).arg(device).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut program = Program::start(&mut command).map_err(|e| failed(&format!("The program that runs the model: {e}")))?;
        let mut out = BufReader::new(program.child.stdout.take().expect("asked for above"));
        let input = program.child.stdin.take().expect("asked for above");
        let (send, first) = channel();
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        let mine = waiting.clone();
        std::thread::spawn(move || {
            let _ = send.send(read_line(&mut out));
            listen(out, &mine);
        });
        let first = loop {
            match first.recv_timeout(LOOK) {
                Ok(Some(first)) => break first,
                Ok(None) | Err(RecvTimeoutError::Disconnected) => {
                    let end = program.child.wait()?;
                    return Err(failed(&format!("the engine crashed ({end})")));
                }
                Err(RecvTimeoutError::Timeout) if cancelled() => return Err(Error::Cancelled),
                Err(RecvTimeoutError::Timeout) if begin.elapsed() > LOADING => {
                    return Err(failed(&format!("no answer in {} seconds", LOADING.as_secs())));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        if let Some(reason) = first["error"].as_str() {
            return Err(failed(reason));
        }
        log::info!("the model was loaded in {:.1} s on {device}", begin.elapsed().as_secs_f64());
        let batch = first["batch"].as_u64().unwrap_or(1).max(1) as usize;
        Ok(Self { program: Mutex::new(program), input: Mutex::new(input), batch, waiting })
    }

    fn has_ended(&self) -> bool {
        self.waiting.lock().unwrap().is_none()
    }

    fn ask(&self, mut request: Value, longest: Duration) -> Result<Vectors> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        request["id"] = json!(id);
        let (send, answer): (_, Receiver<Result<Vectors>>) = channel();
        let crashed = || failed("the engine crashed");
        self.waiting.lock().unwrap().as_mut().ok_or_else(crashed)?.insert(id, send);
        self.input.lock().unwrap().write_all(format!("{request}\n").as_bytes()).map_err(|_| crashed())?;
        match answer.recv_timeout(longest) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Disconnected) => Err(crashed()),
            Err(RecvTimeoutError::Timeout) => {
                self.program.lock().unwrap().stop();
                Err(failed(&format!("no answer in {} seconds", longest.as_secs())))
            }
        }
    }
}

/// A model in the program that runs it
struct Remote {
    program: PathBuf,
    model: PathBuf,
    device: &'static str,
    batch: usize,
    /// With the number of times that it may still be started again
    running: Mutex<(Arc<Running>, usize)>,
    searched: Mutex<VecDeque<(String, Vec<f32>)>>,
}

impl Remote {
    fn ask(&self, request: Value, longest: Duration) -> Result<Vectors> {
        let running = {
            let mut now = self.running.lock().unwrap();
            if now.0.has_ended() {
                now.1 = now.1.checked_sub(1).ok_or_else(|| failed("the engine crashed several times"))?;
                log::warn!("the engine has ended, starting it again");
                now.0 = Arc::new(Running::start(&self.program, &self.model, self.device, &|| false)?);
            }
            now.0.clone()
        };
        running.ask(request, longest)
    }
}

impl Engine for Remote {
    fn device(&self) -> &str {
        self.device
    }

    fn batch(&self) -> usize {
        self.batch
    }

    fn query(&self, text: &str) -> Result<Vec<f32>> {
        if let Some((_, vector)) = self.searched.lock().unwrap().iter().find(|(known, _)| known == text) {
            return Ok(vector.clone());
        }
        let vector = self.ask(json!({"query": text}), SEARCHING)?.pop().ok_or_else(|| failed("no vector"))?;
        let mut searched = self.searched.lock().unwrap();
        searched.push_front((text.into(), vector.clone()));
        searched.truncate(REMEMBERED);
        Ok(vector)
    }

    fn names(&self, texts: &[String]) -> Result<Vectors> {
        self.ask(json!({"names": texts}), WORKING)
    }

    fn pictures(&self, paths: &[PathBuf]) -> Result<Vectors> {
        self.ask(json!({"pictures": paths}), WORKING)
    }
}

/// Models run on the graphics card, or else on the processor. `root`: the folder of the app
pub fn loader(root: &Path) -> Load {
    let built = if cfg!(target_arch = "aarch64") { "build/engine-arm64" } else { "build/engine-x64" };
    let name = format!("nutfinder-engine{}", std::env::consts::EXE_SUFFIX);
    let program = std::env::var_os("NUTFINDER_ENGINE").map(PathBuf::from)
        .or_else(|| ["engine", built].iter().map(|f| root.join(f).join(&name)).find(|p| p.is_file()))
        .unwrap_or_else(|| root.join("engine").join(name));
    Box::new(move |store, name, cancelled| {
        let start = |device| Running::start(&program, &store.path(name), device, cancelled).map(|running| (device, running));
        let (device, running) = match start("gpu") {
            Err(Error::Known(_, reason)) => {
                log::warn!("the model does not work on the graphics card: {reason}");
                start("cpu")?
            }
            result => result?,
        };
        let (program, model, batch) = (program.clone(), store.path(name), running.batch);
        Ok(Arc::new(Remote { program, model, device, batch, running: Mutex::new((Arc::new(running), AGAIN)), searched: Mutex::default() }))
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::safety::Guard;

    /// A stand-in for the program: a script that answers like it
    fn load(dir: &Path, script: &str, cancelled: bool) -> Result<Arc<dyn Engine>> {
        let program = dir.join("engine/nutfinder-engine");
        std::fs::create_dir_all(dir.join("engine")).unwrap();
        // Written by another process, because a file that this one had open for writing may not be started at once
        assert!(Command::new("sh").arg("-c").arg("printf '%s' \"$1\" > \"$2\" && chmod +x \"$2\"").arg("sh")
            .arg(format!("#!/bin/sh\necho $2 >> {}/tried\n{script}", dir.display())).arg(&program).status().unwrap().success());
        loader(dir)(&Store::new(dir.join("ai"), dir.join("ai"), Arc::new(Guard::new(&[]))), "some", &|| cancelled)
    }

    fn tried(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("tried")).unwrap().replace('\n', " ")
    }

    /// Answers each request with the vector (1, 2), and crashes when it is asked for "bad"
    const GOOD: &str = r#"
echo '{"batch": 4}'
while read line; do
  case "$line" in *bad*) exit 3;; *wrong*) echo "{\"error\": \"why\", ${line#\{}" | sed 's/"names.*"id"/"id"/';; *)
    id=$(echo "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
    printf '{"id": %s, "rows": 1, "width": 2}\n\000\000\200\077\000\000\000\100' $id;; esac
done"#;

    #[test]
    fn the_processor_is_used_if_the_card_does_not_work() {
        let dir = tempfile::tempdir().unwrap();
        let engine = load(dir.path(), &format!("[ $2 = gpu ] && exit 5\n{GOOD}"), false).unwrap();
        assert_eq!((engine.device(), engine.batch(), tried(dir.path()).as_str()), ("cpu", 4, "gpu cpu "));
        assert_eq!(engine.query("wheel").unwrap(), [1.0, 2.0]);
        assert_eq!(engine.names(&["wheel".into()]).unwrap(), [[1.0, 2.0]]);
    }

    #[test]
    fn a_crash_does_not_end_the_search_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let engine = load(dir.path(), GOOD, false).unwrap();
        assert_eq!(engine.device(), "gpu");
        for _ in 0..AGAIN {
            assert_eq!(engine.names(&["bad".into()]).unwrap_err().to_string(), "the engine crashed");
            assert_eq!(engine.pictures(&["a.webp".into()]).unwrap(), [[1.0, 2.0]]); // it was started again
        }
        engine.query("wheel").unwrap();
        assert!(engine.names(&["bad".into()]).is_err() && engine.names(&["wheel".into()]).is_err());
        assert_eq!(engine.query("wheel").unwrap(), [1.0, 2.0]); // still known
        assert_eq!(tried(dir.path()).split_whitespace().count(), 1 + AGAIN);
    }

    #[test]
    fn why_a_model_does_not_start() {
        let dir = tempfile::tempdir().unwrap();
        let why = |script, cancelled| load(dir.path(), script, cancelled).err().unwrap();
        assert_eq!(why("echo '{\"error\": \"why\"}'; exit 1", false).to_string(), "why");
        assert_eq!(why("echo \"{\\\"error\\\": \\\"$ORT_DISABLE_TELEMETRY\\\"}\"; exit 1", false).to_string(), "1"); // no usage reports
        assert!(why("exit 3", false).to_string().contains("crashed"));
        assert!(matches!(why("sleep 60", true), Error::Cancelled));
        let missing = loader(Path::new("/none"))(&Store::new("/none".into(), "/none".into(), Arc::new(Guard::new(&[]))), "some", &|| false);
        assert_eq!(missing.err().unwrap().code(), Some("model_failed"));
    }
}
