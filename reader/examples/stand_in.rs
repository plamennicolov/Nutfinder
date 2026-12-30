//! Only for the tests: takes the place of cadmpeg and Blender. What it does is in the variable STAND_IN: "fail", the path of
//! the file to give as the answer, or "copy" for a source that already contains the answer. It keeps what it was asked for
//! in the folder STAND_IN_ASKED.

use std::{env, fs, process};

fn stop(reason: &str) -> ! {
    eprintln!("{reason}");
    process::exit(1)
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let blender = args[0] == "--background";
    let source = args.iter().find(|a| a.ends_with(".blend")).unwrap_or(&args[1]);
    let out = &args[args.len() - if blender { 2 } else { 1 }];
    let data = fs::read(source).unwrap();
    fs::write(source, "This is only a copy, with which the program may do what it likes").unwrap();
    if blender && data.starts_with(b"broken") {
        stop("Error: not a blend file");
    }
    if let Some(folder) = env::var_os("STAND_IN_ASKED") {
        let ending = source.rsplit('.').next().unwrap();
        fs::write(std::path::Path::new(&folder).join(format!("{}.{ending}", args[0])), &data).unwrap();
    }
    let answer = match env::var("STAND_IN").unwrap().as_str() {
        "fail" => stop("error: not understood"),
        "copy" => {
            // The real cadmpeg goes by the ending
            let (start, ending): (&[u8], _) =
                if args[0] == "convert" { (b"ISO-10303", ".step") } else { (b"{", ".cadir.json") };
            if !data.starts_with(start) || !out.ends_with(ending) {
                stop("error: not understood");
            }
            if args[0] == "dump" { // the same file has both answers
                fs::write(out.replace(".cadir.json", ".cadir.fidelity.json"), &data).unwrap();
            }
            data
        }
        path => fs::read(path).unwrap(),
    };
    fs::write(out, answer).unwrap();
    if blender {
        fs::write(&args[args.len() - 1], r#"{"real_units": true, "scale": 0.001, "objects": 1}"#).unwrap();
    }
}
