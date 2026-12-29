//! 统一任务路由与批处理
use crate::common::{ext_of, kind_of, output_path, LogFn, TaskOptions};
use crate::settings::Settings;
use crate::{convert_engine, native, pdf_engine, pdf_tools, video_engine, word_engine};
use std::path::{Path, PathBuf};

pub fn run_batch(files: &[PathBuf], opts: &TaskOptions, settings: &Settings, log: &LogFn) -> Vec<Result<PathBuf, String>> {
    if opts.op == "convert" {
        let fmt = if opts.dest_fmt.is_empty() { "txt".into() } else { opts.dest_fmt.clone() };
        convert_engine::convert_files(files, &fmt, settings, log);
        return files.iter().map(|f| Ok(f.clone())).collect();
    }
    if let Some(interleave) = pdf_tools::is_multi_pdf_tool(opts) {
        let pdfs: Vec<PathBuf> = files.iter().filter(|f| pdf_tools::ext_matches(f)).cloned().collect();
        if pdfs.len() < 2 {
            log("✗ 合并 / 交叉合并至少需要 2 个 PDF 文件".into());
            return vec![Err("合并 / 交叉合并至少需要 2 个 PDF 文件".into())];
        }
        match pdf_tools::merge_pdfs(&pdfs, interleave, settings, log) {
            Ok(p) => {
                log(format!("✓ 合并完成 → {}", p.display()));
                return vec![Ok(p)];
            }
            Err(e) => {
                log(format!("✗ {}", e));
                return vec![Err(e)];
            }
        }
    }
    log(format!("共 {} 个文件，操作：{}", files.len(), opts.op));
    let mut results = Vec::new();
    for (i, src) in files.iter().enumerate() {
        log(format!("[{}/{}] {}", i + 1, files.len(), src.file_name().unwrap_or_default().to_string_lossy()));
        let res = run_one(src, opts, settings, log);
        match &res {
            Ok(dst) => log(format!("  ✓ {} → {}", op_name(&opts.op, src), dst.display())),
            Err(e) => log(format!("  ✗ {}", e)),
        }
        results.push(res);
    }
    let ok = results.iter().filter(|r| r.is_ok()).count();
    log(format!("批处理完成：成功 {} / 失败 {}", ok, results.len() - ok));
    if settings.auto_save_report {
        let _ = save_report(&results, settings);
    }
    results
}

fn op_name(op: &str, src: &Path) -> &'static str {
    match op {
        "pdf" => "PDF智能链", "word" => "Word-7类+扩展", "image" => "图像谐波修复",
        "video" => "视频去水印", "metadata" => "元数据清理", "invisible" => "Layer A",
        "layer-b" => "Layer B", "analyze" | "pdf-analyze" => "PDF分析",
        "tool-box" | "pdf-tool" => "PDF工具箱", "provenance" => "来源标记检查",
        _ => match kind_of(src) {
            "pdf" => "PDF智能链", "word" => "Word-7类+扩展", "image" => "图像谐波修复",
            "video" => "视频去水印", "text" => "文本清理", _ => "通用",
        },
    }
}

pub fn run_one(src: &Path, opts: &TaskOptions, settings: &Settings, log: &LogFn) -> Result<PathBuf, String> {
    let op = if opts.op == "auto" {
        match kind_of(src) {
            "pdf" => "pdf", "word" => "word", "image" => "image",
            "video" => "video", "text" => "invisible", _ => "metadata",
        }
    } else { opts.op.as_str() };

    let result = match op {
        "analyze" | "pdf-analyze" => {
            let hits = pdf_engine::analyze_pdf(src, &opts.keyword_list(settings))?;
            for h in &hits { log("  ".to_string() + h); }
            log(format!("分析完成：发现 {} 个候选", hits.len()));
            Ok(src.to_path_buf())
        }
        "provenance" => {
            let hits = native::scan_provenance(src);
            for h in &hits { log("  ".to_string() + h); }
            log(format!("来源标记检查完成：{} 项", hits.len()));
            Ok(src.to_path_buf())
        }
        "pdf" => pdf_engine::clean_pdf(src, &output_path(src, settings, None),
            if opts.method.is_empty() { &settings.pdf_default_method } else { &opts.method }, opts, settings, log),
        "word" => word_engine::clean_docx(src, opts, settings, log),
        "image" => native::image_clean(src, opts, settings, log),
        "video" => video_engine::video_clean(src, opts, settings, log),
        "invisible" => native::clean_invisible_file(src, settings, log),
        "layer-b" => native::layer_b(src, opts, settings, log),
        "metadata" => {
            let dst = if settings.output_mode == "overwrite" { src.to_path_buf() } else { output_path(src, settings, None) };
            let _ = std::fs::copy(src, &dst);
            native::strip_metadata(&dst, log)?;
            Ok(dst)
        }
        "pdf-tool" | "pdf_tool" => {
            let outs = pdf_tools::run_pdf_tool(src, opts, settings, log)?;
            outs.into_iter().next().ok_or_else(|| "PDF 工具未产生输出".to_string())
        }
        "tool-box" => {
            let dst = output_path(src, settings, None);
            let _ = std::fs::copy(src, &dst);
            native::strip_metadata(&dst, log)?;
            Ok(dst)
        }
        _ => Err(format!("未知操作：{}", op)),
    };
    let out = result?;
    if settings.auto_clean_metadata && op != "metadata" && out.exists() && out != src {
        let _ = native::strip_metadata(&out, log);
    }
    if settings.auto_clean_invisible && op != "invisible" && out.exists() && out != src
        && crate::common::TEXT_EXTS.contains(&ext_of(&out).as_str()) {
        let _ = native::clean_invisible_file(&out, settings, log);
    }
    Ok(out)
}

fn save_report(results: &[Result<PathBuf, String>], _settings: &Settings) -> std::io::Result<()> {
    let p = crate::settings::output_dir().join(format!("report_{}.csv", chrono::Local::now().format("%Y%m%d_%H%M%S")));
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let mut w = csv::Writer::from_path(p)?;
    w.write_record(["状态", "源文件", "输出文件", "说明"])?;
    for r in results {
        match r {
            Ok(dst) => w.write_record(["OK", "", &dst.to_string_lossy(), ""])?,
            Err(e) => w.write_record(["FAIL", "", "", e])?,
        }
    }
    w.flush()
}
