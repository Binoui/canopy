use anyhow::Result;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};

pub(super) fn load<T: DeserializeOwned + Default>(dir: &Path, file: &str) -> Result<T> {
    match fs::read(dir.join(file)) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn save(
    dir: &Path,
    file: &str,
    preserve_original: bool,
    value: Option<&impl Serialize>,
) -> Result<()> {
    let path = dir.join(file);
    if preserve_original {
        let mut original = fs::File::open(&path)?;
        let mut backup = tempfile::Builder::new()
            .prefix(&format!("{}-recovery-", file.trim_end_matches(".json")))
            .suffix(".json")
            .tempfile_in(dir)?;
        std::io::copy(&mut original, &mut backup)?;
        backup.keep()?;
    }
    if let Some(value) = value {
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(&serde_json::to_vec(value)?)?;
        temp.persist(path)?;
    } else if let Err(error) = fs::remove_file(path)
        && error.kind() != ErrorKind::NotFound
    {
        return Err(error.into());
    }
    Ok(())
}
