//! Runs one search model in a process of its own, because a graphics driver can crash everything that uses it.
//!
//!     nutfinder-engine <folder of the model> gpu|cpu
//!
//! It says {"batch": 8} once the model works, or {"error": "why"} and ends. Batch is the number of pictures
//! that it looks at together. Then it answers requests, one line of JSON each:
//!
//!     {"id": 1, "query": "wheel hub"}
//!     {"id": 2, "names": ["Wheel hub", "Lid"]}
//!     {"id": 3, "pictures": ["C:\\index\\thumbs\\7.webp"]}
//!
//! with {"id": 1, "rows": 1, "width": 768} and then the vectors as 32-bit numbers, or with {"id": 1, "error": "why"}. Texts do
//! not wait for pictures, so answers can come in another order.

mod model;
mod picture;

use std::fs::File;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use serde::Deserialize;
use serde_json::{json, Value};

use model::{Failure, Model};

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Task {
    Query(String),
    Names(Vec<String>),
    Pictures(Vec<PathBuf>),
}

#[derive(Deserialize)]
struct Request {
    id: u64,
    #[serde(flatten)]
    task: Task,
}

/// The output for answers. Only `say` writes there
static ANSWERS: OnceLock<Mutex<File>> = OnceLock::new();

/// Take the output for answers. The part of ONNX Runtime for graphics cards prints remarks, which would end up between
/// them, so from now on what libraries print goes where errors go
#[cfg(windows)]
fn take_output() -> File {
    use std::os::windows::io::AsHandle;

    extern "C" {
        fn _dup2(from: i32, to: i32) -> i32;
    }
    let own = std::io::stdout().as_handle().try_clone_to_owned().expect("there is an output");
    // SAFETY: only numbers. 1 and 2 are the outputs for answers and errors
    unsafe { _dup2(2, 1) };
    own.into()
}

#[cfg(unix)]
fn take_output() -> File {
    use std::os::fd::AsFd;

    std::io::stdout().as_fd().try_clone_to_owned().expect("there is an output").into()
}

fn say(about: &Value, vectors: &[Vec<f32>]) {
    let mut out = ANSWERS.get().expect("taken at the start").lock().unwrap_or_else(PoisonError::into_inner);
    let mut data = format!("{about}\n").into_bytes();
    vectors.iter().flatten().for_each(|v| data.extend(v.to_le_bytes()));
    if out.write_all(&data).and_then(|()| out.flush()).is_err() {
        std::process::exit(0); // the app has ended
    }
}

fn work(model: &Model, requests: &Receiver<Request>) {
    for Request { id, task } in requests {
        let result = match task {
            Task::Query(text) => model.query(&text).map(|v| vec![v]),
            Task::Names(texts) => model.names(&texts),
            Task::Pictures(paths) => model.pictures(&paths),
        };
        match result {
            Ok(vectors) => say(&json!({"id": id, "rows": vectors.len(), "width": vectors.first().map_or(0, Vec::len)}), &vectors),
            Err(Failure(reason)) => say(&json!({"id": id, "error": reason}), &[]),
        }
    }
}

fn main() {
    let given: Vec<_> = std::env::args_os().skip(1).collect();
    let [folder, device] = given.as_slice() else {
        eprintln!("usage: nutfinder-engine <folder of the model> gpu|cpu");
        std::process::exit(2);
    };
    ANSWERS.get_or_init(|| Mutex::new(take_output())); // before any library can print
    let model = match Model::open(folder.as_ref(), device == "gpu") {
        Ok(model) => Arc::new(model),
        Err(Failure(reason)) => {
            say(&json!({"error": reason}), &[]);
            std::process::exit(1);
        }
    };
    say(&json!({"batch": model.batch()}), &[]);
    let [texts, pictures] = [(); 2].map(|()| {
        let (send, requests) = channel();
        let model = model.clone();
        std::thread::spawn(move || work(&model, &requests));
        send
    });
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let request: Request = serde_json::from_str(&line).expect("a request that this program knows");
        let to = if matches!(request.task, Task::Pictures(_)) { &pictures } else { &texts };
        to.send(request).expect("the threads do not end");
    }
    std::process::exit(0); // without waiting for work that nobody wants any more
}
