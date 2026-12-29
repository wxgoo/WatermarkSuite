//! 公共类型与文件工具
use crate::settings::Settings;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub type LogFn = Arc<dyn Fn(String) + Send + Sync>;

/// Windows 下禁止子进程创建控制台窗口，避免启动/自检/处理时黑窗一闪
pub fn no_console(mut cmd: std::process::Command) -> std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub fn make_logger(sender: Option<std::sync::mpsc::Sender<String>>) -> LogFn {
    match sender {
        Some(tx) => Arc::new(move |msg: String| { let _ = tx.send(msg); }),
        None => Arc::new(|msg: String| println!("{}", msg)),
    }
}

pub const VIDEO_EXTS: &[&str] = &["mp4", "avi", "mkv", "mov", "flv", "wmv", "webm", "m4v", "ts", "mpg", "mpeg"];
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff", "gif"];
pub const DOC_EXTS: &[&str] = &["pdf", "docx", "doc", "odt", "rtf", "xlsx", "xls", "pptx", "ppt", "epub", "odp", "ods"];
pub const TEXT_EXTS: &[&str] = &["txt", "md", "html", "htm", "json", "srt", "ass", "csv", "tsv", "xml", "yaml", "yml"];

pub fn ext_of(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn kind_of(p: &Path) -> &'static str {
    let e = ext_of(p);
    if VIDEO_EXTS.contains(&e.as_str()) { "video" }
    else if IMAGE_EXTS.contains(&e.as_str()) { "image" }
    else if e == "pdf" { "pdf" }
    else if e == "docx" { "word" }
    else if TEXT_EXTS.contains(&e.as_str()) { "text" }
    else { "other" }
}

pub fn collect_files(paths: &[PathBuf], recursive: bool, suffix: &str, skip_processed: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_file() {
            if !skip_processed || !p.file_name().and_then(|s| s.to_str()).unwrap_or("").contains(suffix) {
                out.push(p.clone());
            }
        } else if p.is_dir() {
            let walk = walkdir::WalkDir::new(p).max_depth(if recursive { usize::MAX } else { 1 });
            for e in walk.into_iter().flatten() {
                if e.file_type().is_file() {
                    let f = e.into_path();
                    if !skip_processed || !f.file_name().and_then(|s| s.to_str()).unwrap_or("").contains(suffix) {
                        out.push(f);
                    }
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// 计算输出路径：suffix / folder / overwrite
pub fn output_path(src: &Path, settings: &Settings, suffix_override: Option<&str>) -> PathBuf {
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = ext_of(src);
    let suffix = suffix_override.unwrap_or(&settings.output_suffix);
    match settings.output_mode.as_str() {
        "overwrite" => src.to_path_buf(),
        "folder" => {
            let dir = PathBuf::from(&settings.output_dir);
            let name = format!("{}{}.{}", stem, suffix, ext);
            dir.join(name)
        }
        _ => {
            let parent = src.parent().unwrap_or(Path::new("."));
            let name = format!("{}{}.{}", stem, suffix, ext);
            parent.join(name)
        }
    }
}

pub fn backup_file(path: &Path) -> std::io::Result<PathBuf> {
    let mut bak = path.as_os_str().to_os_string();
    bak.push(".bak");
    let bak = PathBuf::from(bak);
    std::fs::copy(path, &bak)?;
    Ok(bak)
}

/// 同步上游 Windows 修复：文件被短暂占用时（WinError 32）重试原子替换
pub fn write_output(_src: &Path, dst: &Path, bytes: &[u8], settings: &Settings) -> std::io::Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if settings.output_mode == "overwrite" && settings.backup_before_overwrite && dst.exists() {
        backup_file(dst)?;
    }
    let mut last_err = None;
    for attempt in 0..4 {
        let mut tmp = dst.as_os_str().to_os_string();
        tmp.push(format!(".ws_tmp_{}", std::process::id()));
        let tmp = PathBuf::from(tmp);
        match std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, dst)) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(30 * (attempt + 1)));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("写入失败")))
}

/// 归一化区域 x0,y0,x1,y1（0..1000）
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Region {
    pub x0: f32, pub y0: f32, pub x1: f32, pub y1: f32,
    #[serde(default)] pub start: f32,
    #[serde(default)] pub end: f32,
}

pub fn parse_regions(s: &str) -> Vec<Region> {
    let mut out = Vec::new();
    for chunk in s.split(';') {
        let parts: Vec<&str> = chunk.split(',').map(|x| x.trim()).collect();
        if parts.len() >= 4 {
            if let (Ok(x0), Ok(y0), Ok(x1), Ok(y1)) = (
                parts[0].parse::<f32>(), parts[1].parse::<f32>(),
                parts[2].parse::<f32>(), parts[3].parse::<f32>()) {
                let start = parts.get(4).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
                let end = parts.get(5).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
                out.push(Region { x0, y0, x1, y1, start, end });
            }
        }
    }
    out
}

pub fn norm_to_abs(r: &Region, w: u32, h: u32) -> (i32, i32, i32, i32) {
    let clamp = |v: f32, max: u32| -> i32 { (v / 1000.0 * max as f32).round().clamp(0.0, max as f32) as i32 };
    let x0 = clamp(r.x0, w); let y0 = clamp(r.y0, h);
    let x1 = clamp(r.x1, w); let y1 = clamp(r.y1, h);
    (x0.min(x1), y0.min(y1), x0.max(x1).max(x0 + 1), y0.max(y1).max(y0 + 1))
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TaskOptions {
    pub op: String,
    pub method: String,
    pub device: String,
    pub rects: String,
    pub template: String,
    pub keywords: String,
    pub dest_fmt: String,
    pub plugin_id: String,
    /// PDF 工具箱：工具名与工具参数（页范围/选项等）
    #[serde(default)]
    pub pdf_tool: String,
    #[serde(default)]
    pub pdf_param: String,
}

impl TaskOptions {
    pub fn keyword_list(&self, settings: &Settings) -> Vec<String> {
        if self.keywords.trim().is_empty() {
            settings.keyword_list()
        } else {
            self.keywords.replace('，', ",").split(',').map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()).collect()
        }
    }

    pub fn regions(&self) -> Vec<Region> {
        if !self.rects.trim().is_empty() {
            return parse_regions(&self.rects);
        }
        if !self.template.trim().is_empty() {
            if let Ok(s) = std::fs::read_to_string(&self.template) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                    if let Some(arr) = v.get("regions").and_then(|x| x.as_array()) {
                        return serde_json::from_value(serde_json::Value::Array(arr.clone())).unwrap_or_default();
                    }
                }
            }
        }
        vec![]
    }
}

pub fn human_size(n: u64) -> String {
    if n < 1024 { format!("{} B", n) }
    else if n < 1024 * 1024 { format!("{:.1} KB", n as f64 / 1024.0) }
    else if n < 1024 * 1024 * 1024 { format!("{:.1} MB", n as f64 / 1048576.0) }
    else { format!("{:.2} GB", n as f64 / 1073741824.0) }
}
