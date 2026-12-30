//! A STEP copy of a CAD file, saved as a new file where its owner chose. The original is only read, and nothing that is
//! there already is ever replaced.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use serde_json::{json, Value};

use crate::api::Refusal;
use crate::error::{Error, Result};
use crate::kinds::{ending, endings, is_convertible};
use crate::library::File;
use crate::reader::Reader;
use crate::safety::save_new;
use crate::service::check_readable;

/// Says what is in the new file, and what is wrong with it, see `step` in reader/src/convert.rs
pub fn convert(mut reader: Reader, file: &File, to: &Path, cancelled: &dyn Fn() -> bool) -> Result<Value> {
    static ONE: Mutex<()> = Mutex::new(()); // each needs a lot of memory
    if !is_convertible(&file.ending()) || !to.is_absolute() || !endings("step").contains(&ending(&to.to_string_lossy()).as_str()) {
        return Err(Error::Known("convert_not_step", String::new()));
    }
    let free = || match std::fs::symlink_metadata(to) {
        Ok(_) => Err(Error::Known("convert_exists", String::new())),
        Err(_) => Ok(()),
    };
    free()?; // before the long work
    check_readable(file)?;
    let _turn = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let made = reader.step(Path::new(&file.path), cancelled)?;
    reader.stop();
    free()?;
    save_new(to, &made.model).map_err(|e| Error::Known("convert_not_saved", e.to_string()))?;
    Ok(json!({"path": to, "facts": made.facts}))
}

/// Nothing was saved
pub fn not_converted(e: Error) -> Refusal {
    match e {
        Error::Known(code, detail) => Refusal::with(409, json!({"code": code, "detail": detail})),
        Error::OnlineOnly => Refusal::with(409, json!({"code": "convert_online"})),
        e => Refusal::with(422, json!({"code": "convert_failed", "detail": e.to_string()})),
    }
}
