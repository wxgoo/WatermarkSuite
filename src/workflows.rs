//! B 档「我的工作流」：保存并复用多步骤任务链，按文件串行执行
use crate::common::{collect_files, LogFn, TaskOptions};
use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Workflow {
    pub name: String,
    pub steps: Vec<TaskOptions>,
}

impl Default for Workflow {
    fn default() -> Self { Self { name: String::new(), steps: vec![] } }
}

pub fn dir() -> PathBuf {
    crate::settings::config_dir().join("workflows")
}

fn index_path() -> PathBuf {
    dir().join("workflows.json")
}

/// 内置预设工作流（首次使用时自动写入）
pub fn builtin() -> Vec<Workflow> {
    vec![
        Workflow {
            name: "PDF 去水印 → 清元数据 → 压缩优化".into(),
            steps: vec![
                TaskOptions { op: "pdf".into(), method: "auto".into(), ..Default::default() },
                TaskOptions { op: "metadata".into(), ..Default::default() },
                TaskOptions { op: "pdf-tool".into(), pdf_tool: "compress".into(), pdf_param: "dpi=150,quality=75".into(), ..Default::default() },
            ],
        },
        Workflow {
            name: "扫描件清理 → 去除彩色笔迹".into(),
            steps: vec![
                TaskOptions { op: "pdf-tool".into(), pdf_tool: "scan-clean".into(), pdf_param: "background,showthrough,crop,deskew".into(), ..Default::default() },
                TaskOptions { op: "pdf-tool".into(), pdf_tool: "colored-handwriting".into(), pdf_param: "red,tol=45,protect-text".into(), ..Default::default() },
            ],
        },
        Workflow {
            name: "PDF 去水印 → 转 Markdown".into(),
            steps: vec![
                TaskOptions { op: "pdf".into(), method: "auto".into(), ..Default::default() },
                TaskOptions { op: "convert".into(), dest_fmt: "md".into(), ..Default::default() },
            ],
        },
    ]
}

pub fn list() -> Vec<Workflow> {
    let p = index_path();
    if !p.exists() {
        let defs = builtin();
        let _ = save_all(&defs);
        return defs;
    }
    match std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str::<Vec<Workflow>>(&s).ok()) {
        Some(v) => v,
        None => builtin(),
    }
}

pub fn save_all(list: &[Workflow]) -> Result<(), String> {
    let p = index_path();
    if let Some(parent) = p.parent() { std::fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
    let text = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
    std::fs::write(p, text).map_err(|e| e.to_string())
}

pub fn save(w: Workflow) -> Result<(), String> {
    if w.name.trim().is_empty() || w.steps.is_empty() {
        return Err("工作流名称和步骤不能为空".into());
    }
    let mut all = list();
    all.retain(|x| x.name != w.name);
    all.push(w);
    save_all(&all)
}

pub fn delete(name: &str) -> Result<(), String> {
    let mut all = list();
    all.retain(|x| x.name != name);
    save_all(&all)
}

pub fn step_summary(step: &TaskOptions) -> String {
    match step.op.as_str() {
        "pdf-tool" | "pdf_tool" => {
            let t = if !step.pdf_tool.is_empty() { step.pdf_tool.as_str() } else { step.method.as_str() };
            format!("PDF工具箱/{}", crate::pdf_tools::tool_label(t))
        }
        "convert" => format!("格式转换 → .{}", if step.dest_fmt.is_empty() { "txt" } else { &step.dest_fmt }),
        "pdf" => format!("PDF 去水印({})", if step.method.is_empty() { "auto" } else { &step.method }),
        "word" => "Word 水印清理".into(),
        "image" => "图像去水印".into(),
        "video" => "视频去水印".into(),
        "metadata" => "元数据清理".into(),
        "invisible" => "隐形字符清理".into(),
        "layer-b" => "Layer B 文本重写".into(),
        "analyze" | "pdf-analyze" => "PDF 水印分析".into(),
        other => other.into(),
    }
}

/// 对队列文件依次执行工作流中的每一步，前一步输出作为下一步输入
pub fn run(files: &[PathBuf], w: &Workflow, settings: &Settings, log: &LogFn, on_step: &dyn Fn(String)) -> Vec<Result<PathBuf, String>> {
    log(format!("执行工作流「{}」：{} 个文件 × {} 个步骤", w.name, files.len(), w.steps.len()));
    let mut results = Vec::new();
    for (i, src) in files.iter().enumerate() {
        log(format!("[{}/{}] {}", i + 1, files.len(), src.file_name().unwrap_or_default().to_string_lossy()));
        let mut cur = src.clone();
        let mut err: Option<String> = None;
        for (si, step) in w.steps.iter().enumerate() {
            on_step(format!("工作流「{}」第 {}/{} 步：{}", w.name, si + 1, w.steps.len(), step_summary(step)));
            log(format!("  步骤 {}/{} → {}", si + 1, w.steps.len(), step_summary(step)));
            match crate::pipeline::run_one(&cur, step, settings, log) {
                Ok(out) => {
                    if out != cur { log(format!("    ✓ {}", out.display())); }
                    cur = out;
                }
                Err(e) => {
                    log(format!("    ✗ {}", e));
                    err = Some(e);
                    break;
                }
            }
        }
        match err {
            Some(e) => results.push(Err(e)),
            None => results.push(Ok(cur)),
        }
    }
    let ok = results.iter().filter(|r| r.is_ok()).count();
    log(format!("工作流「{}」完成：成功 {} / 失败 {}", w.name, ok, results.len() - ok));
    results
}

/// 供 CLI 按名称查找工作流
pub fn find(name: &str) -> Option<Workflow> {
    list().into_iter().find(|w| w.name == name)
}

pub fn resolve_files(paths: &[PathBuf], settings: &Settings) -> Vec<PathBuf> {
    collect_files(paths, settings.recursive, &settings.output_suffix, settings.skip_processed)
}

pub fn is_workflow_file(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("json")).unwrap_or(false)
        && p.file_name().and_then(|s| s.to_str()).map(|s| s.contains("workflow")).unwrap_or(false)
}
