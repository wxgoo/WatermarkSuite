//! 插件系统：网络下载 / 本机已下载浏览 / 复制到插件目录 / 启用与调用
use crate::common::{ext_of, human_size, no_console, LogFn, Region};
use crate::settings::{plugins_dir, Settings};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    #[serde(default)] pub id: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub version: String,
    #[serde(default)] pub kind: String,
    #[serde(default)] pub category: String,
    #[serde(default)] pub entry: String,
    #[serde(default)] pub description: String,
    #[serde(default)] pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    pub category: String,
    pub description: String,
    pub entry: String,
    pub capabilities: Vec<String>,
    pub dir: String,
    pub enabled: bool,
    pub source: String,
    pub url: String,
    pub sha256: String,
    pub installed_at: String,
}

#[derive(Debug, Clone)]
pub struct LocalCandidate {
    pub path: PathBuf,
    pub size: u64,
    pub modified: String,
    pub hint: String,
}

pub fn installed_dir() -> PathBuf { plugins_dir().join("installed") }
pub fn cache_dir() -> PathBuf { plugins_dir().join("cache") }
pub fn registry_path() -> PathBuf { plugins_dir().join("registry.json") }

pub fn ensure_layout() {
    for p in [plugins_dir(), installed_dir(), cache_dir(), crate::settings::models_dir()] {
        let _ = std::fs::create_dir_all(p);
    }
    let readme = plugins_dir().join("README.txt");
    if !readme.exists() {
        let _ = std::fs::write(&readme, concat!(
            "WatermarkSuite 插件目录\n",
            "========================\n",
            "installed\\  每个插件一个子目录，内含 plugin.toml 清单\n",
            "cache\\      网络下载的原始压缩包缓存\n",
            "registry.json 已安装插件登记表\n",
            "models\\ (位于上级目录) 放置 .onnx / .pth / .pt 等 AI 权重\n\n",
            "plugin.toml 示例：\n",
            "id = \"my-inpaint\"\n",
            "name = \"我的修复插件\"\n",
            "version = \"1.0.0\"\n",
            "kind = \"python\"    # python / binary / model / pack / source\n",
            "category = \"video\" # video / image / pdf / word / ai / convert\n",
            "entry = \"main.py\"\n",
            "description = \"...\"\n",
            "capabilities = [\"video.inpaint\"]\n"
        ));
    }
}

pub fn load_registry() -> Vec<PluginRecord> {
    ensure_layout();
    let Ok(s) = std::fs::read_to_string(registry_path()) else { return vec![] };
    #[derive(Deserialize)]
    struct Wrap { #[serde(default)] plugins: Vec<PluginRecord> }
    serde_json::from_str::<Wrap>(&s).map(|w| w.plugins).unwrap_or_default()
}

pub fn save_registry(records: &[PluginRecord]) {
    ensure_layout();
    #[derive(Serialize)]
    struct Wrap<'a> { plugins: &'a [PluginRecord] }
    let _ = std::fs::write(registry_path(), serde_json::to_string_pretty(&Wrap { plugins: records }).unwrap_or_default());
}

pub fn list_plugins() -> Vec<PluginRecord> {
    let mut reg = load_registry();
    ensure_layout();
    // 扫描 installed 目录，发现未登记但含 plugin.toml 的插件
    if let Ok(entries) = std::fs::read_dir(installed_dir()) {
        for e in entries.flatten() {
            if !e.path().is_dir() { continue; }
            let dir = e.path();
            let id = dir.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
            if reg.iter().any(|r| r.id == id || PathBuf::from(&r.dir) == dir) { continue; }
            if let Some(m) = read_manifest(&dir) {
                reg.push(record_from_manifest(m, &dir, "local", "", ""));
            }
        }
    }
    reg.sort_by(|a, b| a.id.cmp(&b.id));
    reg
}

fn read_manifest(dir: &Path) -> Option<PluginManifest> {
    let p = dir.join("plugin.toml");
    let s = std::fs::read_to_string(p).ok()?;
    toml::from_str::<PluginManifest>(&s).ok()
}

fn record_from_manifest(m: PluginManifest, dir: &Path, source: &str, url: &str, sha256: &str) -> PluginRecord {
    let id = if m.id.is_empty() {
        dir.file_name().and_then(|s| s.to_str()).unwrap_or("plugin").to_string()
    } else { m.id.clone() };
    PluginRecord {
        id: id.clone(),
        name: if m.name.is_empty() { id } else { m.name },
        version: if m.version.is_empty() { "1.0.0".into() } else { m.version },
        kind: if m.kind.is_empty() { "source".into() } else { m.kind },
        category: if m.category.is_empty() { "general".into() } else { m.category },
        description: m.description,
        entry: m.entry,
        capabilities: m.capabilities,
        dir: dir.to_string_lossy().into_owned(),
        enabled: true,
        source: source.into(),
        url: url.into(),
        sha256: sha256.into(),
        installed_at: now_string(),
    }
}

fn now_string() -> String {
    let d = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs();
    chrono::DateTime::from_timestamp(d as i64, 0)
        .map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

fn safe_id(raw: &str) -> String {
    let s: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "plugin".to_string() } else { s }
}

/// 从本机文件或文件夹安装插件：复制到插件目录
pub fn install_from_path(path: &Path, source: &str, url: &str, sha256: &str, log: &LogFn) -> Result<PluginRecord, String> {
    ensure_layout();
    if !path.exists() { return Err("路径不存在".into()); }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("plugin");
    let target = installed_dir().join(safe_id(stem));
    if target.exists() {
        let mut i = 2;
        let mut alt = installed_dir().join(format!("{}_{}", safe_id(stem), i));
        while alt.exists() { i += 1; alt = installed_dir().join(format!("{}_{}", safe_id(stem), i)); }
        std::fs::create_dir_all(&alt).map_err(|e| e.to_string())?;
        return install_into_dir(path, &alt, source, url, sha256, log);
    }
    std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    install_into_dir(path, &target, source, url, sha256, log)
}

fn install_into_dir(path: &Path, target: &Path, source: &str, url: &str, sha256: &str, log: &LogFn) -> Result<PluginRecord, String> {
    let ext = ext_of(path);
    if path.is_dir() {
        copy_dir_recursive(path, target)?;
    } else if ext == "zip" {
        extract_zip(path, target)?;
    } else {
        let name = path.file_name().ok_or("无效文件名")?;
        std::fs::copy(path, target.join(name)).map_err(|e| e.to_string())?;
        // 模型文件放到插件目录，同时可选提示
        if ["onnx", "pth", "pt", "safetensors"].contains(&ext.as_str()) {
            let models = crate::settings::models_dir();
            let _ = std::fs::create_dir_all(&models);
            let _ = std::fs::copy(path, models.join(name));
        }
    }
    // 自动识别入口与清单
    let mut manifest = read_manifest(target).unwrap_or(PluginManifest {
        id: target.file_name().and_then(|s| s.to_str()).unwrap_or("plugin").to_string(),
        name: target.file_name().and_then(|s| s.to_str()).unwrap_or("plugin").to_string(),
        version: "1.0.0".into(),
        kind: guess_kind(target, &ext),
        category: guess_category(target, &ext),
        entry: String::new(),
        description: "从本机或网络导入的插件包".into(),
        capabilities: vec![],
    });
    if manifest.entry.is_empty() { manifest.entry = guess_entry(target); }
    if manifest.kind.is_empty() { manifest.kind = guess_kind(target, &ext); }
    if manifest.category.is_empty() { manifest.category = guess_category(target, &ext); }
    write_manifest(target, &manifest)?;

    let rec = record_from_manifest(manifest, target, source, url, sha256);
    let mut reg = load_registry();
    reg.retain(|r| r.id != rec.id);
    reg.push(rec.clone());
    save_registry(&reg);
    log(format!("插件已复制到插件目录：{} → {}", path.display(), rec.dir));
    Ok(rec)
}

fn guess_kind(dir: &Path, ext: &str) -> String {
    if ["onnx", "pth", "pt", "safetensors"].contains(&ext) { return "model".into(); }
    if ext == "exe" { return "binary".into(); }
    if ext == "json" { return "pack".into(); }
    if let Ok(entries) = std::fs::read_dir(dir) {
        let names: Vec<String> = entries.flatten().filter_map(|e| e.file_name().to_str().map(|s| s.to_string())).collect();
        if names.iter().any(|n| n.ends_with(".exe")) { return "binary".into(); }
        if names.iter().any(|n| n == "requirements.txt" || n.ends_with(".py")) { return "source".into(); }
    }
    "source".into()
}

fn guess_category(dir: &Path, _ext: &str) -> String {
    let joined = dir.to_string_lossy().to_lowercase();
    let cat = if joined.contains("video") { "video" }
    else if joined.contains("pdf") { "pdf" }
    else if joined.contains("word") || joined.contains("docx") { "word" }
    else if joined.contains("image") || joined.contains("lama") { "image" }
    else if joined.contains("convert") { "convert" }
    else { "general" };
    cat.into()
}

fn guess_entry(dir: &Path) -> String {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n == "main.py" || n == "run.py" || n == "plugin.py" || n == "main.exe" || n == "run.exe" {
                return n;
            }
        }
    }
    String::new()
}

fn write_manifest(dir: &Path, m: &PluginManifest) -> Result<(), String> {
    let s = toml::to_string_pretty(m).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("plugin.toml"), s).map_err(|e| e.to_string())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    for e in walkdir::WalkDir::new(src).min_depth(1) {
        let e = e.map_err(|e| e.to_string())?;
        let rel = e.path().strip_prefix(src).map_err(|e| e.to_string())?;
        let target = dst.join(rel);
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        } else {
            if let Some(p) = target.parent() { std::fs::create_dir_all(p).map_err(|e| e.to_string())?; }
            std::fs::copy(e.path(), &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// 安全解压 ZIP（防止 zip-slip 路径穿越）
pub fn extract_zip(zip_path: &Path, dst: &Path) -> Result<(), String> {
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut za = zip::ZipArchive::new(f).map_err(|e| format!("无法读取 ZIP：{}", e))?;
    let root = dst.canonicalize().unwrap_or_else(|_| dst.to_path_buf());
    for i in 0..za.len() {
        let mut e = za.by_index(i).map_err(|e| e.to_string())?;
        let name = e.name().to_string();
        let rel = Path::new(&name);
        if rel.components().any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_))) {
            continue; // 跳过不安全路径
        }
        let target = dst.join(rel);
        let check = if target.exists() { target.canonicalize().unwrap_or_else(|_| target.clone()) } else { target.clone() };
        if !check.starts_with(&root) { continue; }
        if e.is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        } else {
            if let Some(p) = target.parent() { std::fs::create_dir_all(p).map_err(|e| e.to_string())?; }
            let mut out = std::fs::File::create(&target).map_err(|e| e.to_string())?;
            std::io::copy(&mut e, &mut out).map_err(|e| e.to_string())?;
        }
    }
    // GitHub release archive 通常有一层根目录，展平一层便于识别
    if let Ok(entries) = std::fs::read_dir(dst) {
        let dirs: Vec<PathBuf> = entries.flatten().filter(|e| e.path().is_dir())
            .map(|e| e.path()).collect();
        if dirs.len() == 1 {
            let inner = dirs[0].clone();
            if inner.join("plugin.toml").exists() || inner.join("requirements.txt").exists() || inner.join("README.md").exists() {
                if let Ok(sub) = std::fs::read_dir(&inner) {
                    for e in sub.flatten() {
                        let to = dst.join(e.file_name());
                        if !to.exists() { let _ = std::fs::rename(e.path(), to); }
                    }
                }
                let _ = std::fs::remove_dir(&inner);
            }
        }
    }
    Ok(())
}

/// 从网络下载并安装（支持 zip 与单文件，可选 SHA-256 校验）
pub fn install_from_url(url: &str, label: &str, expected_sha256: &str, log: &LogFn) -> Result<PluginRecord, String> {
    ensure_layout();
    let url = url.trim();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("仅支持 http/https 下载地址".into());
    }
    log(format!("正在下载插件：{}", label));
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .user_agent("WatermarkSuiteRust/1.1");
    // 尊重系统代理与 HTTP_PROXY / HTTPS_PROXY 环境变量
    if let Ok(proxy) = std::env::var("HTTPS_PROXY").or_else(|_| std::env::var("https_proxy"))
        .or_else(|_| std::env::var("HTTP_PROXY")) {
        if !proxy.trim().is_empty() {
            if let Ok(p) = reqwest::Proxy::all(proxy.trim()) { builder = builder.proxy(p); }
        }
    }
    let err_chain = |e: &reqwest::Error| {
        let mut msg = format!("{}", e);
        let mut src = std::error::Error::source(e);
        while let Some(s) = src {
            msg.push_str(" | ");
            msg.push_str(&s.to_string());
            src = s.source();
        }
        msg
    };
    let client = builder.build().map_err(|e| e.to_string())?;
    let resp = match client.get(url).send() {
        Ok(r) => r,
        Err(e) => {
            let detail = err_chain(&e);
            // 代理环境若使用自签根证书，宽松校验重试一次并提示风险
            if detail.contains("UnknownIssuer") || detail.contains("InvalidCertificate") {
                log("提示：代理证书不在内置根证书列表，已切换兼容模式重试（仅适用于可信代理网络）".into());
                let mut b2 = reqwest::blocking::Client::builder()
                    .timeout(std::time::Duration::from_secs(180))
                    .danger_accept_invalid_certs(true)
                    .user_agent("WatermarkSuiteRust/1.1");
                if let Ok(proxy) = std::env::var("HTTPS_PROXY").or_else(|_| std::env::var("HTTP_PROXY")) {
                    if let Ok(p) = reqwest::Proxy::all(proxy.trim()) { b2 = b2.proxy(p); }
                }
                let c2 = b2.build().map_err(|x| x.to_string())?;
                c2.get(url).send().map_err(|x| format!("下载失败：{}", err_chain(&x)))?
            } else {
                return Err(format!("下载失败：{}", detail));
            }
        }
    };
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let bytes = resp.bytes().map_err(|e| e.to_string())?;
    if expected_sha256.trim().is_empty() {
        log(format!("已下载 {}", human_size(bytes.len() as u64)));
    } else {
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let hex = format!("{:x}", hasher.finalize());
        if !hex.eq_ignore_ascii_case(expected_sha256.trim()) {
            return Err(format!("SHA-256 校验失败（实际 {}）", hex));
        }
        log("SHA-256 校验通过".into());
    }
    let fname = url.split('?').next().unwrap_or(url).rsplit('/').next().unwrap_or("plugin.zip");
    let fname = if fname.is_empty() { "plugin.zip" } else { fname };
    let ext = ext_of(Path::new(fname));
    let ext = if ext.is_empty() { "zip".to_string() } else { ext };
    let base = if !label.is_empty() && !label.starts_with("http") {
        safe_id(&stem_of(label))
    } else { safe_id(&stem_of(fname)) };
    let cache_file = cache_dir().join(format!("{}.{}", base, ext));
    std::fs::write(&cache_file, &bytes).map_err(|e| e.to_string())?;
    install_from_path(&cache_file, "network", url, expected_sha256, log)
}

fn stem_of(name: &str) -> String {
    Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or(name).to_string()
}

pub fn uninstall(id: &str) -> Result<(), String> {
    let reg = load_registry();
    let Some(rec) = reg.iter().find(|r| r.id == id) else { return Err("插件未安装".into()) };
    let dir = PathBuf::from(&rec.dir);
    if dir.exists() && dir.starts_with(installed_dir()) {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    let mut reg = reg;
    reg.retain(|r| r.id != id);
    save_registry(&reg);
    Ok(())
}

pub fn set_enabled(id: &str, enabled: bool) {
    let mut reg = load_registry();
    if let Some(r) = reg.iter_mut().find(|r| r.id == id) { r.enabled = enabled; }
    save_registry(&reg);
}

/// 扫描本机常见的「已下载插件」候选文件/目录
pub fn scan_local_candidates(extra: &[PathBuf]) -> Vec<LocalCandidate> {
    let mut roots = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE") {
        for sub in ["Downloads", "Desktop", "Documents"] {
            roots.push(PathBuf::from(&home).join(sub));
        }
    } else if let Ok(home) = std::env::var("HOME") {
        roots.push(PathBuf::from(home).join("Downloads"));
    }
    roots.extend_from_slice(extra);
    let mut out = Vec::new();
    let plugin_exts = ["zip", "onnx", "pt", "pth", "safetensors", "exe", "py", "toml", "json"];
    for root in roots {
        if !root.is_dir() { continue; }
        for e in walkdir::WalkDir::new(&root).max_depth(2).into_iter().flatten() {
            let p = e.path();
            if p.starts_with(installed_dir()) || p.starts_with(cache_dir()) { continue; }
            let hint: String;
            if p.is_dir() {
                if !p.join("plugin.toml").exists() { continue; }
                hint = "插件目录(plugin.toml)".into();
            } else {
                let ext = ext_of(p);
                if !plugin_exts.contains(&ext.as_str()) { continue; }
                hint = match ext.as_str() {
                    "zip" => "压缩包", "onnx" | "pt" | "pth" | "safetensors" => "AI 模型权重",
                    "exe" => "可执行插件", "py" => "Python 脚本", "toml" => "插件清单",
                    "json" => "区域/规则包", _ => "插件文件",
                }.into();
            }
            let meta = match std::fs::metadata(p) { Ok(m) => m, Err(_) => continue };
            let modified = meta.modified().ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .and_then(|d| chrono::DateTime::from_timestamp(d.as_secs() as i64, 0))
                .map(|t| t.format("%Y-%m-%d").to_string()).unwrap_or_default();
            out.push(LocalCandidate { path: p.to_path_buf(), size: meta.len(), modified, hint });
            if out.len() >= 200 { return out; }
        }
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified));
    out
}

/// 调用已安装的 AI/外部插件处理视频（如插件声明 video.inpaint 能力）
pub fn run_video_plugin(plugin_id: &str, src: &Path, dst: &Path, regions: &[Region],
                        settings: &Settings, log: &LogFn) -> Option<Result<PathBuf, String>> {
    let reg = list_plugins();
    let chosen = if !plugin_id.is_empty() {
        reg.iter().find(|r| r.id == plugin_id && r.enabled)
    } else if settings.preferred_plugin.is_empty() {
        None
    } else {
        reg.iter().find(|r| r.id == settings.preferred_plugin && r.enabled)
    }?;
    let can_video = chosen.capabilities.iter().any(|c| c.starts_with("video"))
        || chosen.category == "video";
    if !can_video || chosen.entry.is_empty() { return None; }
    let entry = PathBuf::from(&chosen.dir).join(&chosen.entry);
    if !entry.exists() { return Some(Err(format!("插件 {} 入口不存在：{}", chosen.id, entry.display()))); }

    let payload = serde_json::json!({
        "input": src.to_string_lossy(),
        "output": dst.to_string_lossy(),
        "regions": regions,
        "device": settings.video_device,
        "models_dir": settings.models_dir,
        "crf": settings.video_crf,
        "keep_audio": settings.video_keep_audio,
    });
    let arg_json = serde_json::to_string(&payload).unwrap_or_default();
    let result = if chosen.kind == "python" || ext_of(&entry) == "py" {
        let py = crate::video_engine::which("python")
            .or_else(|| crate::video_engine::which("python3"))
            .ok_or("运行 Python 插件需要本机安装 Python").ok()?;
        no_console(std::process::Command::new(py)).arg("-X").arg("utf8")
            .arg(&entry).arg("--job").arg(&arg_json)
            .output().map_err(|e| e.to_string())
    } else {
        no_console(std::process::Command::new(&entry)).arg("--job").arg(&arg_json)
            .output().map_err(|e| e.to_string())
    };
    log(format!("调用插件 {}：{}", chosen.id, chosen.entry));
    Some(match result {
        Ok(o) if o.status.success() => {
            if dst.exists() { Ok(dst.to_path_buf()) }
            else { Err("插件执行完成但未生成输出文件".into()) }
        }
        Ok(o) => Err(format!("插件失败：{}", String::from_utf8_lossy(&o.stderr).chars().take(300).collect::<String>())),
        Err(e) => Err(e),
    })
}
