//! Reads CAD files for Nutfinder in a process of its own, because a broken file can crash or hang OpenCASCADE, and a
//! broken driver the graphics card.
//!
//! A request is one line of JSON on the standard input, see convert::Request. The answer is one line of JSON,
//! {"facts": {...}, "picture": 123, "plain": 100, "wire": 90, "hidden": 95, "model": 456}, then files of these sizes: a
//! WebP file, the same without outlines and as two wireframes, and a GLB file. They are empty if nobody asked for them, and
//! the other pictures also if there are no lines. A 3D copy that this program made (GLB) can be the source too, but only
//! for its facts. If the file cannot be shown it is {"error": text for the person using the
//! app}. A request with
//! "names": true gets only {"names": [...]} back, one with "pages": true only {"pages": [[width, height], ...]}, one with
//! "draw" a PNG file as the picture, one with "quarters" the source as a turned WebP file, one with "step" a STEP file as the model, and {"check": true} finds out
//! if the graphics card works. The reader ends when its input closes.
//!
//! It writes only into its own work folder, which is the first argument.

mod asm;
mod blender;
mod cadmpeg;
mod convert;
mod drawing;
mod exact;
mod freecad;
mod gltf;
mod fusion;
mod glb;
mod mesh;
mod names;
mod outline;
mod pdfium;
mod picture;
mod render;
mod rhino;
mod scans;
mod scene;
mod sheets;
mod solidcraft;
mod solids;
mod step;
mod threemf;

use std::fs::File;
use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{json, Value};

use convert::Answer;

fn answer(out: &mut File, found: Result<Answer, String>) -> std::io::Result<()> {
    match found {
        Ok(a) => {
            let [plain, wire, hidden] = &a.styles;
            writeln!(out, "{}", json!({"facts": a.facts, "picture": a.picture.len(), "plain": plain.len(), "wire": wire.len(),
                "hidden": hidden.len(), "model": a.model.len()}))?;
            out.write_all(&a.picture)?;
            for style in &a.styles {
                out.write_all(style)?;
            }
            out.write_all(&a.model)
        }
        Err(e) => writeln!(out, "{}", json!({"error": e})),
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(std::env::args_os().nth(1).ok_or("the work folder is missing")?);
    let mut out = exact::take_output().ok_or("the output cannot be used")?;
    let mut input = std::io::stdin().lock();
    let mut line = String::new();
    let mut last = sheets::Last::default();
    while input.read_line(&mut line)? > 0 {
        let request: Value = serde_json::from_str(&line)?;
        line.clear();
        if request["check"] == true {
            answer(&mut out, convert::check())?;
            continue;
        }
        let request: convert::Request = serde_json::from_value(request)?;
        if request.names {
            match convert::contents(&request) {
                Ok(data) => writeln!(out, "{}", json!({"names": names::inside(&data, &request.ext)}))?,
                Err(e) => answer(&mut out, Err(e))?,
            }
            continue;
        }
        if let Some(quarters) = request.quarters {
            let turned = convert::whole(&request.source).and_then(|data| picture::turned(&data, quarters));
            answer(&mut out, turned.map(|picture| Answer { picture, ..Answer::default() }))?;
            continue;
        }
        if request.pages {
            match last.open(&request.source, &request.ext).and_then(|sheet| sheet.pages()) {
                Ok(pages) => writeln!(out, "{}", json!({"pages": pages}))?,
                Err(e) => answer(&mut out, Err(e))?,
            }
            continue;
        }
        if let Some(part) = &request.draw {
            let drawn = last.open(&request.source, &request.ext).and_then(|s| s.turned(part))
                .and_then(|p| Ok(Answer { picture: sheets::png(&p)?, ..Answer::default() }));
            answer(&mut out, drawn)?;
            continue;
        }
        let work = if request.step { convert::step } else { convert::convert };
        answer(&mut out, work(&request, &folder))?;
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("nutfinder-reader: {e}");
        std::process::exit(1);
    }
}
