use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

#[path = r"..\..\..\src\ollama.rs"]
pub mod ollama;

pub mod workflow {
    // Keep the classic workflow model and runner, without linking its UI toolkit.
    use super::storage as pulse_ui;
    pub fn checked(value: &serde_json::Value) -> anyhow::Result<Library> {
        let library = Library::deserialize(value)?;
        library.validate().map_err(anyhow::Error::msg)?;
        Ok(library)
    }
    include!(r"..\..\..\src\workflow.rs");
}

mod storage {
    use super::*;

    pub fn save(path: &Path, bytes: Vec<u8>) -> io::Result<()> {
        let pending = path.with_added_extension(format!("{}-writing", std::process::id()));
        create(&pending, &bytes)?;
        fs::rename(&pending, path).inspect_err(|_| {
            let _ = fs::remove_file(pending);
        })
    }
}

fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    result.inspect_err(|_| {
        let _ = fs::remove_file(path);
    })
}

fn export_text(path: &Path, text: &str) -> io::Result<()> {
    match create(path, text.as_bytes()) {
        // FileSavePicker can reserve the user's choice as an empty file.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(path)?.is_file() {
                return Err(error);
            }
            let mut file = OpenOptions::new().append(true).open(path)?;
            if file.metadata()?.len() != 0 {
                return Err(error);
            }
            file.write_all(text.as_bytes())?;
            file.sync_all()
        }
        result => result,
    }
}

pub mod studio;
