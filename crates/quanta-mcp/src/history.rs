use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use quanta_service::ReviewCreateResult;
use serde_json::{Value, json};

fn path() -> Option<PathBuf> {
    if env::var("QUANTA_STUDIO_HISTORY").as_deref() != Ok("1") {
        return None;
    }
    env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .map(|p| p.join("quanta/recent-reviews.json"))
}

fn read(path: &Path) -> io::Result<Vec<Value>> {
    match fs::File::open(path) {
        Ok(file) => Ok(serde_json::from_reader(file)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub fn entries() -> Vec<Value> {
    path().and_then(|path| read(&path).ok()).unwrap_or_default()
}

pub fn summary(body: &ReviewCreateResult) -> Value {
    json!({"project":body.project_id, "id":body.review.id, "title":body.review.title,
           "projectName":body.project_name, "count":body.review.items.len()})
}

pub fn remember(document: &Path, body: &ReviewCreateResult) -> io::Result<()> {
    let Some(path) = path() else { return Ok(()) };
    let directory = path.parent().expect("history parent");
    fs::create_dir_all(directory)?;
    let guard = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    guard.lock()?;
    let mut entries = read(&path)?;
    entries.retain(|entry| {
        entry["review"]["id"] != body.review.id || entry["review"]["project"] != body.project_id
    });
    entries.truncate(127);
    entries.insert(
        0,
        json!({"document":document.canonicalize()?, "review":summary(body)}),
    );
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(&mut temp, &entries)?;
    temp.persist(path)?;
    Ok(())
}
