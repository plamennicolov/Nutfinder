//! What Explorer loads to show the model as the icon of a CAD file. It only looks up a picture that Nutfinder has made
//! before, by what the folder says about the file. The file itself is never opened, so OneDrive has nothing to download, and
//! a large or damaged one cannot disturb Explorer.

pub mod picture;
#[cfg(windows)]
mod shell;
