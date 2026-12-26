//! 纯 Rust 格式转换引擎（文本/表格/图片/PDF/DOCX）
use crate::common::{ext_of, human_size, LogFn};
use crate::settings::Settings;
use crate::{pdf_engine, word_engine};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub fn conversion_matrix() -> BTreeMap<String, Vec<String>> {
    let mut m = BTreeMap::new();
    let mut add = |exts: &[&str], dests: &[&str]| {
        for e in exts {
            let v = m.entry(e.to_string()).or_insert_with(Vec::new);
            for d in dests { if !v.contains(&d.to_string()) { v.push(d.to_string()); } }
        }
    };
    add(&["txt", "md", "html", "htm"], &["txt", "md", "html", "pdf", "docx"]);
    add(&["srt", "ass", "xml"], &["txt", "md", "json"]);
    add(&["json"], &["txt", "yaml", "csv"]);
    add(&["yaml", "yml"], &["json", "txt"]);
    add(&["csv", "tsv"], &["csv", "tsv", "json", "md", "html", "txt", "pdf", "docx"]);
    add(&["docx"], &["txt", "md", "html", "pdf"]);
    add(&["pdf"], &["txt", "md", "html", "docx"]);
    add(&["png", "jpg", "jpeg", "bmp", "webp"], &["png", "jpg", "bmp", "webp"]);
    for v in m.values_mut() { v.sort(); }
    m
}

pub fn convert_files(files: &[PathBuf], dest_fmt: &str, settings: &Settings, log: &LogFn) -> (usize, usize, usize) {
    let fmt = dest_fmt.trim_start_matches('.').to_ascii_lowercase();
    log(format!("格式转换：目标 .{} | 同名策略={} | 输出目录={}",
        fmt, settings.convert_on_exists,
        if settings.convert_use_output_dir { &settings.output_dir } else { "源文件目录" }));
    let (mut ok, mut fail, mut skip) = (0, 0, 0);
    for src in files {
        let dst = match target_path(src, &fmt, settings) {
            Some(p) => p,
            None => { skip += 1; log(format!("  {} 已存在，跳过", src.display())); continue; }
        };
        match convert_one(src, &dst, &fmt) {
            Ok(()) => {
                ok += 1;
                log(format!("  [{}] {} → {} ({})", src.file_name().unwrap_or_default().to_string_lossy(),
                    ext_of(src), fmt, human_size(std::fs::metadata(&dst).map(|m| m.len()).unwrap_or(0))));
                if settings.convert_delete_source {
                    let _ = std::fs::remove_file(src);
                }
            }
            Err(e) => { fail += 1; log(format!("  [{}] {} 失败：{}", src.file_name().unwrap_or_default().to_string_lossy(), ext_of(src), e)); }
        }
    }
    log(format!("格式转换完成：成功 {} / 失败 {} / 跳过 {}", ok, fail, skip));
    (ok, fail, skip)
}

fn target_path(src: &Path, fmt: &str, settings: &Settings) -> Option<PathBuf> {
    let dir = if settings.convert_use_output_dir { PathBuf::from(&settings.output_dir) }
        else { src.parent().unwrap_or(Path::new(".")).to_path_buf() };
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let mut dst = dir.join(format!("{}.{}", stem, fmt));
    if dst == src { return None; }
    match settings.convert_on_exists.as_str() {
        "overwrite" => Some(dst),
        "rename" => {
            let mut i = 1;
            while dst.exists() {
                dst = dir.join(format!("{}_{}.{}", stem, i, fmt));
                i += 1;
            }
            Some(dst)
        }
        _ => if dst.exists() { None } else { Some(dst) },
    }
}

fn convert_one(src: &Path, dst: &Path, fmt: &str) -> Result<(), String> {
    let ext = ext_of(src);
    if let Some(p) = dst.parent() { let _ = std::fs::create_dir_all(p); }
    let data: Vec<u8> = match (ext.as_str(), fmt) {
        // 图片互转
        ("png" | "jpg" | "jpeg" | "bmp" | "webp", "png" | "jpg" | "jpeg" | "bmp" | "webp") => {
            let img = image::open(src).map_err(|e| e.to_string())?;
            let mut buf = std::io::Cursor::new(Vec::new());
            let out = match fmt {
                "png" => img.write_to(&mut buf, image::ImageFormat::Png),
                "jpg" | "jpeg" => img.to_rgb8().write_to(&mut buf, image::ImageFormat::Jpeg),
                "bmp" => img.write_to(&mut buf, image::ImageFormat::Bmp),
                "webp" => img.write_to(&mut buf, image::ImageFormat::WebP),
                _ => unreachable!(),
            };
            out.map_err(|e| e.to_string())?;
            buf.into_inner()
        }
        // DOCX 导出
        ("docx", "txt" | "md" | "html") => word_engine::docx_to_plain(src, fmt)?.into_bytes(),
        ("docx", "pdf") => {
            let text = word_engine::docx_to_plain(src, "txt")?;
            let lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
            pdf_engine::write_simple_pdf(&lines, dst)?;
            return Ok(());
        }
        // PDF 导出文本
        ("pdf", "txt" | "md" | "html") => {
            let text = pdf_engine::pdf_to_text(src)?;
            if fmt == "html" {
                format!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body><pre>{}</pre></body></html>",
                    text.replace('&', "&amp;").replace('<', "&lt;")).into_bytes()
            } else { text.into_bytes() }
        }
        ("pdf", "docx") => {
            let text = pdf_engine::pdf_to_text(src)?;
            return text_to_docx(&text, dst);
        }
        // Markdown / HTML 富文本转换（保留内嵌图片与排版）
        ("md" | "html" | "htm", "html" | "docx" | "pdf" | "json" | "txt" | "md") => {
            let raw = std::fs::read_to_string(src).map_err(|e| e.to_string())?;
            let md_text = if ext == "html" || ext == "htm" {
                crate::md_render::html_to_md_like(&raw)
            } else { raw };
            let doc = crate::md_render::parse(&md_text, src.parent().unwrap_or(Path::new(".")));
            match fmt {
                "html" => doc.to_html().into_bytes(),
                "docx" => return doc.to_docx(dst),
                "pdf" => return doc.to_pdf(dst),
                "json" => doc.to_json(&src.file_name().unwrap_or_default().to_string_lossy()).into_bytes(),
                _ => doc.to_plain().into_bytes(),
            }
        }
        // 文本类
        ("txt" | "srt" | "ass" | "xml", "txt" | "md" | "html" | "json" | "pdf" | "docx") => {
            let raw = std::fs::read_to_string(src).map_err(|e| e.to_string())?;
            let plain = if ext == "html" || ext == "htm" || ext == "xml" {
                let re = Regex::new(r"(?s)<[^>]+>").unwrap();
                re.replace_all(&raw, "\n").into_owned()
            } else if ext == "srt" || ext == "ass" {
                strip_subtitle_format(&raw)
            } else { raw.clone() };
            match fmt {
                "json" => serde_json::to_string_pretty(&serde_json::json!({"source": src.file_name().unwrap_or_default(), "text": plain}))
                    .map_err(|e| e.to_string())?.into_bytes(),
                "html" => format!("<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body><pre>{}</pre></body></html>",
                    plain.replace('&', "&amp;").replace('<', "&lt;")).into_bytes(),
                "pdf" => { pdf_engine::write_simple_pdf(&plain.lines().map(|s| s.to_string()).collect::<Vec<_>>(), dst)?; return Ok(()); }
                "docx" => return text_to_docx(&plain, dst),
                _ => plain.into_bytes(),
            }
        }
        // 表格类
        ("csv" | "tsv", "csv" | "tsv" | "json" | "md" | "html" | "txt" | "pdf" | "docx") => {
            let delim = if ext == "tsv" { b'\t' } else { b',' };
            let mut rdr = csv::ReaderBuilder::new().delimiter(delim).flexible(true).from_path(src)
                .map_err(|e| e.to_string())?;
            let mut rows: Vec<Vec<String>> = Vec::new();
            for r in rdr.records() {
                if let Ok(rec) = r { rows.push(rec.iter().map(|s| s.to_string()).collect()); }
            }
            match fmt {
                "json" => serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?.into_bytes(),
                "csv" | "tsv" => {
                    let mut w = csv::WriterBuilder::new().delimiter(if fmt == "tsv" { b'\t' } else { b',' })
                        .from_writer(Vec::new());
                    for r in &rows { w.write_record(r).map_err(|e| e.to_string())?; }
                    w.into_inner().map_err(|e| e.to_string())?
                }
                "md" | "txt" => {
                    let mut s = String::new();
                    for (i, r) in rows.iter().enumerate() {
                        s.push_str(&r.join(" | "));
                        s.push('\n');
                        if i == 0 && fmt == "md" { s.push_str(&vec!["---"; r.len()].join(" | ")); s.push('\n'); }
                    }
                    s.into_bytes()
                }
                "html" => {
                    let mut s = String::from("<table>");
                    for r in &rows {
                        s.push_str("<tr>");
                        for c in r { s.push_str(&format!("<td>{}</td>", c.replace('<', "&lt;"))); }
                        s.push_str("</tr>");
                    }
                    s.push_str("</table>");
                    s.into_bytes()
                }
                "pdf" => {
                    let lines: Vec<String> = rows.iter().map(|r| r.join(" | ")).collect();
                    pdf_engine::write_simple_pdf(&lines, dst)?;
                    return Ok(());
                }
                "docx" => return text_to_docx(&rows.iter().map(|r| r.join(" | ")).collect::<Vec<_>>().join("\n"), dst),
                _ => unreachable!(),
            }
        }
        ("json", "txt" | "yaml" | "csv") => {
            let raw = std::fs::read_to_string(src).map_err(|e| e.to_string())?;
            let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            match fmt {
                "csv" => {
                    let mut s = String::new();
                    if let Some(arr) = v.as_array() {
                        for item in arr {
                            let vals: Vec<String> = match item {
                                serde_json::Value::Object(map) => map.values().map(|x| x.to_string()).collect(),
                                other => vec![other.to_string()],
                            };
                            s.push_str(&vals.join(",")); s.push('\n');
                        }
                    }
                    s.into_bytes()
                }
                "yaml" => json_to_yaml(&v, 0).into_bytes(),
                _ => raw.into_bytes(),
            }
        }
        ("yaml" | "yml", "json" | "txt") => {
            let raw = std::fs::read_to_string(src).map_err(|e| e.to_string())?;
            let mut obj = serde_json::Map::new();
            for line in raw.lines() {
                if let Some((k, val)) = line.split_once(':') {
                    let k = k.trim();
                    let val = val.trim();
                    if k.is_empty() { continue; }
                    let jv = val.parse::<f64>().ok().map(|n| serde_json::json!(n))
                        .or_else(|| if val == "true" || val == "false" { Some(serde_json::json!(val == "true")) } else { None })
                        .unwrap_or_else(|| serde_json::json!(val));
                    obj.insert(k.to_string(), jv);
                }
            }
            if fmt == "json" { serde_json::to_string_pretty(&obj).map_err(|e| e.to_string())?.into_bytes() }
            else { raw.into_bytes() }
        }
        _ => return Err(format!("暂不支持 .{} → .{} 的直接转换（可在设置中安装扩展插件）", ext, fmt)),
    };
    std::fs::write(dst, data).map_err(|e| e.to_string())
}

fn strip_subtitle_format(raw: &str) -> String {
    let re = Regex::new(r"(?m)^\s*\d+\s*$|^\s*\d\d:\d\d:\d\d[,.]\d\d\d\s*-->\s*\d\d:\d\d:\d\d[,.]\d\d\d.*$|^\s*\[.*\]\s*$|^\s*Dialogue:.*$").unwrap();
    re.replace_all(raw, "").into_owned()
}

fn json_to_yaml(v: &serde_json::Value, indent: usize) -> String {
    let pad = " ".repeat(indent);
    match v {
        serde_json::Value::Object(map) => map.iter().map(|(k, val)| {
            if val.is_object() || val.is_array() { format!("{}{}:\n{}", pad, k, json_to_yaml(val, indent + 2)) }
            else { format!("{}{}: {}\n", pad, k, val.as_str().unwrap_or(&val.to_string())) }
        }).collect(),
        serde_json::Value::Array(arr) => arr.iter().map(|item| format!("{}- {}\n", pad,
            item.as_str().unwrap_or(&item.to_string()))).collect(),
        other => format!("{}{}\n", pad, other.as_str().unwrap_or(&other.to_string())),
    }
}

fn text_to_docx(text: &str, dst: &Path) -> Result<(), String> {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let body: String = text.lines().map(|l| format!("<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", esc(l))).collect();
    let document = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>{}<w:sectPr/></w:body></w:document>", body);
    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>";
    let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>";
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (n, d) in [("[Content_Types].xml", content_types), ("_rels/.rels", rels), ("word/document.xml", document.as_str())] {
            zw.start_file(n, o).map_err(|e| e.to_string())?;
            std::io::Write::write_all(&mut zw, d.as_bytes()).map_err(|e| e.to_string())?;
        }
        zw.finish().map_err(|e| e.to_string())?;
    }
    std::fs::write(dst, buf.into_inner()).map_err(|e| e.to_string())
}
