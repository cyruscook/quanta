use std::{
    collections::HashMap,
    env, fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use quanta_core::{Error, Result};
use quanta_service::{Command, ReviewAppOpenRequest, Service};
use quanta_store::Store;
use rmcp::model::{CallToolResult, MetaObject, Tool};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::review_app::Sessions;

pub const TOOL: &str = "quanta_studio_project";
const CHUNK: usize = 192 * 1024;
const MAX_SOURCE: u64 = 256 * 1024 * 1024;

struct Upload {
    stage: TempDir,
    name: String,
    size: u64,
    touched: Instant,
}

type Uploads = Mutex<HashMap<String, Arc<Mutex<Upload>>>>;
fn uploads() -> &'static Uploads {
    static UPLOADS: OnceLock<Uploads> = OnceLock::new();
    UPLOADS.get_or_init(Uploads::default)
}

fn invalid() -> Error {
    Error::new(
        "invalid_request",
        "The studio request is incomplete or invalid.",
    )
}
fn storage(_: io::Error) -> Error {
    Error::new(
        "studio_storage",
        "Quanta could not access the studio project or export on disk.",
    )
}
fn string<'a>(args: &'a Value, field: &str) -> Result<&'a str> {
    args[field].as_str().ok_or_else(invalid)
}
fn token() -> Result<String> {
    let mut bytes = [0; 24];
    getrandom::fill(&mut bytes).map_err(|_| invalid())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
fn root() -> Result<PathBuf> {
    let path = env::var_os("QUANTA_STUDIO_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME").map(|home| PathBuf::from(home).join("Pictures/Quanta Studio"))
        })
        .filter(|p| p.is_absolute())
        .ok_or_else(invalid)?;
    fs::create_dir_all(&path).map_err(storage)?;
    Ok(path)
}
fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 220
        && !name.starts_with('.')
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}
fn source_path(upload: &Upload) -> PathBuf {
    upload.stage.path().join("upload").join(&upload.name)
}
fn metadata(dir: &Path) -> Result<Value> {
    serde_json::from_reader(fs::File::open(dir.join("studio.json")).map_err(storage)?)
        .map_err(|_| invalid())
}
fn document(dir: &Path, info: &Value) -> Result<PathBuf> {
    let name = string(info, "name")?;
    if !name_ok(name) {
        return Err(invalid());
    }
    Ok(dir.join(Path::new(name).with_extension("quanta")))
}

pub fn definition() -> Tool {
    let schema = json!({"type":"object","properties":{
        "action":{"type":"string","enum":["list","import_file","begin","append","finish","cancel","state","preview","adjust","review","save","export","download"]},
        "id":{"type":"string"},"name":{"type":"string"},"size":{"type":"integer"},"offset":{"type":"integer"},
        "data":{"type":"string"},"revision":{"type":"string"},"baseline":{"type":"string"},"review":{"type":"string"},
        "expectedHead":{"type":"string"},"exposure":{"type":"number"},"saturation":{"type":"number"},
        "format":{"enum":["jpeg","png","tiff"]},"profile":{"enum":["srgb","display_p3"]},"delivery":{"type":"string"},"interpretation":{"type":"string"}
    },"required":["action"],"additionalProperties":false});
    Tool::new(
        TOOL,
        "Import, develop, review and export a photograph in Quanta Studio.",
        schema.as_object().unwrap().clone(),
    )
    .with_meta(MetaObject(
        json!({"ui":{"visibility":["app"]}})
            .as_object()
            .unwrap()
            .clone(),
    ))
}

fn project_state(dir: &Path, info: &Value) -> Result<Value> {
    let path = document(dir, info)?;
    let (_, manifest) = Store::open_snapshot(&path)?;
    let mut reviews = manifest.reviews.values().collect::<Vec<_>>();
    reviews.sort_by_key(|r| std::cmp::Reverse((r.created_at_ms, &r.id)));
    let revisions: Vec<_> = manifest
        .revisions
        .values()
        .map(|r| json!({"id":r.id,"parent":r.parent,"label":r.label}))
        .collect();
    Ok(
        json!({"id":info["id"],"name":info["name"],"projectId":manifest.project_id,"document":path,"head":manifest.head,"revisions":revisions,
        "reviews":reviews.iter().map(|r|json!({"id":r.id,"title":r.title})).collect::<Vec<_>>(),
        "width":manifest.source.identity.interpretation.width,"height":manifest.source.identity.interpretation.height}),
    )
}

fn begin(args: &Value, root: &Path) -> Result<Value> {
    let name = string(args, "name")?;
    let size = args["size"]
        .as_u64()
        .filter(|n| (1..=MAX_SOURCE).contains(n))
        .ok_or_else(|| Error::new("source_size", "Choose a photograph of up to 256 MiB."))?;
    if !name_ok(name) {
        return Err(Error::new(
            "invalid_filename",
            "Choose a photo with a plain filename of up to 220 bytes.",
        ));
    }
    let extension = Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        extension.as_str(),
        "jpg" | "jpeg" | "png" | "tif" | "tiff" | "cr2" | "dng" | "raf"
    ) {
        return Err(Error::new(
            "unsupported_format",
            "Choose a JPEG, PNG, TIFF, CR2, DNG or RAF photograph.",
        ));
    }
    let mut pending = uploads().lock().map_err(|_| invalid())?;
    pending.retain(|_, v| {
        v.try_lock()
            .map_or(true, |u| u.touched.elapsed() < Duration::from_secs(3600))
    });
    if pending.len() >= 8 {
        return Err(Error::new(
            "resource_limit",
            "Finish or cancel an upload before starting another.",
        ));
    }
    let id = token()?;
    let stage = tempfile::Builder::new()
        .prefix(".upload-")
        .tempdir_in(root)
        .map_err(storage)?;
    fs::create_dir(stage.path().join("upload")).map_err(storage)?;
    let upload = Upload {
        stage,
        name: name.into(),
        size,
        touched: Instant::now(),
    };
    fs::File::create_new(source_path(&upload)).map_err(storage)?;
    pending.insert(id.clone(), Arc::new(Mutex::new(upload)));
    Ok(json!({"id":id,"chunkSize":CHUNK}))
}

fn append(upload: &Upload, args: &Value) -> Result<Value> {
    let data = string(args, "data")?;
    if data.len() > CHUNK.div_ceil(3) * 4 {
        return Err(invalid());
    }
    let bytes = STANDARD.decode(data).map_err(|_| invalid())?;
    let offset = args["offset"].as_u64().ok_or_else(invalid)?;
    let end = offset
        .checked_add(bytes.len() as u64)
        .filter(|e| *e <= upload.size)
        .ok_or_else(invalid)?;
    if bytes.is_empty() {
        return Err(invalid());
    }
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(source_path(upload))
        .map_err(storage)?;
    let length = file.metadata().map_err(storage)?.len();
    if offset > length {
        return Err(invalid());
    }
    file.seek(SeekFrom::Start(offset)).map_err(storage)?;
    let overlap = (length - offset).min(bytes.len() as u64) as usize;
    let mut existing = vec![0; overlap];
    file.read_exact(&mut existing).map_err(storage)?;
    if existing != bytes[..overlap] {
        return Err(Error::new(
            "upload_changed",
            "The photograph changed during upload. Choose it again.",
        ));
    }
    file.write_all(&bytes[overlap..]).map_err(storage)?;
    Ok(json!({"offset":end}))
}

fn finish(upload: &Upload, id: &str, dir: &Path, args: &Value, service: &Service) -> Result<Value> {
    let source = source_path(upload);
    if fs::metadata(&source).map_err(storage)?.len() != upload.size {
        return Err(Error::new(
            "upload_incomplete",
            "The photograph is still uploading.",
        ));
    }
    let info = json!({"id":id,"name":upload.name});
    let stage = upload.stage.path();
    let path = document(stage, &info)?;
    if !path.exists() {
        service.execute(
            Command::Open,
            json!({"document":path,"source":source,"interpretation":args["interpretation"]}),
        )?;
    }
    fs::write(stage.join("studio.json"), info.to_string()).map_err(storage)?;
    fs::rename(stage, dir).map_err(storage)?;
    let _ = fs::remove_dir_all(dir.join("upload"));
    project_state(dir, &info)
}

fn opened_review(
    service: &Service,
    sessions: &Sessions,
    path: &Path,
    id: &str,
) -> Result<CallToolResult> {
    let launch = service.review_app_open(ReviewAppOpenRequest {
        document: path.into(),
        review_id: id.into(),
        linked_source: None,
    })?;
    let body = json!(launch.body);
    let _ = crate::history::remember(path, &launch.body);
    Ok(CallToolResult::structured(body).with_meta(Some(sessions.launch_meta(launch)?)))
}

pub fn import_host_file(host_path: Option<&str>, service: &Service) -> Result<CallToolResult> {
    let path = host_path
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| {
            Error::new(
                "file_access",
                "The host did not grant local file access. Choose Upload photo instead.",
            )
        })?;
    let source = fs::File::open(path).map_err(storage)?;
    let size = source.metadata().map_err(storage)?.len();
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(invalid)?;
    let root = root()?;
    let start = begin(&json!({"name":name,"size":size}), &root)?;
    let id = string(&start, "id")?;
    let entry = uploads()
        .lock()
        .map_err(|_| invalid())?
        .remove(id)
        .ok_or_else(invalid)?;
    let upload = entry.lock().map_err(|_| invalid())?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .open(source_path(&upload))
        .map_err(storage)?;
    io::copy(&mut source.take(size + 1), &mut output).map_err(storage)?;
    drop(output);
    Ok(CallToolResult::structured(finish(
        &upload,
        id,
        &root.join(id),
        &Value::Null,
        service,
    )?))
}

pub fn call(args: Value, service: &Service, sessions: &Sessions) -> Result<CallToolResult> {
    let root = root()?;
    let action = string(&args, "action")?;
    if action == "list" {
        let mut projects = Vec::new();
        for entry in fs::read_dir(root).map_err(storage)?.flatten() {
            if valid_id(&entry.file_name().to_string_lossy())
                && let Ok(info) = metadata(&entry.path())
            {
                projects.push((entry.metadata().ok().and_then(|m| m.modified().ok()), info));
            }
        }
        projects.sort_by_key(|p| std::cmp::Reverse(p.0));
        return Ok(CallToolResult::structured(
            json!({"projects":projects.into_iter().map(|p|p.1).collect::<Vec<_>>()}),
        ));
    }
    if action == "begin" {
        return Ok(CallToolResult::structured(begin(&args, &root)?));
    }
    let id = string(&args, "id")?;
    if !valid_id(id) {
        return Err(invalid());
    }
    let dir = root.join(id);
    if action == "cancel" {
        uploads().lock().map_err(|_| invalid())?.remove(id);
        return Ok(CallToolResult::structured(json!({})));
    }
    if action == "append" || (action == "finish" && !dir.exists()) {
        let entry = uploads()
            .lock()
            .map_err(|_| invalid())?
            .get(id)
            .cloned()
            .ok_or_else(|| {
                Error::new(
                    "upload_expired",
                    "Select the photograph again to restart the upload.",
                )
            })?;
        let mut upload = entry.lock().map_err(|_| invalid())?;
        upload.touched = Instant::now();
        let result = if action == "append" {
            append(&upload, &args)?
        } else if dir.exists() {
            project_state(&dir, &metadata(&dir)?)?
        } else {
            finish(&upload, id, &dir, &args, service)?
        };
        if action == "finish" {
            uploads().lock().map_err(|_| invalid())?.remove(id);
        }
        return Ok(CallToolResult::structured(result));
    }
    let info = metadata(&dir)?;
    let path = document(&dir, &info)?;
    let body = match action {
        "finish" | "state" => project_state(&dir, &info)?,
        "preview" => {
            let body=service.execute(Command::Render,json!({"document":path,"revision":string(&args,"revision")?,"long_edge":480,"targets":["preview"]}))?;
            let image = crate::inline_preview(&body["preview"])
                .ok_or_else(|| Error::new("preview_unavailable", "The preview is unavailable."))?;
            return Ok(CallToolResult::success(vec![image]));
        }
        "adjust" => {
            let base = string(&args, "baseline")?;
            let exposure = args["exposure"]
                .as_f64()
                .filter(|v| (-4.0..=4.0).contains(v))
                .ok_or_else(invalid)?;
            let saturation = args["saturation"]
                .as_f64()
                .filter(|v| (0.0..=2.0).contains(v))
                .ok_or_else(invalid)?;
            let mut edits = Vec::new();
            for (kind, params, active) in [
                ("exposure", json!({"ev":exposure}), exposure != 0.0),
                (
                    "saturation",
                    json!({"factor":saturation}),
                    saturation != 1.0,
                ),
            ] {
                if active {
                    edits.push(json!({"action":"insert","node":{"id":format!("studio_{kind}_{}",base.get(..12).ok_or_else(invalid)?),"type":kind,"version":1,"params":params}}));
                }
            }
            if edits.is_empty() {
                return Err(Error::new(
                    "empty_edit",
                    "Change exposure or saturation to make a comparison.",
                ));
            }
            let edit = service.execute(
                Command::Apply,
                json!({"document":path,"base_revision":base,"edits":edits}),
            )?;
            let revision = &edit["revision"]["id"];
            let title = format!("Exposure {exposure:+.2} EV · Saturation {saturation:.2}×");
            service.execute(
                Command::Label,
                json!({"document":path,"revision":revision,"label":title}),
            )?;
            let review=service.execute(Command::ReviewCreate,json!({"document":path,"title":title,"items":[{"baseline_revision":base,"candidate_revision":revision}]}))?;
            return opened_review(service, sessions, &path, string(&review["review"], "id")?);
        }
        "review" => return opened_review(service, sessions, &path, string(&args, "review")?),
        "save" => {
            service.execute(Command::Save,json!({"document":path,"revision":string(&args,"revision")?,"expected_head":string(&args,"expectedHead")?}))?;
            project_state(&dir, &info)?
        }
        "export" => {
            let format = string(&args, "format")?;
            let ext = match format {
                "jpeg" => "jpg",
                "png" => "png",
                "tiff" => "tif",
                _ => return Err(invalid()),
            };
            let revision = string(&args, "revision")?;
            let short = revision
                .get(..8)
                .filter(|v| v.bytes().all(|c| c.is_ascii_hexdigit()))
                .ok_or_else(invalid)?;
            let stem = path.file_stem().and_then(|v| v.to_str()).unwrap_or("Photo");
            let key = token()?;
            let delivery = format!("{stem}-{short}-{}.{ext}", &key[..8]);
            let exports = dir.join("exports");
            fs::create_dir_all(&exports).map_err(storage)?;
            let destination = exports.join(&delivery);
            let receipt = service.execute(
                Command::Export,
                json!({
                    "document": path, "destination": destination, "revision": revision,
                    "format": format, "bit_depth": if format == "tiff" { 16 } else { 8 },
                    "profile": args.get("profile").and_then(Value::as_str).unwrap_or("srgb")
                }),
            )?;
            json!({"delivery":delivery,"path":destination,"filename":format!("{stem}-{}.{}",revision.get(..8).ok_or_else(invalid)?,ext),"size":fs::metadata(destination).map_err(storage)?.len(),"width":receipt["width"],"height":receipt["height"],"digest":receipt["digest"]})
        }
        "download" => {
            let delivery = string(&args, "delivery")?;
            let ext = Path::new(delivery).extension().and_then(|s| s.to_str());
            if delivery.is_empty()
                || delivery.len() > 255
                || delivery.starts_with('.')
                || delivery.contains(['/', '\\'])
                || delivery.chars().any(char::is_control)
                || !matches!(ext, Some("jpg" | "png" | "tif"))
            {
                return Err(invalid());
            }
            let file_path = dir.join("exports").join(delivery);
            if !fs::symlink_metadata(&file_path).map_err(storage)?.is_file() {
                return Err(invalid());
            }
            let mut file = fs::File::open(file_path).map_err(storage)?;
            let size = file.metadata().map_err(storage)?.len();
            let offset = args["offset"]
                .as_u64()
                .filter(|n| *n < size)
                .ok_or_else(invalid)?;
            file.seek(SeekFrom::Start(offset)).map_err(storage)?;
            let mut bytes = vec![0; (size - offset).min(CHUNK as u64) as usize];
            file.read_exact(&mut bytes).map_err(storage)?;
            json!({"data":STANDARD.encode(bytes),"size":size})
        }
        _ => return Err(invalid()),
    };
    Ok(CallToolResult::structured(body))
}
