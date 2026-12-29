//! A/B 档 PDF 工具箱（纯 Rust，无 Python 运行时、无控制台窗口）
//! 借鉴纸序 PDF 的功能思路独立实现：扫描件清理、彩色笔迹去除、页面整理、
//! 压缩优化、添加水印/页码/页眉页脚、PDF 转 Excel。
use crate::common::{ext_of, norm_to_abs, output_path, write_output, LogFn, Region, TaskOptions};
use crate::settings::Settings;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const PDF_TOOL_CHOICES: &[&str] = &[
    "scan-clean",
    "colored-handwriting",
    "page-ops",
    "compress",
    "add-watermark",
    "add-page-number",
    "add-header-footer",
    "pdf-to-xlsx",
];

pub fn tool_label(tool: &str) -> &'static str {
    match tool {
        "scan-clean" => "扫描件清理（去底色/透印/裁纸/纠偏）",
        "colored-handwriting" => "去除彩色笔迹 / 彩色水印",
        "page-ops" => "页面整理（拆分/提取/旋转/裁剪/重排/缩放）",
        "compress" => "PDF 压缩优化",
        "add-watermark" => "添加文字 / 图片水印",
        "add-page-number" => "添加页码",
        "add-header-footer" => "添加页眉页脚",
        "pdf-to-xlsx" => "PDF 转 Excel (.xlsx)",
        "merge" => "合并多个 PDF",
        "interleave" => "交叉合并两个 PDF",
        _ => "PDF 工具箱",
    }
}

/// 解析页范围字符串（1-based），支持 all / odd / even / 1-3,5 / !2-4
fn parse_page_range(s: &str, total: usize) -> Vec<usize> {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("all") {
        return (1..=total).collect();
    }
    let (neg, body) = match s.strip_prefix('!') {
        Some(b) => (true, b),
        None => (false, s),
    };
    let mut set = BTreeSet::new();
    for part in body.split(',') {
        let p = part.trim();
        if p.is_empty() { continue; }
        if p.eq_ignore_ascii_case("odd") {
            for n in (1..=total).step_by(2) { set.insert(n); }
        } else if p.eq_ignore_ascii_case("even") {
            for n in (2..=total).step_by(2) { set.insert(n); }
        } else if let Some((a, b)) = p.split_once('-') {
            if let (Ok(x), Ok(y)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
                let lo = x.max(1);
                let hi = y.min(total);
                for n in lo..=hi { set.insert(n); }
            }
        } else if let Ok(n) = p.parse::<usize>() {
            if n >= 1 && n <= total { set.insert(n); }
        }
    }
    if neg {
        (1..=total).filter(|n| !set.contains(n)).collect()
    } else {
        set.into_iter().collect()
    }
}

fn page_box(page: &Dictionary) -> (f32, f32, f32, f32) {
    page.get(b"MediaBox").ok()
        .and_then(|o| o.as_array().ok())
        .and_then(|a| if a.len() >= 4 {
            Some((a[0].as_f32().unwrap_or(0.0), a[1].as_f32().unwrap_or(0.0),
                  a[2].as_f32().unwrap_or(595.0), a[3].as_f32().unwrap_or(842.0)))
        } else { None })
        .unwrap_or((0.0, 0.0, 595.0, 842.0))
}

fn add_object(doc: &mut Document, obj: Object) -> ObjectId {
    doc.max_id += 1;
    let id = (doc.max_id, 0);
    doc.objects.insert(id, obj);
    id
}

fn page_resources_mut(doc: &mut Document, page_id: ObjectId) -> Option<ObjectId> {
    // 优先为页面建立独立 Resources，避免修改共享资源影响其他页
    let existing = doc.get_dictionary(page_id).ok()
        .and_then(|p| p.get(b"Resources").and_then(Object::as_reference).ok());
    if let Some(rid) = existing {
        if doc.get_dictionary(rid).is_ok() { return Some(rid); }
    }
    let mut res = Dictionary::new();
    if let Ok((Some(shared), _)) = doc.get_page_resources(page_id) {
        for (k, v) in shared.iter() {
            if k == b"XObject" || k == b"Font" {
                res.set(k.clone(), v.clone());
            }
        }
    }
    let rid = add_object(doc, Object::Dictionary(res));
    if let Ok(page) = doc.get_dictionary_mut(page_id) {
        page.set(b"Resources", Object::Reference(rid));
    }
    Some(rid)
}

fn save_doc(doc: &Document, src: &Path, settings: &Settings, suffix: Option<&str>) -> Result<PathBuf, String> {
    let mut bytes = Vec::new();
    let mut copy = doc.clone();
    copy.save_to(&mut bytes).map_err(|e| format!("保存 PDF 失败：{}", e))?;
    let dst = output_path(src, settings, suffix);
    write_output(src, &dst, &bytes, settings).map_err(|e| e.to_string())?;
    Ok(dst)
}

// ---------------------------------------------------------------------------
// 图像 XObject 解码 / 编码
// ---------------------------------------------------------------------------

struct PdfRaster {
    id: ObjectId,
    w: u32,
    h: u32,
    rgba: Vec<u8>,
    jpeg: bool,
}

/// 读取 PDF 内嵌图像 XObject（支持 DCTDecode/JPEG 与 FlateDecode/原始 RGB/Gray）
fn decode_raster(doc: &Document, id: ObjectId, obj: &Object) -> Option<PdfRaster> {
    let stream = obj.as_stream().ok()?;
    let dict = &stream.dict;
    if dict.get(b"Subtype").and_then(Object::as_name).ok()? != b"Image" { return None; }
    let w = dict.get(b"Width").and_then(Object::as_i64).ok()? as u32;
    let h = dict.get(b"Height").and_then(Object::as_i64).ok()? as u32;
    if w == 0 || h == 0 || w > 12000 || h > 12000 { return None; }
    let bpc = dict.get(b"BitsPerComponent").and_then(Object::as_i64).unwrap_or(8);
    if bpc != 8 { return None; }
    let raw = stream.get_plain_content().ok()?;
    let filters = stream.filters().unwrap_or_default();
    let is_jpeg = filters.iter().any(|f| *f == b"DCTDecode");

    let rgba = if is_jpeg {
        image::load_from_memory_with_format(&raw, image::ImageFormat::Jpeg)
            .ok()?.to_rgba8().into_raw()
    } else {
        let cs = dict.get(b"ColorSpace").and_then(Object::as_name).unwrap_or(b"DeviceRGB");
        let channels = match cs {
            b"DeviceGray" | b"G" => 1usize,
            b"DeviceCMYK" | b"K" => 4usize,
            _ => 3usize,
        };
        let need = (w as usize) * (h as usize) * channels;
        if raw.len() < need { return None; }
        let mut out = Vec::with_capacity((w as usize) * (h as usize) * 4);
        for px in raw[..need].chunks_exact(channels) {
            match channels {
                1 => { let g = px[0]; out.extend_from_slice(&[g, g, g, 255]); }
                4 => {
                    let c = px[0] as f32 / 255.0; let m = px[1] as f32 / 255.0;
                    let y = px[2] as f32 / 255.0; let k = px[3] as f32 / 255.0;
                    out.extend_from_slice(&[
                        ((1.0 - c) * (1.0 - k) * 255.0) as u8,
                        ((1.0 - m) * (1.0 - k) * 255.0) as u8,
                        ((1.0 - y) * (1.0 - k) * 255.0) as u8,
                        255,
                    ]);
                }
                _ => out.extend_from_slice(&[px[0], px[1], px[2], 255]),
            }
        }
        out
    };
    Some(PdfRaster { id, w, h, rgba, jpeg: is_jpeg })
}

fn encode_raster(doc: &mut Document, r: &PdfRaster, quality: u8) -> Result<(), String> {
    let mut dict = Dictionary::new();
    dict.set(b"Type", Object::Name(b"XObject".to_vec()));
    dict.set(b"Subtype", Object::Name(b"Image".to_vec()));
    dict.set(b"Width", r.w as i64);
    dict.set(b"Height", r.h as i64);
    dict.set(b"BitsPerComponent", 8i64);
    let mut content = Vec::new();
    if r.jpeg {
        let img = image::RgbaImage::from_raw(r.w, r.h, r.rgba.clone()).ok_or("图像尺寸不匹配")?;
        let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut content, quality);
        enc.encode_image(&image::DynamicImage::ImageRgb8(rgb))
            .map_err(|e| format!("JPEG 编码失败：{}", e))?;
        dict.set(b"Filter", Object::Name(b"DCTDecode".to_vec()));
        dict.set(b"ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    } else {
        for px in r.rgba.chunks_exact(4) {
            content.push(px[0]); content.push(px[1]); content.push(px[2]);
        }
        dict.set(b"ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    }
    let mut st = Stream::new(dict, content);
    st.compress().ok();
    doc.objects.insert(r.id, Object::Stream(st));
    Ok(())
}

fn collect_rasters(doc: &Document) -> Vec<PdfRaster> {
    let mut out = Vec::new();
    for (&id, obj) in &doc.objects {
        if let Some(r) = decode_raster(doc, id, obj) { out.push(r); }
    }
    out
}

// ---------------------------------------------------------------------------
// 像素处理
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum ColorTarget {
    Red, Blue, Green, Cyan, Magenta, Yellow, Custom(u8, u8, u8, i32),
}

fn parse_color(s: &str) -> Option<ColorTarget> {
    let s = s.trim().to_lowercase();
    match s.as_str() {
        "red" | "r" | "红色" => Some(ColorTarget::Red),
        "blue" | "b" | "蓝色" => Some(ColorTarget::Blue),
        "green" | "g" | "绿色" => Some(ColorTarget::Green),
        "cyan" | "c" | "青色" => Some(ColorTarget::Cyan),
        "magenta" | "m" | "品红" => Some(ColorTarget::Magenta),
        "yellow" | "y" | "黄色" => Some(ColorTarget::Yellow),
        _ => {
            let hex = s.trim_start_matches('#');
            if hex.len() == 6 {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(ColorTarget::Custom(r, g, b, 60))
            } else { None }
        }
    }
}

fn hits_color(r: u8, g: u8, b: u8, t: ColorTarget, tol: i32) -> bool {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    match t {
        ColorTarget::Red => r - g.max(b) > tol && r > 90,
        ColorTarget::Blue => b - r.max(g) > tol && b > 90,
        ColorTarget::Green => g - r.max(b) > tol && g > 90,
        ColorTarget::Cyan => (g + b) / 2 - r > tol && g > 90 && b > 90,
        ColorTarget::Magenta => (r + b) / 2 - g > tol && r > 90 && b > 90,
        ColorTarget::Yellow => (r + g) / 2 - b > tol && r > 90 && g > 90,
        ColorTarget::Custom(cr, cg, cb, ct) => {
            let t = if tol != 45 { tol } else { ct };
            (r - cr as i32).abs() <= t && (g - cg as i32).abs() <= t && (b - cb as i32).abs() <= t
        }
    }
}

/// 对图像像素去除指定彩色笔迹，替换为白色（保持黑字与印章）
fn pixel_remove_color(r: &mut PdfRaster, target: ColorTarget, tol: i32, region: Option<Region>) -> usize {
    let mut n = 0usize;
    for y in 0..r.h {
        for x in 0..r.w {
            if let Some(reg) = region {
                let rx0 = reg.x0 / 1000.0 * r.w as f32;
                let rx1 = reg.x1 / 1000.0 * r.w as f32;
                let ry0 = reg.y0 / 1000.0 * r.h as f32;
                let ry1 = reg.y1 / 1000.0 * r.h as f32;
                let (xf, yf) = (x as f32, y as f32);
                if xf < rx0 || xf > rx1 || yf < ry0 || yf > ry1 { continue; }
            }
            let idx = ((y as usize) * (r.w as usize) + (x as usize)) * 4;
            let (cr, cg, cb) = (r.rgba[idx], r.rgba[idx + 1], r.rgba[idx + 2]);
            if hits_color(cr, cg, cb, target, tol) {
                r.rgba[idx] = 255; r.rgba[idx + 1] = 255; r.rgba[idx + 2] = 255;
                n += 1;
            }
        }
    }
    n
}

/// 扫描件清理：去底色、减淡背面透印、裁纸、纠偏
fn pixel_scan_clean(r: &mut PdfRaster, opts: &ScanOpts) -> usize {
    let mut changed = 0usize;
    let mut buf = r.rgba.clone();
    // 1. 去底色 / 减淡透印：按亮度曲线把浅灰/浅黄背景推向纯白，保留深色正文
    if opts.background || opts.showthrough {
        let cutoff = if opts.showthrough { 205 } else { 175 };
        let strength = if opts.showthrough { 2.2f32 } else { 1.6f32 };
        for px in buf.chunks_exact_mut(4) {
            let lum = 0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32;
            if lum >= cutoff as f32 {
                let t = ((lum - cutoff as f32) / (255.0 - cutoff as f32) * strength).min(1.0);
                for c in px[0..3].iter_mut() {
                    *c = (*c as f32 + (255.0 - *c as f32) * t).round().clamp(0.0, 255.0) as u8;
                }
                changed += 1;
            } else if opts.background && lum > 140.0 {
                // 轻微提亮中间灰，去除纸张泛黄底色
                let lift = (lum - 140.0) * 0.18;
                for c in px[0..3].iter_mut() {
                    *c = (*c as f32 + lift).round().clamp(0.0, 255.0) as u8;
                }
                changed += 1;
            }
        }
    }
    r.rgba = buf;
    // 2. 裁纸：去除四周白边并保留 2% 边距
    if opts.crop {
        if let Some((x0, y0, x1, y1)) = content_bbox(&r.rgba, r.w, r.h) {
            let mx = ((x1 - x0) as f32 * 0.02).max(4.0) as u32;
            let my = ((y1 - y0) as f32 * 0.02).max(4.0) as u32;
            let nx0 = x0.saturating_sub(mx).min(r.w - 1);
            let ny0 = y0.saturating_sub(my).min(r.h - 1);
            let nx1 = (x1 + mx).max(nx0 + 1).min(r.w);
            let ny1 = (y1 + my).max(ny0 + 1).min(r.h);
            if nx1 > nx0 && ny1 > ny0 {
                let new_w = nx1 - nx0;
                let new_h = ny1 - ny0;
                let mut cropped = vec![255u8; (new_w as usize) * (new_h as usize) * 4];
                for y in 0..new_h {
                    let src_row = ((ny0 + y) as usize * r.w as usize + nx0 as usize) * 4;
                    let dst_row = (y as usize * new_w as usize) * 4;
                    cropped[dst_row..dst_row + new_w as usize * 4]
                        .copy_from_slice(&r.rgba[src_row..src_row + new_w as usize * 4]);
                }
                r.w = new_w; r.h = new_h; r.rgba = cropped;
                changed += 1;
            }
        }
    }
    // 3. 纠偏：在 ±5° 内按垂直投影锐度搜索最佳角度
    if opts.deskew {
        if let Some(angle) = best_deskew_angle(&r.rgba, r.w, r.h) {
            if angle.abs() >= 0.2 {
                let (nw, nh, rot) = rotate_rgba(&r.rgba, r.w, r.h, angle);
                r.w = nw; r.h = nh; r.rgba = rot;
                changed += 1;
            }
        }
    }
    changed
}

fn content_bbox(rgba: &[u8], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let mut x0 = w; let mut y0 = h; let mut x1 = 0u32; let mut y1 = 0u32;
    for y in 0..h {
        for x in 0..w {
            let i = ((y as usize) * (w as usize) + (x as usize)) * 4;
            let lum = 0.299 * rgba[i] as f32 + 0.587 * rgba[i + 1] as f32 + 0.114 * rgba[i + 2] as f32;
            if lum < 225.0 {
                if x < x0 { x0 = x; }
                if x + 1 > x1 { x1 = x + 1; }
                if y < y0 { y0 = y; }
                if y + 1 > y1 { y1 = y + 1; }
            }
        }
    }
    if x1 > x0 && y1 > y0 { Some((x0, y0, x1, y1)) } else { None }
}

fn best_deskew_angle(rgba: &[u8], w: u32, h: u32) -> Option<f32> {
    if w < 32 || h < 32 { return None; }
    let step = 2.0f32;
    let mut best = (0.0f32, -1.0f32);
    let mut a = -5.0f32;
    while a <= 5.01 {
        let (rw, rh, rot) = rotate_rgba(rgba, w, h, a);
        let score = projection_sharpness(&rot, rw, rh);
        if score > best.1 { best = (a, score); }
        a += step;
    }
    Some(best.0)
}

fn projection_sharpness(rgba: &[u8], w: u32, h: u32) -> f32 {
    let sample_h = h.min(400);
    let sy = (h / sample_h).max(1);
    let mut score = 0.0f32;
    let mut prev = 0.0f32;
    for y in (0..h).step_by(sy as usize) {
        let mut dark = 0usize;
        for x in 0..w {
            let i = ((y as usize) * (w as usize) + (x as usize)) * 4;
            if rgba[i] < 160 { dark += 1; }
        }
        let v = dark as f32;
        score += (v - prev).abs();
        prev = v;
    }
    score
}

fn rotate_rgba(src: &[u8], w: u32, h: u32, deg: f32) -> (u32, u32, Vec<u8>) {
    let rad = deg.to_radians();
    let (c, s) = (rad.cos(), rad.sin());
    let nw = ((w as f32 * c.abs() + h as f32 * s.abs()).ceil() as u32).max(1);
    let nh = ((w as f32 * s.abs() + h as f32 * c.abs()).ceil() as u32).max(1);
    let cx = w as f32 / 2.0; let cy = h as f32 / 2.0;
    let ncx = nw as f32 / 2.0; let ncy = nh as f32 / 2.0;
    let mut out = vec![255u8; (nw as usize) * (nh as usize) * 4];
    for y in 0..nh {
        for x in 0..nw {
            let dx = x as f32 - ncx; let dy = y as f32 - ncy;
            let sx = dx * c + dy * s + cx;
            let sy = -dx * s + dy * c + cy;
            let (ix, iy) = (sx.round() as i32, sy.round() as i32);
            if ix < 0 || iy < 0 || ix >= w as i32 || iy >= h as i32 { continue; }
            let si = ((iy as usize) * (w as usize) + (ix as usize)) * 4;
            let di = ((y as usize) * (nw as usize) + (x as usize)) * 4;
            out[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
    (nw, nh, out)
}

#[derive(Default)]
struct ScanOpts { background: bool, showthrough: bool, deskew: bool, crop: bool }

// ---------------------------------------------------------------------------
// 内容流颜色处理（矢量页）
// ---------------------------------------------------------------------------

fn rgb_triplet(t: &str) -> Option<(f32, f32, f32)> {
    let p: Vec<&str> = t.split_whitespace().collect();
    if p.len() >= 4 && (p[3] == "rg" || p[3] == "RG") {
        if let (Ok(r), Ok(g), Ok(b)) = (p[0].parse::<f32>(), p[1].parse::<f32>(), p[2].parse::<f32>()) {
            return Some((r, g, b));
        }
    }
    None
}

fn stream_rgb_hits(r: f32, g: f32, b: f32, target: ColorTarget, tol: i32) -> bool {
    let (r, g, b) = (r * 255.0, g * 255.0, b * 255.0);
    hits_color(r as u8, g as u8, b as u8, target, tol)
}

/// 过滤矢量内容流中的彩色笔迹绘图指令，保护正文文字
fn stream_remove_color(content: &[u8], target: ColorTarget, tol: i32, protect_text: bool, region: Option<Region>, rect: (f32, f32)) -> (Vec<u8>, usize) {
    let text = String::from_utf8_lossy(content);
    let mut out = Vec::with_capacity(content.len());
    let mut cur: (f32, f32, f32) = (0.0, 0.0, 0.0);
    let mut in_text = false;
    let mut removed = 0usize;
    for line in text.lines() {
        let t = line.trim();
        if let Some((r, g, b)) = rgb_triplet(t) { cur = (r, g, b); }
        if t == "BT" { in_text = true; }
        let hit = stream_rgb_hits(cur.0, cur.1, cur.2, target, tol);
        let is_draw = t.ends_with(" f") || t.ends_with(" f*") || t.ends_with(" S") || t.ends_with(" s")
            || t.ends_with(" B") || t.ends_with(" B*") || t.ends_with(" b") || t.ends_with(" b*")
            || t.ends_with(" l") || t.ends_with(" re");
        let in_reg = match region {
            None => true,
            Some(rg) => {
                let (x0, y0, x1, y1) = norm_to_abs(&rg, rect.0.max(1.0) as u32, rect.1.max(1.0) as u32);
                let (x0, y0, x1, y1) = (x0 as f32, y0 as f32, x1 as f32, y1 as f32);
                // 近似：内容流坐标多为左下原点，行内首数字作为 x 粗判
                let first = t.split_whitespace().next().and_then(|s| s.parse::<f32>().ok());
                match first { Some(v) => v >= x0 - 5.0 && v <= x1 + 5.0 && y0 <= rect.1 as f32, None => true }
            }
        };
        if hit && is_draw && !(protect_text && in_text) && in_reg {
            removed += 1;
            continue;
        }
        out.extend_from_slice(line.as_bytes());
        out.push(b'\n');
        if t == "ET" { in_text = false; }
    }
    (out, removed)
}

/// 扫描件内容流浅灰背景/透印淡化（把浅灰非文字填充色改为白色）
fn stream_lighten(content: &[u8], cutoff: f32) -> (Vec<u8>, usize) {
    let text = String::from_utf8_lossy(content);
    let mut out = Vec::with_capacity(content.len());
    let mut removed = 0usize;
    for line in text.lines() {
        let t = line.trim();
        if let Some((r, g, b)) = rgb_triplet(t) {
            let lum = (r + g + b) / 3.0;
            if lum >= cutoff && (t.ends_with(" rg") || t.ends_with(" RG")) {
                removed += 1;
                out.extend_from_slice(b"1 1 1 rg\n");
                continue;
            }
        }
        out.extend_from_slice(line.as_bytes());
        out.push(b'\n');
    }
    (out, removed)
}

fn page_contents_mut(doc: &mut Document, pid: ObjectId, f: impl Fn(&[u8]) -> Vec<u8>) -> usize {
    let cids = doc.get_page_contents(pid);
    let mut changed = 0usize;
    for cid in cids {
        let Ok(obj) = doc.get_object(cid).cloned() else { continue };
        let Ok(st) = obj.as_stream() else { continue };
        let Ok(content) = st.get_plain_content() else { continue };
        let filtered = f(&content);
        if filtered != content {
            if let Ok(obj_mut) = doc.get_object_mut(cid) {
                if let Ok(st_mut) = obj_mut.as_stream_mut() {
                    st_mut.set_plain_content(filtered);
                    st_mut.compress().ok();
                    changed += 1;
                }
            }
        }
    }
    changed
}

// ---------------------------------------------------------------------------
// 文字水印位图渲染（Windows GDI 支持中文，无外部依赖）
// ---------------------------------------------------------------------------

fn embed_rgba(doc: &mut Document, page_id: ObjectId, rgba: &[u8], w: u32, h: u32, tag: &str) -> Result<Vec<u8>, String> {
    let rid = page_resources_mut(doc, page_id).ok_or("无法读取页面资源")?;
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    let mut alpha = Vec::with_capacity((w as usize) * (h as usize));
    for px in rgba.chunks_exact(4) {
        rgb.push(px[0]); rgb.push(px[1]); rgb.push(px[2]);
        alpha.push(px[3]);
    }
    let mut d = Dictionary::new();
    d.set(b"Type", Object::Name(b"XObject".to_vec()));
    d.set(b"Subtype", Object::Name(b"Image".to_vec()));
    d.set(b"Width", w as i64);
    d.set(b"Height", h as i64);
    d.set(b"ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    d.set(b"BitsPerComponent", 8i64);
    let mut st = Stream::new(d, rgb);
    st.compress().ok();
    let img_id = add_object(doc, Object::Stream(st));
    let mut ad = Dictionary::new();
    ad.set(b"Type", Object::Name(b"XObject".to_vec()));
    ad.set(b"Subtype", Object::Name(b"Image".to_vec()));
    ad.set(b"Width", w as i64);
    ad.set(b"Height", h as i64);
    ad.set(b"ColorSpace", Object::Name(b"DeviceGray".to_vec()));
    ad.set(b"BitsPerComponent", 8i64);
    let mut ast = Stream::new(ad, alpha);
    ast.compress().ok();
    let smask_id = add_object(doc, Object::Stream(ast));
    if let Ok(obj) = doc.get_object_mut(img_id) {
        if let Ok(st) = obj.as_stream_mut() {
            st.dict.set(b"SMask", Object::Reference(smask_id));
        }
    }
    let name = format!("WS{}", tag);
    if let Ok(res) = doc.get_dictionary_mut(rid) {
        let mut xo = res.get(b"XObject").and_then(Object::as_dict).cloned().unwrap_or_default();
        xo.set(name.as_bytes(), Object::Reference(img_id));
        res.set(b"XObject", Object::Dictionary(xo));
    }
    Ok(name.into_bytes())
}

#[cfg(windows)]
fn render_text_rgba(text: &str, px_size: i32, color: (u8, u8, u8)) -> Option<(u32, u32, Vec<u8>)> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct BITMAPINFOHEADER {
        bi_size: u32, bi_width: i32, bi_height: i32, bi_planes: u16, bi_bit_count: u16,
        bi_compression: u32, bi_size_image: u32, bi_xppm: i32, bi_yppm: i32,
        bi_clr_used: u32, bi_clr_important: u32,
    }
    #[repr(C)]
    struct BITMAPINFO { bmi_header: BITMAPINFOHEADER, bmi_colors: [u32; 1] }
    #[repr(C)]
    struct SIZE { cx: i32, cy: i32 }
    unsafe extern "system" {
        fn CreateCompatibleDC(hdc: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn DeleteDC(hdc: *mut std::ffi::c_void) -> i32;
        fn CreateDIBSection(hdc: *mut std::ffi::c_void, bmi: *const BITMAPINFO, usage: u32,
            bits: *mut *mut std::ffi::c_void, section: *mut std::ffi::c_void, offset: u32) -> *mut std::ffi::c_void;
        fn CreateFontW(height: i32, width: i32, escapement: i32, orientation: i32, weight: i32,
            italic: u32, underline: u32, strike_out: u32, charset: u32, out_precision: u32,
            clip_precision: u32, quality: u32, pitch_and_family: u32, face_name: *const u16) -> *mut std::ffi::c_void;
        fn SelectObject(hdc: *mut std::ffi::c_void, obj: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        fn DeleteObject(obj: *mut std::ffi::c_void) -> i32;
        fn SetTextColor(hdc: *mut std::ffi::c_void, color: u32) -> u32;
        fn SetBkMode(hdc: *mut std::ffi::c_void, mode: i32) -> i32;
        fn GetTextExtentPoint32W(hdc: *mut std::ffi::c_void, text: *const u16, len: i32, size: *mut SIZE) -> i32;
        fn TextOutW(hdc: *mut std::ffi::c_void, x: i32, y: i32, text: *const u16, len: i32) -> i32;
    }
    let wtext: Vec<u16> = OsStr::new(text).encode_wide().chain(Some(0)).collect();
    let face: Vec<u16> = OsStr::new("Microsoft YaHei").encode_wide().chain(Some(0)).collect();
    unsafe {
        let hdc = CreateCompatibleDC(std::ptr::null_mut());
        if hdc.is_null() { return None; }
        let font = CreateFontW(-px_size, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
        let old_font = SelectObject(hdc, font);
        let mut sz = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(hdc, wtext.as_ptr(), (wtext.len() - 1) as i32, &mut sz);
        let w = (sz.cx.max(8) + 8) as u32;
        let h = (sz.cy.max(8) + 8) as u32;
        let bmi = BITMAPINFO {
            bmi_header: BITMAPINFOHEADER {
                bi_size: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                bi_width: w as i32, bi_height: -(h as i32), bi_planes: 1, bi_bit_count: 32,
                bi_compression: 0, bi_size_image: 0, bi_xppm: 0, bi_yppm: 0,
                bi_clr_used: 0, bi_clr_important: 0,
            },
            bmi_colors: [0],
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(hdc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
        let old_bmp = if !bmp.is_null() { SelectObject(hdc, bmp) } else { std::ptr::null_mut() };
        if !bmp.is_null() && !bits.is_null() {
            std::ptr::write_bytes(bits, 0, (w as usize) * (h as usize) * 4);
            SetBkMode(hdc, 1); // TRANSPARENT
            SetTextColor(hdc, (color.2 as u32) << 16 | (color.1 as u32) << 8 | color.0 as u32);
            TextOutW(hdc, 4, 4, wtext.as_ptr(), (wtext.len() - 1) as i32);
            let raw = std::slice::from_raw_parts(bits as *const u8, (w as usize) * (h as usize) * 4);
            let mut rgba = Vec::with_capacity(raw.len());
            for px in raw.chunks_exact(4) {
                // 以黑色绘制、透明背景：像素非零即文字覆盖区，再套用目标颜色
                let covered = px[0] != 0 || px[1] != 0 || px[2] != 0;
                rgba.extend_from_slice(&[color.0, color.1, color.2, if covered { 255 } else { 0 }]);
            }
            if !old_bmp.is_null() { SelectObject(hdc, old_bmp); }
            DeleteObject(bmp);
            if !old_font.is_null() { SelectObject(hdc, old_font); }
            DeleteObject(font);
            DeleteDC(hdc);
            return Some((w, h, rgba));
        }
        if !old_font.is_null() { SelectObject(hdc, old_font); }
        if !font.is_null() { DeleteObject(font); }
        DeleteDC(hdc);
    }
    None
}

#[cfg(not(windows))]
fn render_text_rgba(text: &str, px_size: i32, _color: (u8, u8, u8)) -> Option<(u32, u32, Vec<u8>)> {
    let w = (text.chars().count() * (px_size.max(8) as usize / 2) + 16).max(16) as u32;
    let h = (px_size.max(8) + 8) as u32;
    Some((w, h, vec![255u8; (w as usize) * (h as usize) * 4]))
}

fn ensure_opacity_gs(doc: &mut Document, page_id: ObjectId, opacity: f32) {
    let rid = page_resources_mut(doc, page_id);
    let oid = add_object(doc, Object::Dictionary({
        let mut d = Dictionary::new();
        d.set(b"Type", Object::Name(b"ExtGState".to_vec()));
        d.set(b"ca", opacity);
        d.set(b"CA", opacity);
        d
    }));
    if let Some(rid) = rid {
        if let Ok(res) = doc.get_dictionary_mut(rid) {
            let mut gs = res.get(b"ExtGState").and_then(Object::as_dict).cloned().unwrap_or_default();
            gs.set(b"GSWS", Object::Reference(oid));
            res.set(b"ExtGState", Object::Dictionary(gs));
        }
    }
}

// ---------------------------------------------------------------------------
// 工具实现
// ---------------------------------------------------------------------------

/// 扫描件清理：去底色、减淡背面透印、裁纸、纠偏
fn tool_scan_clean(doc: &mut Document, param: &str, log: &LogFn) -> Result<(), String> {
    let mut o = ScanOpts { background: true, showthrough: true, crop: false, deskew: false };
    let p = param.to_lowercase();
    if p.contains("only=") {
        o = ScanOpts::default();
        if let Some(v) = p.split("only=").nth(1).and_then(|s| s.split(',').next()) {
            o.background = v.contains("background");
            o.showthrough = v.contains("showthrough");
            o.crop = v.contains("crop");
            o.deskew = v.contains("deskew");
        }
    } else {
        if p.contains("nocrop") { o.crop = false; }
        if p.contains("crop") && !p.contains("nocrop") { o.crop = true; }
        if p.contains("deskew") { o.deskew = true; }
        if p.contains("nobackground") { o.background = false; }
        if p.contains("noshowthrough") { o.showthrough = false; }
        if !p.contains("crop") && !p.contains("deskew") && !p.contains("only=") { o.crop = true; }
    }
    let mut rasters = collect_rasters(doc);
    let mut img_changed = 0usize;
    for r in &mut rasters {
        let n = pixel_scan_clean(r, &o);
        if n > 0 {
            encode_raster(doc, r, 82)?;
            img_changed += 1;
        }
    }
    let mut stream_changed = 0usize;
    if o.background || o.showthrough {
        let cutoff = if o.showthrough { 0.82 } else { 0.70 };
        for (_, pid) in doc.get_pages() {
            stream_changed += page_contents_mut(doc, pid, |c| stream_lighten(c, cutoff).0);
        }
    }
    log(format!("扫描件清理：图像页 {} 张、矢量内容流 {} 处（去底色={} 透印={} 裁纸={} 纠偏={}）",
        img_changed, stream_changed, o.background, o.showthrough, o.crop, o.deskew));
    Ok(())
}

/// 去除彩色笔迹 / 彩色水印
fn tool_colored_handwriting(doc: &mut Document, param: &str, region: Option<Region>, log: &LogFn) -> Result<(), String> {
    let mut parts = param.split(',').map(|s| s.trim());
    let first = parts.next().unwrap_or("red");
    let target = parse_color(first).unwrap_or(ColorTarget::Red);
    let mut tol = 45i32;
    let mut protect_text = true;
    for p in parts {
        if let Some(v) = p.strip_prefix("tol=") { tol = v.parse().unwrap_or(45).clamp(5, 120); }
        if p.eq_ignore_ascii_case("no-protect") { protect_text = false; }
    }
    let mut rasters = collect_rasters(doc);
    let mut pix = 0usize;
    for r in &mut rasters {
        let n = pixel_remove_color(r, target, tol, region);
        if n > 0 { encode_raster(doc, r, 85)?; pix += n; }
    }
    let mut ops = 0usize;
    for (_, pid) in doc.get_pages() {
        let (_, _, pw, ph) = doc.get_dictionary(pid).map(page_box).unwrap_or((0.0, 0.0, 595.0, 842.0));
        ops += page_contents_mut(doc, pid, |c| {
            stream_remove_color(c, target, tol, protect_text, region, (pw, ph)).0
        });
    }
    log(format!("彩色笔迹清理：目标={} 容差={} 保护正文={} | 图像像素 {} 处、矢量指令 {} 条",
        first, tol, protect_text, pix, ops));
    Ok(())
}

/// 页面整理：拆分/提取/删除/旋转/裁剪/重排/缩放/插入空白页/复制页
fn tool_page_ops(doc: &mut Document, param: &str, region: Option<Region>, settings: &Settings,
                 src: &Path, log: &LogFn) -> Result<PathBuf, String> {
    let (op, arg) = match param.split_once(':') {
        Some((a, b)) => (a.trim().to_lowercase(), b.trim().to_string()),
        None => (param.trim().to_lowercase(), String::new()),
    };
    let pages = doc.get_pages();
    let total = pages.len();
    let ordered: Vec<ObjectId> = (1..=total).filter_map(|n| pages.get(&(n as u32)).copied()).collect();
    let mut outputs: Vec<PathBuf> = Vec::new();

    match op.as_str() {
        "split" => {
            let groups: Vec<Vec<usize>> = if arg.is_empty() || arg == "every=1" {
                (1..=total).map(|n| vec![n]).collect()
            } else if let Some(ev) = arg.strip_prefix("every=") {
                let k = ev.parse::<usize>().unwrap_or(1).max(1);
                (1..=total).collect::<Vec<_>>().chunks(k).map(|c| c.to_vec()).collect()
            } else {
                arg.split(';').map(|seg| parse_page_range(seg, total)).filter(|v| !v.is_empty()).collect()
            };
            for (gi, nums) in groups.iter().enumerate() {
                let mut sub = Document::new();
                let mut map: std::collections::HashMap<ObjectId, ObjectId> = std::collections::HashMap::new();
                for n in nums {
                    let old_id = ordered[n - 1];
                    let _ = clone_page_into(doc, &mut sub, old_id, &mut map)?;
                }
                let kids: Vec<Object> = nums.iter().map(|n| Object::Reference(map[&ordered[n - 1]])).collect();
                let pages_id = add_object(&mut sub, Object::Dictionary({
                    let mut d = Dictionary::new();
                    d.set(b"Type", Object::Name(b"Pages".to_vec()));
                    d.set(b"Kids", Object::Array(kids));
                    d.set(b"Count", nums.len() as i64);
                    d
                }));
                for (n, _) in nums.iter().enumerate() {
                    // 更新每一页的 Parent
                    let nid = map[&ordered[nums[n] - 1]];
                    if let Ok(p) = sub.get_dictionary_mut(nid) { p.set(b"Parent", Object::Reference(pages_id)); }
                }
                let cat_id = add_object(&mut sub, Object::Dictionary({
                    let mut d = Dictionary::new();
                    d.set(b"Type", Object::Name(b"Catalog".to_vec()));
                    d.set(b"Pages", Object::Reference(pages_id));
                    d
                }));
                sub.trailer.set(b"Root", Object::Reference(cat_id));
                let suffix = format!("{}_拆分{}", settings.output_suffix, gi + 1);
                outputs.push(save_doc(&sub, src, settings, Some(&suffix))?);
            }
            log(format!("页面拆分：{} 页 → {} 个 PDF", total, outputs.len()));
        }
        "extract" | "delete" => {
            let keep: Vec<usize> = if op == "extract" {
                parse_page_range(&arg, total)
            } else {
                let drop: BTreeSet<usize> = parse_page_range(&arg, total).into_iter().collect();
                (1..=total).filter(|n| !drop.contains(n)).collect()
            };
            if keep.is_empty() { return Err("页面整理：结果为空，请检查页范围".into()); }
            let mut map = std::collections::HashMap::new();
            let mut sub = Document::new();
            for &n in &keep {
                clone_page_into(doc, &mut sub, ordered[n - 1], &mut map)?;
            }
            let kids: Vec<Object> = keep.iter().map(|n| Object::Reference(map[&ordered[n - 1]])).collect();
            let pages_id = add_object(&mut sub, Object::Dictionary({
                let mut d = Dictionary::new();
                d.set(b"Type", Object::Name(b"Pages".to_vec()));
                d.set(b"Kids", Object::Array(kids));
                d.set(b"Count", keep.len() as i64);
                d
            }));
            for &n in &keep {
                let nid = map[&ordered[n - 1]];
                if let Ok(p) = sub.get_dictionary_mut(nid) { p.set(b"Parent", Object::Reference(pages_id)); }
            }
            let cat_id = add_object(&mut sub, Object::Dictionary({
                let mut d = Dictionary::new();
                d.set(b"Type", Object::Name(b"Catalog".to_vec()));
                d.set(b"Pages", Object::Reference(pages_id));
                d
            }));
            sub.trailer.set(b"Root", Object::Reference(cat_id));
            log(format!("页面{}：保留 {} / {} 页（{}）", op, keep.len(), total, arg));
            return Ok(save_doc(&sub, src, settings, None)?);
        }
        "reorder" | "duplicate" => {
            let mut nums: Vec<usize> = arg.split(',').filter_map(|s| s.trim().parse::<usize>().ok())
                .filter(|n| *n >= 1 && *n <= total).collect();
            if op == "duplicate" && nums.is_empty() { nums = (1..=total).collect(); }
            if nums.is_empty() { return Err("页面整理：请提供有效页序，如 3,1,2".into()); }
            let mut map = std::collections::HashMap::new();
            let mut sub = Document::new();
            for &n in &nums {
                clone_page_into(doc, &mut sub, ordered[n - 1], &mut map)?;
            }
            let kids: Vec<Object> = nums.iter().map(|n| Object::Reference(map[&ordered[n - 1]])).collect();
            let pages_id = add_object(&mut sub, Object::Dictionary({
                let mut d = Dictionary::new();
                d.set(b"Type", Object::Name(b"Pages".to_vec()));
                d.set(b"Kids", Object::Array(kids));
                d.set(b"Count", nums.len() as i64);
                d
            }));
            for &n in &nums {
                let nid = map[&ordered[n - 1]];
                if let Ok(p) = sub.get_dictionary_mut(nid) { p.set(b"Parent", Object::Reference(pages_id)); }
            }
            let cat_id = add_object(&mut sub, Object::Dictionary({
                let mut d = Dictionary::new();
                d.set(b"Type", Object::Name(b"Catalog".to_vec()));
                d.set(b"Pages", Object::Reference(pages_id));
                d
            }));
            sub.trailer.set(b"Root", Object::Reference(cat_id));
            log(format!("页面{}：{} 页", op, nums.len()));
            return Ok(save_doc(&sub, src, settings, None)?);
        }
        "rotate" => {
            let deg = arg.split(',').next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(90);
            let pages_sel = parse_page_range(arg.split_once(',').map(|(_, b)| b).unwrap_or("all"), total);
            let mut n = 0usize;
            for p in pages_sel {
                let pid = ordered[p - 1];
                if let Ok(d) = doc.get_dictionary_mut(pid) {
                    let cur = d.get(b"Rotate").and_then(Object::as_i64).unwrap_or(0);
                    d.set(b"Rotate", (cur + deg).rem_euclid(360));
                    n += 1;
                }
            }
            log(format!("页面旋转 {}°：{} 页", deg, n));
        }
        "crop" => {
            let reg = region.ok_or("裁剪需要设置归一化区域 x0,y0,x1,y1")?;
            let pages_sel = parse_page_range(&arg, total);
            let mut n = 0usize;
            for p in pages_sel {
                let pid = ordered[p - 1];
                if let Ok(d) = doc.get_dictionary(pid) {
                    let (x0, y0, x1, y1) = page_box(d);
                    let w = x1 - x0; let h = y1 - y0;
                    let (a, b, c, e) = norm_to_abs(&reg, w.max(1.0) as u32, h.max(1.0) as u32);
                    let crop = vec![Object::Real(x0 + a as f32), Object::Real(y1 - e as f32),
                                    Object::Real(x0 + c as f32), Object::Real(y1 - b as f32)];
                    if let Ok(dm) = doc.get_dictionary_mut(pid) { dm.set(b"CropBox", Object::Array(crop)); n += 1; }
                }
            }
            log(format!("页面裁剪（保留文字层）：{} 页", n));
        }
        "resize" => {
            let (tw, th) = parse_paper_size(&arg);
            let mut n = 0usize;
            for pid in &ordered {
                let (x0, y0, x1, y1) = doc.get_dictionary(*pid).map(page_box).unwrap_or((0.0, 0.0, 595.0, 842.0));
                let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
                let (sx, sy) = (tw / w, th / h);
                let s = sx.min(sy);
                let tx = x0 + (tw - w * s) / 2.0;
                let ty = y0 + (th - h * s) / 2.0;
                let pre = format!("q {:.4} 0 0 {:.4} {:.2} {:.2} cm\n", s, s, tx, ty);
                let cids = doc.get_page_contents(*pid);
                if let Some(&first_cid) = cids.first() {
                    if let Ok(obj) = doc.get_object(first_cid).cloned() {
                        if let Ok(st) = obj.as_stream() {
                            if let Ok(content) = st.get_plain_content() {
                                let wrapped = format!("{}{}\nQ\n", pre, String::from_utf8_lossy(&content));
                                if let Ok(obj_mut) = doc.get_object_mut(first_cid) {
                                    if let Ok(st_mut) = obj_mut.as_stream_mut() {
                                        st_mut.set_plain_content(wrapped.into_bytes());
                                        st_mut.compress().ok();
                                    }
                                }
                            }
                        }
                    }
                } else {
                    let _ = doc.add_page_contents(*pid, format!("{}Q\n", pre).into_bytes());
                }
                if let Ok(d) = doc.get_dictionary_mut(*pid) {
                    d.set(b"MediaBox", Object::Array(vec![Object::Real(0.0), Object::Real(0.0),
                        Object::Real(tw), Object::Real(th)]));
                    d.remove(b"CropBox");
                }
                n += 1;
            }
            log(format!("纸张尺寸调整为 {:.0}×{:.0} pt：{} 页", tw, th, n));
        }
        "insert-blank" => {
            let at = arg.parse::<usize>().unwrap_or(total + 1).clamp(1, total + 1);
            let (_, _, tw, th) = doc.get_dictionary(ordered[0]).map(page_box)
                .unwrap_or((0.0, 0.0, 595.0, 842.0));
            let (w, h) = (tw.max(1.0), th.max(1.0));
            let pid = add_object(doc, Object::Dictionary({
                let mut d = Dictionary::new();
                d.set(b"Type", Object::Name(b"Page".to_vec()));
                d.set(b"MediaBox", Object::Array(vec![Object::Real(0.0), Object::Real(0.0),
                    Object::Real(w), Object::Real(h)]));
                d
            }));
            let root = doc.trailer.get(b"Root").and_then(Object::as_reference).unwrap_or((1, 0));
            let mut pages_id = None;
            if let Ok(cat) = doc.get_dictionary_mut(root) {
                if let Ok(pid_ref) = cat.get(b"Pages").and_then(Object::as_reference) {
                    pages_id = Some(pid_ref);
                    if let Ok(pd) = doc.get_dictionary_mut(pid_ref) {
                        let new_len = if let Ok(kids) = pd.get_mut(b"Kids").and_then(Object::as_array_mut) {
                            let pos = (at - 1).min(kids.len());
                            kids.insert(pos, Object::Reference(pid));
                            kids.len()
                        } else { 0 };
                        if new_len > 0 { pd.set(b"Count", new_len as i64); }
                    }
                }
            }
            if let (Some(ps_id), Ok(p)) = (pages_id, doc.get_dictionary_mut(pid)) {
                p.set(b"Parent", Object::Reference(ps_id));
            }
            log(format!("插入空白页：第 {} 页", at));
        }
        _ => return Err(format!("未知页面整理操作：{}（支持 split/extract/delete/rotate/crop/resize/reorder/duplicate/insert-blank）", op)),
    }
    let _ = &mut outputs;
    Ok(save_doc(doc, src, settings, None)?)
}

fn parse_paper_size(s: &str) -> (f32, f32) {
    match s.trim().to_lowercase().as_str() {
        "a3" => (841.89, 1190.55),
        "a4" | "" => (595.28, 841.89),
        "a5" => (419.53, 595.28),
        "letter" => (612.0, 792.0),
        "legal" => (612.0, 1008.0),
        "b5" => (498.9, 708.66),
        v => {
            let parts: Vec<&str> = v.split('x').collect();
            if parts.len() == 2 {
                if let (Ok(a), Ok(b)) = (parts[0].parse::<f32>(), parts[1].parse::<f32>()) {
                    return (a.max(72.0), b.max(72.0));
                }
            }
            (595.28, 841.89)
        }
    }
}

/// 将源文档中的页及其依赖对象复制到目标文档，返回新对象 ID 映射
fn clone_page_into(src: &Document, dst: &mut Document, page_id: ObjectId,
                   map: &mut std::collections::HashMap<ObjectId, ObjectId>) -> Result<ObjectId, String> {
    fn clone_obj(src: &Document, dst: &mut Document, id: ObjectId,
                 map: &mut std::collections::HashMap<ObjectId, ObjectId>) -> Result<ObjectId, String> {
        if let Some(&nid) = map.get(&id) { return Ok(nid); }
        map.insert(id, (0, 0)); // 防止循环引用
        let obj = src.get_object(id).map_err(|e| e.to_string())?.clone();
        let mut obj = match obj {
            Object::Reference(r) => return clone_obj(src, dst, r, map),
            other => other,
        };
        match &mut obj {
            Object::Dictionary(d) => {
                let keys: Vec<Vec<u8>> = d.iter().map(|(k, _)| k.clone()).collect();
                for k in keys {
                    if let Ok(Object::Reference(r)) = d.get(&k) {
                        let nr = clone_obj(src, dst, *r, map)?;
                        d.set(k.as_slice(), Object::Reference(nr));
                    }
                }
            }
            Object::Array(a) => {
                for item in a.iter_mut() {
                    if let Object::Reference(r) = *item {
                        let nr = clone_obj(src, dst, r, map)?;
                        *item = Object::Reference(nr);
                    }
                }
            }
            Object::Stream(st) => {
                let keys: Vec<Vec<u8>> = st.dict.iter().map(|(k, _)| k.clone()).collect();
                for k in keys {
                    if let Ok(Object::Reference(r)) = st.dict.get(&k) {
                        let nr = clone_obj(src, dst, *r, map)?;
                        st.dict.set(k.as_slice(), Object::Reference(nr));
                    }
                }
            }
            _ => {}
        }
        let nid = add_object(dst, obj);
        map.insert(id, nid);
        Ok(nid)
    }
    clone_obj(src, dst, page_id, map)
}

/// PDF 压缩优化：压缩流、图像降采样重编码、去重
fn tool_compress(doc: &mut Document, param: &str, log: &LogFn) -> Result<(), String> {
    let max_dpi = param.split(',').find_map(|p| p.strip_prefix("dpi=")).and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(150.0).clamp(36.0, 600.0);
    let quality = param.split(',').find_map(|p| p.strip_prefix("quality=")).and_then(|v| v.parse::<u8>().ok())
        .unwrap_or(75).clamp(20, 95);
    let mut streams = 0usize;
    for obj in doc.objects.values_mut() {
        if let Object::Stream(st) = obj {
            if st.dict.get(b"Filter").is_err() {
                let before = st.content.len();
                st.compress().ok();
                if st.content.len() < before { streams += 1; }
            }
        }
    }
    let mut rasters = collect_rasters(doc);
    let mut imgs = 0usize;
    for r in &mut rasters {
        // 按 PDF 中显示的物理尺寸估算目标像素上限
        let max_side = ((max_dpi / 72.0) * r.w.max(r.h) as f32 * 2.0).round() as u32;
        if r.w > max_side || r.h > max_side {
            let scale = max_side as f32 / r.w.max(r.h) as f32;
            let nw = (r.w as f32 * scale).round().max(1.0) as u32;
            let nh = (r.h as f32 * scale).round().max(1.0) as u32;
            let img = image::RgbaImage::from_raw(r.w, r.h, r.rgba.clone()).unwrap();
            let resized = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Lanczos3);
            r.w = nw; r.h = nh; r.rgba = resized.into_raw();
            r.jpeg = true;
            encode_raster(doc, r, quality)?;
            imgs += 1;
        } else if r.jpeg {
            encode_raster(doc, r, quality)?;
            imgs += 1;
        }
    }
    log(format!("PDF 压缩优化：压缩未压缩流 {} 个、重编码图像 {} 张（DPI 上限 {:.0}，JPEG 质量 {}）",
        streams, imgs, max_dpi, quality));
    Ok(())
}

/// 添加文字/图片水印
fn tool_add_watermark(doc: &mut Document, param: &str, keywords: &str, log: &LogFn) -> Result<(), String> {
    let text = if keywords.trim().is_empty() { "样稿" } else { keywords.trim() };
    let mut opacity = 0.22f32;
    let mut font_px = 48i32;
    let mut angle = 30.0f32;
    let mut image_path = String::new();
    let mut tile = false;
    let mut color = (150u8, 150u8, 150u8);
    for p in param.split(',') {
        let p = p.trim();
        if let Some(v) = p.strip_prefix("opacity=") { opacity = v.parse::<f32>().unwrap_or(0.22).clamp(0.02, 1.0); }
        if let Some(v) = p.strip_prefix("size=") { font_px = v.parse().unwrap_or(48).clamp(8, 240); }
        if let Some(v) = p.strip_prefix("angle=") { angle = v.parse().unwrap_or(30.0); }
        if let Some(v) = p.strip_prefix("image=") { image_path = v.to_string(); }
        if p.eq_ignore_ascii_case("tile") { tile = true; }
        if let Some(v) = p.strip_prefix("color=") {
            if let Some(h) = v.strip_prefix('#').and_then(|s| if s.len() == 6 {
                Some((u8::from_str_radix(&s[0..2], 16).ok()?, u8::from_str_radix(&s[2..4], 16).ok()?, u8::from_str_radix(&s[4..6], 16).ok()?))
            } else { None }) { color = h; }
        }
    }
    let img_data = if !image_path.is_empty() {
        Some(image::open(&image_path).map_err(|e| format!("无法读取水印图片：{}", e))?.to_rgba8())
    } else { None };
    let mut count = 0usize;
    for (_, pid) in doc.get_pages() {
        let (x0, y0, x1, y1) = doc.get_dictionary(pid).map(page_box).unwrap_or((0.0, 0.0, 595.0, 842.0));
        let (w, h) = (x1 - x0, y1 - y0);
        ensure_opacity_gs(doc, pid, opacity);
        let (name, iw, ih) = if let Some(im) = &img_data {
            let name = embed_rgba(doc, pid, im.as_raw(), im.width(), im.height(), "WM")?;
            let scale = (w * 0.45 / im.width() as f32).min(h * 0.45 / im.height() as f32);
            (name, im.width() as f32 * scale, im.height() as f32 * scale)
        } else {
            let (tw, th, rgba) = render_text_rgba(text, font_px, color).unwrap_or((100, 30, vec![150, 150, 150, 90]));
            let name = embed_rgba(doc, pid, &rgba, tw, th, "WM")?;
            (name, tw as f32, th as f32)
        };
        let mut overlay = String::new();
        let rad = angle.to_radians();
        if tile {
            let step_x = iw * 1.6 + 40.0;
            let step_y = ih * 1.6 + 40.0;
            let mut y = y0 + 20.0;
            while y < y1 {
                let mut x = x0 + 20.0;
                while x < x1 {
                    overlay.push_str(&format!("q /GSWS gs {:.5} {:.5} {:.5} {:.5} {:.2} {:.2} cm /{} Do Q\n",
                        rad.cos(), rad.sin(), -rad.sin(), rad.cos(), x, y,
                        String::from_utf8_lossy(&name)));
                    x += step_x;
                }
                y += step_y;
            }
        } else {
            let cx = (x0 + x1) / 2.0 - iw / 2.0;
            let cy = (y0 + y1) / 2.0 - ih / 2.0;
            overlay.push_str(&format!("q /GSWS gs {:.5} {:.5} {:.5} {:.5} {:.2} {:.2} cm /{} Do Q\n",
                rad.cos(), rad.sin(), -rad.sin(), rad.cos(), cx, cy, String::from_utf8_lossy(&name)));
        }
        doc.add_page_contents(pid, overlay.into_bytes()).map_err(|e| e.to_string())?;
        count += 1;
    }
    log(format!("添加水印：{} 页（内容={} 透明度={:.2} 平铺={}）", count, text, opacity, tile));
    Ok(())
}

/// 添加页码 / 页眉页脚（共用文字位图渲染）
fn tool_add_page_label(doc: &mut Document, param: &str, keywords: &str, header_footer: bool, log: &LogFn) -> Result<(), String> {
    let mut pos = "bottom-center".to_string();
    let mut size = 12i32;
    let mut start = 1i64;
    let mut fmt = "{n}".to_string();
    let mut header = String::new();
    let mut footer = String::new();
    for p in param.split(';') {
        let p = p.trim();
        if let Some((k, v)) = p.split_once('=') {
            match k.trim().to_lowercase().as_str() {
                "pos" => pos = v.trim().into(),
                "size" => size = v.trim().parse().unwrap_or(12).clamp(6, 72),
                "start" => start = v.trim().parse().unwrap_or(1),
                "format" => fmt = v.trim().into(),
                "header" => header = v.trim().into(),
                "footer" => footer = v.trim().into(),
                _ => {}
            }
        }
    }
    let pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
    let total = pages.len();
    let mut count = 0usize;
    for (idx, (_, pid)) in pages.iter().enumerate() {
        let (x0, y0, x1, y1) = doc.get_dictionary(*pid).map(page_box).unwrap_or((0.0, 0.0, 595.0, 842.0));
        let (w, h) = (x1 - x0, y1 - y0);
        ensure_opacity_gs(doc, *pid, 0.85);
        let text = if header_footer {
            let mut s = String::new();
            if !header.is_empty() { s.push_str(&header); }
            if !footer.is_empty() {
                if !s.is_empty() { s.push_str("  |  "); }
                s.push_str(&footer);
            }
            if s.is_empty() { s.push_str(keywords); }
            s
        } else {
            fmt.replace("{n}", &(idx as i64 + start).to_string()).replace("{total}", &total.to_string())
        };
        if text.trim().is_empty() { continue; }
        let (tw, th, rgba) = render_text_rgba(&text, size, (60, 60, 60)).unwrap_or((80, 20, vec![60, 60, 60, 255]));
        let name = embed_rgba(doc, *pid, &rgba, tw, th, "PN")?;
        let (px, py) = match pos.as_str() {
            "bottom-right" => (x1 - tw as f32 - 24.0, y0 + 20.0),
            "bottom-left" => (x0 + 24.0, y0 + 20.0),
            "top-left" => (x0 + 24.0, y1 - th as f32 - 20.0),
            "top-right" => (x1 - tw as f32 - 24.0, y1 - th as f32 - 20.0),
            "top-center" => ((x0 + x1) / 2.0 - tw as f32 / 2.0, y1 - th as f32 - 20.0),
            _ => ((x0 + x1) / 2.0 - tw as f32 / 2.0, y0 + 20.0),
        };
        let overlay = format!("q /GSWS gs 1 0 0 1 {:.2} {:.2} cm /{} Do Q\n",
            px, py, String::from_utf8_lossy(&name));
        doc.add_page_contents(*pid, overlay.into_bytes()).map_err(|e| e.to_string())?;
        count += 1;
    }
    log(format!("{}：{} 页（位置={}）", if header_footer { "添加页眉页脚" } else { "添加页码" }, count, pos));
    Ok(())
}

#[derive(Clone)]
struct Cell { x: f32, y: f32, text: String }

/// 从 PDF 内容流按坐标提取文本行，输出 .xlsx
fn tool_pdf_to_xlsx(doc: &Document, src: &Path, settings: &Settings, log: &LogFn) -> Result<PathBuf, String> {
    let mut rows: Vec<(f32, Vec<Cell>)> = Vec::new();
    for (_, pid) in doc.get_pages() {
        for cid in doc.get_page_contents(pid) {
            let Ok(obj) = doc.get_object(cid) else { continue };
            let Ok(st) = obj.as_stream() else { continue };
            let Ok(content) = st.get_plain_content() else { continue };
            let text = String::from_utf8_lossy(&content);
            let mut cur_x = 50.0f32; let mut cur_y = 760.0f32;
            for line in text.lines() {
                let t = line.trim();
                let parts: Vec<&str> = t.split_whitespace().collect();
                // 兼容 Td / TD / Tm 出现在行中或行尾（如 "BT /F1 14 Tf 72 760 Td (text) Tj"）
                for (idx, op) in parts.iter().enumerate() {
                    if matches!(*op, "Td" | "TD" | "Tm") && idx >= 2 {
                        if let (Ok(x), Ok(y)) = (parts[idx - 2].parse::<f32>(), parts[idx - 1].parse::<f32>()) {
                            if *op == "Tm" || idx == 2 { cur_x = x; cur_y = y; }
                            else { cur_x += x; cur_y += y; }
                        }
                    }
                }
                let s = crate::pdf_engine::extract_display_text(line);
                if !s.trim().is_empty() {
                    let key = (cur_y / 6.0).round() * 6.0;
                    if let Some((_, cells)) = rows.iter_mut().find(|(ry, _)| (*ry - key).abs() < 6.0) {
                        cells.push(Cell { x: cur_x, y: key, text: s.trim().to_string() });
                    } else {
                        rows.push((key, vec![Cell { x: cur_x, y: key, text: s.trim().to_string() }]));
                    }
                    cur_x += s.chars().count() as f32 * 6.0;
                }
            }
        }
    }
    rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (_, cells) in &mut rows { cells.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal)); }
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("pdf");
    let parent = if settings.output_mode == "folder" { PathBuf::from(&settings.output_dir) }
        else { src.parent().unwrap_or(Path::new(".")).to_path_buf() };
    std::fs::create_dir_all(&parent).ok();
    let dst = parent.join(format!("{}{}.xlsx", stem, settings.output_suffix));
    write_xlsx(&dst, &rows).map_err(|e| format!("写出 XLSX 失败：{}", e))?;
    log(format!("PDF 转 Excel：提取 {} 行 → {}", rows.len(), dst.display()));
    Ok(dst)
}

fn write_xlsx(dst: &Path, rows: &[(f32, Vec<Cell>)]) -> std::io::Result<()> {
    let mut sheet = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    sheet.push_str("<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>");
    for (ri, (_, cells)) in rows.iter().enumerate() {
        sheet.push_str(&format!("<row r=\"{}\">", ri + 1));
        for (ci, cell) in cells.iter().enumerate() {
            let col = excel_col(ci);
            let text = cell.text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
                .replace('"', "&quot;").replace('\'', "&apos;");
            sheet.push_str(&format!("<c r=\"{}{}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                col, ri + 1, text));
        }
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData></worksheet>");
    let files: Vec<(&str, String)> = vec![
        ("[Content_Types].xml", "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>".into()),
        ("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>".into()),
        ("xl/workbook.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"PDF提取\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>".into()),
        ("xl/_rels/workbook.xml.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>".into()),
        ("xl/worksheets/sheet1.xml", sheet),
    ];
    let file = std::fs::File::create(dst)?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, content) in files {
        zip.start_file(name, opts).map_err(std::io::Error::other)?;
        use std::io::Write;
        zip.write_all(content.as_bytes())?;
    }
    zip.finish()?;
    Ok(())
}

fn excel_col(mut i: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (i % 26) as u8) as char);
        if i < 26 { break; }
        i = i / 26 - 1;
    }
    s
}

/// 多文件合并 / 交叉合并
pub fn merge_pdfs(files: &[PathBuf], interleave: bool, settings: &Settings, log: &LogFn) -> Result<PathBuf, String> {
    if files.len() < 2 { return Err("合并至少需要 2 个 PDF 文件".into()); }
    let mut out = Document::new();
    let mut map = std::collections::HashMap::new();
    let mut seq: Vec<ObjectId> = Vec::new();
    let mut per_file: Vec<Vec<ObjectId>> = Vec::new();
    for f in files {
        let doc = Document::load(f).map_err(|e| format!("无法打开 {}：{}", f.display(), e))?;
        let pages = doc.get_pages();
        let mut ids = Vec::new();
        for n in 1..=pages.len() {
            ids.push(clone_page_into(&doc, &mut out, pages[&(n as u32)], &mut map)?);
        }
        per_file.push(ids);
    }
    if interleave {
        let max_len = per_file.iter().map(|v| v.len()).max().unwrap_or(0);
        for i in 0..max_len {
            for v in &per_file { if let Some(&id) = v.get(i) { seq.push(id); } }
        }
    } else {
        for v in per_file { seq.extend(v); }
    }
    let pages_id = add_object(&mut out, Object::Dictionary({
        let mut d = Dictionary::new();
        d.set(b"Type", Object::Name(b"Pages".to_vec()));
        d.set(b"Kids", Object::Array(seq.iter().map(|id| Object::Reference(*id)).collect()));
        d.set(b"Count", seq.len() as i64);
        d
    }));
    for id in &seq {
        if let Ok(p) = out.get_dictionary_mut(*id) { p.set(b"Parent", Object::Reference(pages_id)); }
    }
    let cat_id = add_object(&mut out, Object::Dictionary({
        let mut d = Dictionary::new();
        d.set(b"Type", Object::Name(b"Catalog".to_vec()));
        d.set(b"Pages", Object::Reference(pages_id));
        d
    }));
    out.trailer.set(b"Root", Object::Reference(cat_id));
    let first = &files[0];
    let suffix = if interleave { format!("{}_交叉合并", settings.output_suffix) }
        else { format!("{}_合并", settings.output_suffix) };
    let dst = save_doc(&out, first, settings, Some(&suffix))?;
    log(format!("{}：{} 个文件 → {} 页 → {}", tool_label(if interleave { "interleave" } else { "merge" }),
        files.len(), seq.len(), dst.display()));
    Ok(dst)
}

/// 工具箱统一入口，返回输出文件列表（拆分可能产生多个）
pub fn run_pdf_tool(src: &Path, opts: &TaskOptions, settings: &Settings, log: &LogFn) -> Result<Vec<PathBuf>, String> {
    let tool = if !opts.pdf_tool.is_empty() { opts.pdf_tool.as_str() } else { opts.method.as_str() };
    let param = &opts.pdf_param;
    let region = opts.regions().into_iter().next();
    if tool == "pdf-to-xlsx" {
        let doc = Document::load(src).map_err(|e| format!("无法打开 PDF：{}", e))?;
        return tool_pdf_to_xlsx(&doc, src, settings, log).map(|p| vec![p]);
    }
    let mut doc = Document::load(src).map_err(|e| format!("无法打开 PDF：{}", e))?;
    match tool {
        "scan-clean" => tool_scan_clean(&mut doc, param, log)?,
        "colored-handwriting" => tool_colored_handwriting(&mut doc, param, region, log)?,
        "page-ops" => { let p = tool_page_ops(&mut doc, param, region, settings, src, log)?; return Ok(vec![p]); }
        "compress" => tool_compress(&mut doc, param, log)?,
        "add-watermark" => tool_add_watermark(&mut doc, param, &opts.keywords, log)?,
        "add-page-number" => tool_add_page_label(&mut doc, param, "", false, log)?,
        "add-header-footer" => tool_add_page_label(&mut doc, param, &opts.keywords, true, log)?,
        _ => return Err(format!("未知 PDF 工具：{}", tool)),
    }
    let suffix = if tool == "compress" { Some("_优化") } else { None };
    Ok(vec![save_doc(&doc, src, settings, suffix)?])
}

pub fn is_pdf_tool(op: &str) -> bool {
    matches!(op, "pdf-tool" | "pdf_tool")
}

pub fn is_multi_pdf_tool(opts: &TaskOptions) -> Option<bool> {
    if !is_pdf_tool(&opts.op) { return None; }
    let tool = if !opts.pdf_tool.is_empty() { opts.pdf_tool.as_str() } else { opts.method.as_str() };
    match tool {
        "merge" => Some(false),
        "interleave" => Some(true),
        _ => None,
    }
}

pub fn ext_matches(src: &Path) -> bool {
    ext_of(src) == "pdf"
}
