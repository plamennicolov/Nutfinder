//! What Nutfinder does behind its window: finds the CAD files, prepares them, keeps the index and the notes, and searches.

mod api;
mod bin;
mod config;
mod convert;
mod copies;
mod engine;
mod error;
mod fetch;
mod filters;
mod hardware;
mod icons;
mod kinds;
mod library;
mod logbook;
mod models;
mod notes;
mod process;
mod programs;
mod reader;
mod revo;
mod safety;
mod scan;
mod search;
mod service;
mod shapes;
mod updates;
mod viewer;
mod web;
mod words;

pub use api::{Request, Response};
pub use error::{Error, Result};
pub use icons::{Icons, FOLDER as PICTURES, PLAIN as PLAIN_ICON};
pub use kinds::KINDS;
pub use service::{Options, Service};
pub use viewer::Viewer;

#[cfg(test)]
mod tests;
