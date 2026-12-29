//! 纯 Rust 原生引擎：隐形字符、图像修复、元数据/AI来源标记、文本重写
use crate::common::{ext_of, norm_to_abs, output_path, write_output, LogFn, Region, TaskOptions};
use crate::settings::Settings;
use image::{GenericImageView, ImageBuffer, Rgba, RgbaImage};
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Layer A：隐形 Unicode 载体清理
// ---------------------------------------------------------------------------
#[derive(Debug, Clone, Default)]
pub struct InvisibleReport {
    pub zero_width: usize,
    pub bidi: usize,
    pub space: usize,
    pub variation: usize,
    pub private_use: usize,
    pub noncharacter: usize,
    pub bom_preserved: bool,
}

impl InvisibleReport {
    pub fn total(&self) -> usize {
        self.zero_width + self.bidi + self.space + self.variation + self.private_use + self.noncharacter
    }
    pub fn summary(&self) -> String {
        format!("零宽字符×{}, 双向控制×{}, 异形空格×{}, 变体选择×{}, 私用区×{}, 非字符×{}, 开头BOM保留={}",
            self.zero_width, self.bidi, self.space, self.variation, self.private_use,
            self.noncharacter, self.bom_preserved)
    }
}

/// 同步上游 v0.6.0/v0.7.0：扩展 Default_Ignorable 与 66 个 noncharacters，
/// 保留特定文字系统的合法布局控制符（ZWNJ/ZWJ: U+200C/U+200D）。
pub fn is_invisible(c: char) -> Option<&'static str> {
    let u = c as u32;
    match u {
        0x200B | 0x200E | 0x200F | 0x2060..=0x206F | 0xFEFF => Some("zero_width"),
        0x034F | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180E | 0x3164 | 0xFFA0 | 0xFFF0..=0xFFF8 => Some("zero_width"),
        0x202A..=0x202E | 0x061C => Some("bidi"),
        0x00A0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 => Some("space"),
        0xFE00..=0xFE0F | 0xE0100..=0xE01EF => Some("variation"),
        0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x100000..=0x10FFFD => Some("private_use"),
        0xFDD0..=0xFDEF => Some("noncharacter"),
        // 每个 Unicode 平面末尾的两个非字符（U+FFFE/U+FFFF 等，共 66 个）
        n if (n & 0xFFFE) == 0xFFFE && n <= 0x10FFFF => Some("noncharacter"),
        _ => None,
    }
}

pub fn clean_invisible_text(text: &str) -> (String, InvisibleReport) {
    let mut rep = InvisibleReport::default();
    let mut out = String::with_capacity(text.len());
    for (idx, c) in text.chars().enumerate() {
        // 上游修复：文本开头的 UTF-8 BOM 是编码签名，清理时保留
        if idx == 0 && c == '\u{FEFF}' {
            out.push(c);
            rep.bom_preserved = true;
            continue;
        }
        match is_invisible(c) {
            Some("zero_width") => rep.zero_width += 1,
            Some("bidi") => rep.bidi += 1,
            Some("space") => { rep.space += 1; out.push(' '); }
            Some("variation") => rep.variation += 1,
            Some("private_use") => rep.private_use += 1,
            Some("noncharacter") => rep.noncharacter += 1,
            _ => out.push(c),
        }
    }
    (out, rep)
}

pub fn clean_invisible_file(src: &Path, settings: &Settings, log: &LogFn) -> Result<PathBuf, String> {
    let ext = ext_of(src);
    if !crate::common::TEXT_EXTS.contains(&ext.as_str()) {
        return Err(format!("不支持的文本类型：.{}", ext));
    }
    let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
    let (text, had_bom) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        Some(rest) => (String::from_utf8_lossy(rest).into_owned(), true),
        None => (String::from_utf8_lossy(&bytes).into_owned(), false),
    };
    let (cleaned, mut rep) = clean_invisible_text(&text);
    rep.bom_preserved = had_bom;
    let mut final_bytes = Vec::with_capacity(cleaned.len() + 3);
    if had_bom { final_bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]); }
    final_bytes.extend_from_slice(cleaned.as_bytes());
    let dst = output_path(src, settings, None);
    write_output(src, &dst, &final_bytes, settings).map_err(|e| e.to_string())?;
    log(format!("Layer A: 移除隐形载体×{}（{}）", rep.total(), rep.summary()));
    Ok(dst)
}

// ---------------------------------------------------------------------------
// 图像：区域谐波修复 + 颜色/浅灰阈值修复
// ---------------------------------------------------------------------------
pub fn image_clean(src: &Path, opts: &TaskOptions, settings: &Settings, log: &LogFn) -> Result<PathBuf, String> {
    let img = image::open(src).map_err(|e| format!("无法打开图片：{}", e))?;
    let (mut w, mut h) = img.dimensions();
    let max_dim = settings.image_max_dim;
    let mut base = if max_dim > 0 && w.max(h) > max_dim as u32 {
        let scale = max_dim as f32 / w.max(h) as f32;
        w = (w as f32 * scale).round() as u32;
        h = (h as f32 * scale).round() as u32;
        log(format!("图片缩放至 {}×{}", w, h));
        img.resize(w, h, image::imageops::FilterType::Lanczos3).to_rgba8()
    } else {
        img.to_rgba8()
    };

    let method = if opts.method.is_empty() { settings.image_method.clone() } else { opts.method.clone() };
    let regions = opts.regions();
    let mut mask = vec![false; (w * h) as usize];
    let threshold = settings.image_threshold as u8;
    let mut color_px = 0usize;
    let mut gray_px = 0usize;

    let want_color = method == "color" || method == "auto" || method == "opencv" || method == "lama";
    let want_gray = method == "gray" || method == "auto";
    if want_color || want_gray {
        for (x, y, p) in base.enumerate_pixels() {
            let Rgba([r, g, b, _]) = *p;
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            let sat = mx - mn;
            let idx = y as usize * w as usize + x as usize;
            if want_color && sat > 28 && mx > threshold.saturating_sub(30) {
                mask[idx] = true;
                color_px += 1;
            } else if want_gray && sat < 24 && mn >= threshold {
                mask[idx] = true;
                gray_px += 1;
            }
        }
    }
    for r in &regions {
        let (x0, y0, x1, y1) = norm_to_abs(r, w, h);
        for y in y0..y1 {
            for x in x0..x1 {
                mask[(y as usize * w as usize + x as usize)] = true;
            }
        }
    }
    if mask.iter().all(|&m| !m) {
        log("未检测到可修复水印像素，输出原图副本".into());
    } else {
        // 膨胀 1 像素覆盖抗锯齿边缘
        let original = mask.clone();
        for y in 1..h as usize - 1 {
            for x in 1..w as usize - 1 {
                let idx = y * w as usize + x;
                if original[idx.saturating_sub(1)] || original[idx + 1]
                    || original[idx.saturating_sub(w as usize)] || original[idx + w as usize] {
                    mask[idx] = true;
                }
            }
        }
        let passes = if settings.image_double_pass { 2 } else { 1 };
        for _ in 0..passes {
            harmonic_inpaint(&mut base, &mask, 60);
        }
        log(format!("区域×{}；彩色水印像素×{}；浅灰水印像素×{}；掩码像素×{}",
            regions.len(), color_px, gray_px, mask.iter().filter(|&&m| m).count()));
    }

    let dst = output_path(src, settings, None);
    let ext = ext_of(&dst);
    let out = match ext.as_str() {
        "jpg" | "jpeg" => image::DynamicImage::ImageRgba8(base).to_rgb8().save(&dst),
        _ => base.save(&dst),
    };
    out.map_err(|e| format!("保存图片失败：{}", e))?;
    if settings.auto_clean_metadata {
        let _ = strip_metadata(&dst, log);
    }
    Ok(dst)
}

/// 多尺度谐波扩散修复（纯 Rust，无外部依赖）
fn harmonic_inpaint(img: &mut RgbaImage, mask: &[bool], iterations: usize) {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let mut buf = img.as_raw().clone();
    // 粗尺度先填补大区域，再回到原尺度细化
    let scales: Vec<f32> = if w * h > 400_000 { vec![0.25, 1.0] } else { vec![1.0] };
    for scale in scales {
        let sw = (w as f32 * scale).round().max(2.0) as usize;
        let sh = (h as f32 * scale).round().max(2.0) as usize;
        let mut smask = vec![false; sw * sh];
        let mut sbuf = vec![0u8; sw * sh * 4];
        for y in 0..sh {
            let sy = ((y as f32 / sh as f32) * h as f32).min((h - 1) as f32) as usize;
            for x in 0..sw {
                let sx = ((x as f32 / sw as f32) * w as f32).min((w - 1) as f32) as usize;
                let di = (y * sw + x) * 4;
                let si = (sy * w + sx) * 4;
                sbuf[di..di + 4].copy_from_slice(&buf[si..si + 4]);
                smask[y * sw + x] = mask[sy * w + sx]
                    || (scale < 1.0 && mask.get(sy.saturating_sub(1) * w + sx.saturating_sub(1)).copied().unwrap_or(false));
            }
        }
        for _ in 0..iterations {
            let mut changed = false;
            for y in 1..sh - 1 {
                for x in 1..sw - 1 {
                    let idx = y * sw + x;
                    if !smask[idx] { continue; }
                    let mut acc = [0f64; 3];
                    let mut cnt = 0f64;
                    for (dx, dy, wt) in [(-1isize, 0isize, 1.0), (1, 0, 1.0), (0, -1, 1.0), (0, 1, 1.0),
                                         (-1, -1, 0.5), (1, -1, 0.5), (-1, 1, 0.5), (1, 1, 0.5)] {
                        let nx = x as isize + dx;
                        let ny = y as isize + dy;
                        if nx < 0 || ny < 0 || nx >= sw as isize || ny >= sh as isize { continue; }
                        let ni = ny as usize * sw + nx as usize;
                        if smask[ni] { continue; }
                        let p = ni * 4;
                        acc[0] += sbuf[p] as f64 * wt;
                        acc[1] += sbuf[p + 1] as f64 * wt;
                        acc[2] += sbuf[p + 2] as f64 * wt;
                        cnt += wt;
                    }
                    if cnt > 0.0 {
                        let p = idx * 4;
                        sbuf[p] = (acc[0] / cnt) as u8;
                        sbuf[p + 1] = (acc[1] / cnt) as u8;
                        sbuf[p + 2] = (acc[2] / cnt) as u8;
                        sbuf[p + 3] = 255;
                        smask[idx] = false;
                        changed = true;
                    }
                }
            }
            if !changed { break; }
        }
        if scale < 1.0 {
            // 将粗尺度结果作为初值回写到原尺度（双线性）
            for y in 0..h {
                let fy = y as f32 / h as f32 * (sh - 1) as f32;
                let y0 = fy.floor() as usize; let y1 = (y0 + 1).min(sh - 1);
                let wy = fy - y0 as f32;
                for x in 0..w {
                    if !mask[y * w + x] { continue; }
                    let fx = x as f32 / w as f32 * (sw - 1) as f32;
                    let x0 = fx.floor() as usize; let x1 = (x0 + 1).min(sw - 1);
                    let wx = fx - x0 as f32;
                    let p = (y * w + x) * 4;
                    for c in 0..3 {
                        let v = sbuf[(y0 * sw + x0) * 4 + c] as f32 * (1.0 - wy) * (1.0 - wx)
                            + sbuf[(y0 * sw + x1) * 4 + c] as f32 * (1.0 - wy) * wx
                            + sbuf[(y1 * sw + x0) * 4 + c] as f32 * wy * (1.0 - wx)
                            + sbuf[(y1 * sw + x1) * 4 + c] as f32 * wy * wx;
                        buf[p + c] = v.round() as u8;
                    }
                    buf[p + 3] = 255;
                }
            }
        } else {
            buf = sbuf;
        }
    }
    *img = ImageBuffer::from_raw(w as u32, h as u32, buf).unwrap();
}

// ---------------------------------------------------------------------------
// 元数据 / AI 来源标记扫描与清理
// ---------------------------------------------------------------------------
pub fn scan_provenance(src: &Path) -> Vec<String> {
    let ext = ext_of(src);
    let mut found = Vec::new();
    let Ok(bytes) = std::fs::read(src) else { return found; };
    match ext.as_str() {
        "png" => {
            for tag in [b"tEXt".as_slice(), b"iTXt".as_slice(), b"zTXt".as_slice(), b"eXIf".as_slice(), b"caNv".as_slice()] {
                if find_chunk(&bytes, tag) { found.push(format!("PNG chunk: {}", String::from_utf8_lossy(tag))); }
            }
            for kw in [b"c2pa".as_slice(), b"jumb".as_slice(), b"AI".as_slice(), b"Adobe".as_slice(), b"Stable Diffusion".as_slice(), b"DALL-E".as_slice(), b" generative".as_slice()] {
                if contains_ci(&bytes, kw) { found.push(format!("PNG 文本标记: {}", String::from_utf8_lossy(kw))); }
            }
        }
        "jpg" | "jpeg" => {
            for (name, marker) in [("EXIF/XMP (APP1)", 0xE1u8), ("C2PA/JUMBF (APP11)", 0xEB),
                                   ("IPTC/Photoshop (APP13)", 0xED), ("COM 注释", 0xFE)] {
                if find_jpeg_marker(&bytes, marker) { found.push(name.into()); }
            }
            for kw in [b"c2pa".as_slice(), b"jumb".as_slice(), b"Adobe".as_slice(), b"Stable Diffusion".as_slice(), b"DALL-E".as_slice(), b"Midjourney".as_slice()] {
                if contains_ci(&bytes, kw) { found.push(format!("JPEG 标记: {}", String::from_utf8_lossy(kw))); }
            }
        }
        "docx" => {
            if let Ok(f) = std::fs::File::open(src) {
                if let Ok(mut z) = zip::ZipArchive::new(f) {
                    for i in 0..z.len() {
                        if let Ok(e) = z.by_index(i) {
                            let n = e.name().to_string();
                            if n.starts_with("docProps/") || n.starts_with("customXml/") {
                                found.push("DOCX ".to_string() + &n);
                            }
                        }
                    }
                }
            }
        }
        "pdf" => {
            for kw in [b"/Producer".as_slice(), b"/Creator".as_slice(), b"/XMP".as_slice(), b"c2pa".as_slice(), b"Adobe".as_slice(), b"pdf:Producer".as_slice()] {
                if contains_ci(&bytes, kw) { found.push(format!("PDF 字段: {}", String::from_utf8_lossy(kw))); }
            }
        }
        "mp4" | "mov" | "m4v" | "m4a" | "avif" | "heic" => {
            // 同步上游 v0.7.0：识别 MP4/MOV/AVIF/HEIC 的 C2PA content-provenance uuid box
            if has_bmff_c2pa(&bytes) { found.push("C2PA/JUMBF uuid box (content provenance)".into()); }
            for kw in [b"c2pa".as_slice(), b"jumb".as_slice()] {
                if contains_ci(&bytes, kw) { found.push(format!("容器标记: {}", String::from_utf8_lossy(kw))); }
            }
        }
        _ => {}
    }
    found
}

/// 扫描 ISO BMFF 容器中的 C2PA/JUMBF uuid box
fn has_bmff_c2pa(bytes: &[u8]) -> bool {
    let mut pos = 0usize;
    while pos + 8 <= bytes.len() {
        let mut size = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let mut hdr = 8usize;
        if size == 1 {
            if pos + 16 > bytes.len() { break; }
            size = u64::from_be_bytes(bytes[pos + 8..pos + 16].try_into().unwrap()) as usize;
            hdr = 16;
        } else if size == 0 {
            size = bytes.len() - pos;
        }
        if size < hdr || pos + size > bytes.len() { break; }
        if &bytes[pos + 4..pos + 8] == b"uuid" {
            let payload = &bytes[pos + hdr..pos + size];
            let c2pa_uuid = [0xD8, 0xFE, 0xC3, 0xCB, 0x8D, 0x27, 0x4A, 0xD8,
                             0x94, 0xA6, 0x51, 0x7C, 0x82, 0xEB, 0x44, 0x36];
            if payload.starts_with(&c2pa_uuid) || contains_ci(payload, b"c2pa") || contains_ci(payload, b"jumb") {
                return true;
            }
        }
        pos += size;
    }
    false
}

/// 仅剥离 C2PA/JUMBF uuid box，保留其余所有 box（含 truncated tails）
fn strip_bmff_c2pa(bytes: &[u8]) -> (Vec<u8>, usize) {
    let mut out = Vec::with_capacity(bytes.len());
    let mut pos = 0usize;
    let mut removed = 0usize;
    let c2pa_uuid = [0xD8, 0xFE, 0xC3, 0xCB, 0x8D, 0x27, 0x4A, 0xD8,
                     0x94, 0xA6, 0x51, 0x7C, 0x82, 0xEB, 0x44, 0x36];
    while pos + 8 <= bytes.len() {
        let mut size = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let mut hdr = 8usize;
        if size == 1 {
            if pos + 16 > bytes.len() { break; }
            size = u64::from_be_bytes(bytes[pos + 8..pos + 16].try_into().unwrap()) as usize;
            hdr = 16;
        } else if size == 0 {
            size = bytes.len() - pos;
        }
        if size < hdr || pos + size > bytes.len() { break; }
        let is_c2pa = &bytes[pos + 4..pos + 8] == b"uuid" && {
            let payload = &bytes[pos + hdr..pos + size];
            payload.starts_with(&c2pa_uuid) || contains_ci(payload, b"c2pa") || contains_ci(payload, b"jumb")
        };
        if is_c2pa { removed += 1; } else { out.extend_from_slice(&bytes[pos..pos + size]); }
        pos += size;
    }
    if pos < bytes.len() { out.extend_from_slice(&bytes[pos..]); }
    (out, removed)
}

pub fn strip_metadata(src: &Path, log: &LogFn) -> Result<usize, String> {
    let before = scan_provenance(src).len();
    let ext = ext_of(src);
    match ext.as_str() {
        "png" => {
            let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
            let out = filter_png_chunks(&bytes, &[b"tEXt", b"iTXt", b"zTXt", b"eXIf", b"caNv"]);
            backup_or_write(src, &out)?;
        }
        "jpg" | "jpeg" => {
            let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
            let out = filter_jpeg_markers(&bytes);
            backup_or_write(src, &out)?;
        }
        "docx" => {
            let f = std::fs::File::open(src).map_err(|e| e.to_string())?;
            let mut za = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
            let mut buf = std::io::Cursor::new(Vec::new());
            {
                let mut zw = zip::ZipWriter::new(&mut buf);
                let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
                for i in 0..za.len() {
                    let mut e = za.by_index(i).map_err(|e| e.to_string())?;
                    let name = e.name().to_string();
                    if name == "docProps/app.xml" {
                        let mut data = Vec::new();
                        std::io::Read::read_to_end(&mut e, &mut data).map_err(|e| e.to_string())?;
                        let out = crate::word_engine::preserve_app_version(&data).unwrap_or_default();
                        if !out.is_empty() {
                            zw.start_file(&name, opts).map_err(|e| e.to_string())?;
                            std::io::Write::write_all(&mut zw, &out).map_err(|e| e.to_string())?;
                        }
                        continue;
                    }
                    if name.starts_with("docProps/") || name.starts_with("customXml/") { continue; }
                    let mut data = Vec::new();
                    std::io::Read::read_to_end(&mut e, &mut data).map_err(|e| e.to_string())?;
                    zw.start_file(&name, opts).map_err(|e| e.to_string())?;
                    std::io::Write::write_all(&mut zw, &data).map_err(|e| e.to_string())?;
                }
                zw.finish().map_err(|e| e.to_string())?;
            }
            backup_or_write(src, &buf.into_inner())?;
        }
        "pdf" => {
            let _ = crate::pdf_engine::clean_pdf(src, Path::new(src), "metadata", &TaskOptions::default(),
                &crate::settings::Settings::default(), log)?;
        }
        "mp4" | "mov" | "m4v" | "m4a" | "avif" | "heic" => {
            let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
            let (out, removed) = strip_bmff_c2pa(&bytes);
            if removed > 0 {
                backup_or_write(src, &out)?;
                log(format!("容器 C2PA/JUMBF uuid box 剥离：{} 个", removed));
            }
        }
        _ => return Ok(0),
    }
    let after = scan_provenance(src).len();
    log(format!("元数据/来源标记清理：{} → {} 项", before, after));
    Ok(before.saturating_sub(after))
}

fn backup_or_write(src: &Path, data: &[u8]) -> Result<(), String> {
    let mut bak = src.as_os_str().to_os_string(); bak.push(".bak");
    let _ = std::fs::copy(src, PathBuf::from(bak));
    let mut last = String::new();
    for attempt in 0..4 {
        let mut tmp = src.as_os_str().to_os_string();
        tmp.push(format!(".ws_tmp_{}", std::process::id()));
        let tmp = PathBuf::from(tmp);
        match std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, src)) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                last = e.to_string();
                std::thread::sleep(std::time::Duration::from_millis(30 * (attempt + 1)));
            }
        }
    }
    Err(last)
}

fn contains_ci(hay: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || hay.len() < needle.len() { return false; }
    hay.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
}

fn find_chunk(bytes: &[u8], tag: &[u8]) -> bool {
    if bytes.len() < 8 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" { return false; }
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let typ = &bytes[pos + 4..pos + 8];
        if typ == tag { return true; }
        if typ == b"IEND" { break; }
        pos += 12 + len;
        if pos > bytes.len() { break; }
    }
    false
}

fn filter_png_chunks(bytes: &[u8], drop: &[&[u8; 4]]) -> Vec<u8> {
    if bytes.len() < 8 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" { return bytes.to_vec(); }
    let mut out = bytes[0..8].to_vec();
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let end = (pos + 12 + len).min(bytes.len());
        let typ = &bytes[pos + 4..pos + 8];
        if !drop.iter().any(|d| *d == typ) {
            out.extend_from_slice(&bytes[pos..end]);
        }
        if typ == b"IEND" { break; }
        pos = end;
    }
    out
}

fn find_jpeg_marker(bytes: &[u8], marker: u8) -> bool {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 { return false; }
    let mut pos = 2usize;
    while pos + 4 <= bytes.len() {
        if bytes[pos] != 0xFF { pos += 1; continue; }
        let m = bytes[pos + 1];
        if m == 0xD9 || m == 0xDA { break; }
        if m == marker { return true; }
        let len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        if len < 2 { break; }
        pos += 2 + len;
    }
    false
}

fn filter_jpeg_markers(bytes: &[u8]) -> Vec<u8> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 { return bytes.to_vec(); }
    let mut out = vec![0xFF, 0xD8];
    let mut pos = 2usize;
    while pos + 4 <= bytes.len() {
        if bytes[pos] != 0xFF { out.push(bytes[pos]); pos += 1; continue; }
        let m = bytes[pos + 1];
        if m == 0xD9 || m == 0xDA {
            out.extend_from_slice(&bytes[pos..]);
            break;
        }
        if m == 0x01 || (0xD0..=0xD7).contains(&m) {
            out.extend_from_slice(&bytes[pos..pos + 2]);
            pos += 2;
            continue;
        }
        let len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        if len < 2 { break; }
        let end = (pos + 2 + len).min(bytes.len());
        let payload = &bytes[pos + 4..end.min(pos + 4 + len.saturating_sub(2))];
        let keep = match m {
            0xE1 => payload.starts_with(b"ICC_PROFILE"),
            0xE2 => payload.starts_with(b"ICC_PROFILE"),
            _ => !(0xE1..=0xEF).contains(&m) && m != 0xFE,
        };
        if keep { out.extend_from_slice(&bytes[pos..end]); }
        pos = end;
    }
    out
}

// ---------------------------------------------------------------------------
// Layer B：文本统计水印重写提示词 / 本地 Ollama
// ---------------------------------------------------------------------------
pub fn layer_b(src: &Path, opts: &TaskOptions, settings: &Settings, log: &LogFn) -> Result<PathBuf, String> {
    let text = std::fs::read_to_string(src).map_err(|e| e.to_string())?;
    let kws = opts.keyword_list(settings);
    let prompt = format!(
        "请在不改变原意、事实与结构的前提下改写以下文本，去除其中可能存在的统计型水印特征（关键词：{}），保持自然流畅：\n\n{}",
        kws.join("、"), text.chars().take(12000).collect::<String>()
    );
    match settings.rewrite_backend.as_str() {
        "ollama" => {
            let model = if settings.rewrite_model.trim().is_empty() { "qwen2.5:7b" } else { settings.rewrite_model.trim() };
            let body = serde_json::json!({
                "model": model,
                "prompt": prompt,
                "stream": false
            });
            let fallback = |reason: &str, log: &LogFn| -> Result<PathBuf, String> {
                log(format!("Layer B: 本地 Ollama 不可用（{}），自动回退导出改写提示词", reason));
                let dst = output_path(src, settings, Some("_重写提示词"));
                let dst = dst.with_extension("txt");
                write_output(src, &dst, prompt.as_bytes(), settings).map_err(|e| e.to_string())?;
                Ok(dst)
            };
            let client = match reqwest::blocking::Client::builder().timeout(std::time::Duration::from_secs(90)).build() {
                Ok(c) => c,
                Err(e) => return fallback(&e.to_string(), log),
            };
            let resp = match client.post(format!("{}/api/generate", settings.rewrite_endpoint.trim_end_matches('/')))
                .json(&body).send() {
                Ok(r) => r,
                Err(e) => return fallback(&format!("{} 未就绪：{}", model, e), log),
            };
            let val: serde_json::Value = match resp.json() {
                Ok(v) => v,
                Err(e) => return fallback(&e.to_string(), log),
            };
            let rewritten = val.get("response").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if rewritten.is_empty() { return fallback("返回空内容", log); }
            let dst = output_path(src, settings, None);
            write_output(src, &dst, rewritten.as_bytes(), settings).map_err(|e| e.to_string())?;
            log(format!("Layer B: 本地 Ollama（{}）重写完成", model));
            Ok(dst)
        }
        "none" => {
            log("Layer B: 已禁用".into());
            Ok(src.to_path_buf())
        }
        _ => {
            let dst = output_path(src, settings, Some("_重写提示词"));
            let dst = dst.with_extension("txt");
            write_output(src, &dst, prompt.as_bytes(), settings).map_err(|e| e.to_string())?;
            log("Layer B: 已导出改写提示词（可粘贴至本地大模型）".into());
            Ok(dst)
        }
    }
}
