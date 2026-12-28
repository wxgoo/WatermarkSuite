//! 本地 AI 引擎与模型探测（全离线，不弹控制台窗口）
//!
//! 负责：
//! 1. 扫描 models/ 目录下的本地权重（.onnx/.pt/.pth/.safetensors/.gguf）
//! 2. 探测本机 Ollama 服务与已拉取模型
//! 3. 探测本机 OCR 可执行文件
//! 4. 在 auto 模式下给出实际生效的后端，并提供 ollama pull 本地模型下载入口
use crate::common::{no_console, LogFn};
use crate::settings::Settings;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct LocalModel {
    pub name: String,
    pub size: u64,
    pub path: String,
    pub role: String,
}

#[derive(Debug, Clone)]
pub struct LocalAiStatus {
    pub models_dir: String,
    pub models: Vec<LocalModel>,
    pub ollama_reachable: bool,
    pub ollama_models: Vec<String>,
    pub ollama_exe: Option<String>,
    pub tesseract: Option<String>,
    pub paddleocr: Option<String>,
    pub rapidocr: Option<String>,
    pub effective_ocr: String,
    pub effective_detection: String,
}

const WEIGHT_EXTS: &[&str] = &["onnx", "pt", "pth", "safetensors", "gguf", "bin"];
/// Ollama Windows 安装包官方直链（自动跳转到最新 Release）
pub const OLLAMA_SETUP_URL: &str = "https://ollama.com/download/OllamaSetup.exe";

fn human_size(n: u64) -> String {
    if n >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", n as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{} B", n)
    }
}

fn role_of(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.contains("florence") { "视觉检测(Florence-2)" }
    else if n.contains("lama") { "图像修复(LaMA)" }
    else if n.contains("sttn") { "视频修复(STTN)" }
    else if n.contains("rapidocr") || n.contains("ch_ppocr") { "OCR(Rapid/Paddle)" }
    else if n.contains("paddle") { "OCR(PaddleOCR)" }
    else if n.contains("ocr") { "OCR" }
    else if n.contains("yolo") || n.contains("detect") { "目标检测" }
    else { "本地权重" }
}

fn probe_ollama(settings: &Settings) -> (bool, Vec<String>) {
    let base = settings.rewrite_endpoint.trim().trim_end_matches('/');
    if base.is_empty() { return (false, vec![]); }
    let client = match reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_millis(1200))
        .build() {
        Ok(c) => c,
        Err(_) => return (false, vec![]),
    };
    let resp = match client.get(format!("{}/api/tags", base)).send() {
        Ok(r) if r.status().is_success() => r,
        _ => return (false, vec![]),
    };
    let val: serde_json::Value = match resp.json() {
        Ok(v) => v,
        Err(_) => return (false, vec![]),
    };
    let models = val.get("models").and_then(|m| m.as_array())
        .map(|arr| arr.iter().filter_map(|m| m.get("name").and_then(|s| s.as_str()).map(|s| s.to_string()))
            .collect())
        .unwrap_or_default();
    (true, models)
}

fn scan_models(dir: &str) -> Vec<LocalModel> {
    let mut out = Vec::new();
    let root = PathBuf::from(dir);
    if !root.exists() { return out; }
    for entry in walkdir::WalkDir::new(&root).max_depth(3).into_iter().flatten() {
        if !entry.file_type().is_file() { continue; }
        let p = entry.path();
        let ext = crate::common::ext_of(p);
        if !WEIGHT_EXTS.contains(&ext.as_str()) { continue; }
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        out.push(LocalModel {
            role: role_of(&name).into(),
            name,
            size,
            path: p.to_string_lossy().into_owned(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// 探测本地 AI 能力；保证不弹控制台窗口
pub fn probe(settings: &Settings) -> LocalAiStatus {
    let models_dir = if settings.models_dir.trim().is_empty() {
        crate::settings::models_dir().to_string_lossy().into_owned()
    } else {
        settings.models_dir.clone()
    };
    let models = scan_models(&models_dir);
    let (ollama_reachable, ollama_models) = probe_ollama(settings);
    let ollama_exe = crate::video_engine::which("ollama");
    let tesseract = crate::video_engine::which("tesseract");
    let paddleocr = crate::video_engine::which("paddleocr");
    let rapidocr = crate::video_engine::which("rapidocr_onnxruntime");

    let has_paddle_weight = models.iter().any(|m| m.role.contains("Paddle") || m.role.contains("Rapid"));
    let has_florence_weight = models.iter().any(|m| m.role.contains("Florence"));
    let has_ocr_weight = models.iter().any(|m| m.role.contains("OCR"));

    let effective_ocr = match settings.ocr_engine.as_str() {
        "none" => "none".into(),
        "paddleocr" | "rapidocr" | "tesseract" => settings.ocr_engine.clone(),
        _ => {
            if paddleocr.is_some() || has_paddle_weight { "paddleocr / rapidocr（本地）".into() }
            else if tesseract.is_some() { "tesseract（本机）".into() }
            else if has_ocr_weight { "本地 OCR 权重已就绪".into() }
            else { "未安装本地 OCR（当前使用启发式文字检测）".into() }
        }
    };
    let effective_detection = match settings.detection_backend.as_str() {
        "florence2" => if has_florence_weight { "florence2（本地权重）".into() }
            else { "florence2（缺少本地权重，回退启发式）".into() },
        "heuristic" => "heuristic（本地规则）".into(),
        _ => if has_florence_weight { "florence2（本地权重）".into() }
            else { "heuristic（本地规则，无需联网）".into() },
    };

    LocalAiStatus {
        models_dir,
        models,
        ollama_reachable,
        ollama_models,
        ollama_exe,
        tesseract,
        paddleocr,
        rapidocr,
        effective_ocr,
        effective_detection,
    }
}

/// 供界面展示的本地化状态行
pub fn status_lines(s: &LocalAiStatus) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("模型目录：{}（本地权重 {} 个）", s.models_dir, s.models.len()));
    if s.ollama_reachable {
        let models = if s.ollama_models.is_empty() { "尚未拉取模型".into() }
            else { s.ollama_models.join("、") };
        lines.push(format!("Ollama 本地服务：已连接 · 已安装模型：{}", models));
    } else if s.ollama_exe.is_some() {
        lines.push("Ollama 本地服务：未启动（可运行 ollama serve，或点击下方拉取按钮）".into());
    } else {
        lines.push(format!("Ollama 本地服务：未安装（点击下载 Windows 安装包：{}；文本重写将自动导出提示词）", OLLAMA_SETUP_URL));
    }
    lines.push(format!("OCR 实际生效：{}", s.effective_ocr));
    lines.push(format!("检测实际生效：{}", s.effective_detection));
    lines.push("云端后端：已禁用（文件不会上传，全本地处理）".into());
    for m in s.models.iter().take(8) {
        lines.push(format!("  · [{}] {} ({})", m.role, m.name, human_size(m.size)));
    }
    if s.models.len() > 8 {
        lines.push(format!("  · 其余 {} 个模型未展开", s.models.len() - 8));
    }
    lines
}

/// 调用本机 Ollama 拉取模型（模型权重保存在本机，不弹黑窗）
pub fn pull_ollama_model(model: &str, log: &LogFn) -> Result<(), String> {
    let model = model.trim();
    if model.is_empty() { return Err("请先填写重写模型名，例如 qwen2.5:7b".into()); }
    let ollama = crate::video_engine::which("ollama")
        .ok_or_else(|| format!("未在本机找到 ollama.exe，点击下载安装Ollama(免费开源，模型保存在本地)：{}", OLLAMA_SETUP_URL))?;
    log(format!("开始从 Ollama 官方源拉取本地模型：{}（文件仅保存在本机）", model));
    let out = no_console(std::process::Command::new(&ollama))
        .args(["pull", model])
        .output()
        .map_err(|e| format!("启动 ollama pull 失败：{}", e))?;
    if out.status.success() {
        let msg = String::from_utf8_lossy(&out.stdout).trim().to_string();
        log(format!("√ 本地模型 {} 已就绪", model));
        if !msg.is_empty() { log(msg.lines().last().unwrap_or("").to_string()); }
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let err = if err.is_empty() { String::from_utf8_lossy(&out.stdout).trim().to_string() } else { err };
        Err(format!("ollama pull {} 失败：{}", model, if err.is_empty() { "请检查网络与磁盘空间".into() } else { err }))
    }
}
