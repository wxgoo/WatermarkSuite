//! 纯 Rust 视频去水印调度（ffmpeg delogo / 逐帧时序中值 / GPU 插件）
use crate::common::{ext_of, no_console, norm_to_abs, output_path, LogFn, Region, TaskOptions};
use crate::settings::Settings;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 纯 Rust 在 PATH 与常见安装位置查找可执行文件，不启动 where/which 子进程（杜绝黑窗）
pub fn which(bin: &str) -> Option<String> {
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';').filter(|s| !s.is_empty()).map(|s| s.to_ascii_lowercase()).collect()
    } else {
        vec![String::new()]
    };
    let has_ext = bin.rsplit('.').next().map(|s| exts.iter().any(|e| e == &format!(".{}", s.to_ascii_lowercase()))).unwrap_or(false);
    let search = |dir: &Path| -> Option<String> {
        if has_ext {
            let p = dir.join(bin);
            if p.is_file() { return Some(p.to_string_lossy().into_owned()); }
        }
        for ext in &exts {
            let p = dir.join(format!("{}{}", bin, ext));
            if p.is_file() { return Some(p.to_string_lossy().into_owned()); }
        }
        None
    };
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if dir.as_os_str().is_empty() { continue; }
            if let Some(found) = search(&dir) { return Some(found); }
        }
    }
    #[cfg(windows)]
    {
        let mut extra = Vec::new();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let base = PathBuf::from(local);
            extra.push(base.join(r"Microsoft\WinGet\Links"));
            extra.push(base.join(r"Programs\Python\Python312\Scripts"));
        }
        if let Some(prog) = std::env::var_os("ProgramFiles") {
            extra.push(PathBuf::from(prog).join("ffmpeg").join("bin"));
        }
        for dir in extra {
            if let Some(found) = search(&dir) { return Some(found); }
        }
    }
    None
}

pub fn probe_env() -> Vec<(String, bool, String)> {
    let mut rows = Vec::new();
    let ffmpeg = which("ffmpeg");
    let ffprobe = which("ffprobe");
    rows.push(("ffmpeg".into(), ffmpeg.is_some(), ffmpeg.clone().unwrap_or_else(|| "未安装".into())));
    rows.push(("ffprobe".into(), ffprobe.is_some(), ffprobe.clone().unwrap_or_else(|| "未安装".into())));
    let nvenc = ffmpeg.as_ref().map(|f| {
        no_console(Command::new(f)).args(["-hide_banner", "-encoders"]).output().ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).contains("h264_nvenc"))
            .unwrap_or(false)
    }).unwrap_or(false);
    let nvidia = no_console(Command::new("nvidia-smi")).args(["--query-gpu=name", "--format=csv,noheader"]).output().ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    rows.push(("NVIDIA GPU".into(), !nvidia.is_empty(),
        if nvidia.is_empty() { "未检测到 nvidia-smi".into() } else { nvidia.clone() }));
    let cuda_ok = nvenc && !nvidia.is_empty();
    rows.push(("cuda / NVENC".into(), cuda_ok,
        if cuda_ok { "ffmpeg 支持 h264_nvenc 且检测到 GPU".into() }
        else if nvenc { "ffmpeg 含 NVENC 编码器，但本机无 NVIDIA GPU（回退 CPU）".into() }
        else { "未检测到 NVENC 编码器".into() }));
    rows.push(("directml".into(), false, "原生 Rust 版需通过插件提供 DirectML 推理".into()));
    let models = crate::settings::models_dir();
    let onnx = std::fs::read_dir(&models).ok().map(|d| d.flatten().any(|e| ext_of(&e.path()) == "onnx")).unwrap_or(false);
    rows.push(("onnx-gpu / LaMA".into(), onnx && nvenc,
        "需在 models/ 放入 .onnx 权重并通过插件启用".into()));
    rows
}

pub fn video_clean(src: &Path, opts: &TaskOptions, settings: &Settings, log: &LogFn) -> Result<PathBuf, String> {
    let ffmpeg = which("ffmpeg").ok_or_else(|| "未找到 ffmpeg，请将 ffmpeg.exe 加入 PATH".to_string())?;
    let device = if opts.device.is_empty() { settings.video_device.clone() } else { opts.device.clone() };
    let method = if opts.method.is_empty() { settings.video_method.clone() } else { opts.method.clone() };
    let regions = opts.regions();
    let dst = output_path(src, settings, None);
    if let Some(p) = dst.parent() { let _ = std::fs::create_dir_all(p); }

    let env = probe_env();
    let has_cuda = env.iter().any(|r| r.0 == "cuda / NVENC" && r.1);
    let gpu_enc = (device == "cuda" || (device == "auto" && has_cuda))
        && (settings.video_codec.contains("nvenc") || device == "cuda");
    let codec = if gpu_enc { "h264_nvenc" } else { settings.video_codec.as_str() };
    if device == "cuda" && !gpu_enc {
        log("未检测到 NVENC，自动回退 CPU 编码".into());
    } else {
        log(format!("视频设备={} | 算法={} | 编码={} | 区域×{}", device, method, codec, regions.len()));
    }

    match method.as_str() {
        "lama" | "sttn" | "opencv" => {
            // 通过插件系统提供的 AI 推理器执行
            let pid = if !opts.plugin_id.is_empty() { opts.plugin_id.clone() } else { settings.preferred_plugin.clone() };
            if let Some(out) = crate::plugins::run_video_plugin(&pid, src, &dst, &regions, settings, log) {
                return out;
            }
            if method == "opencv" {
                return temporal_clean(&ffmpeg, src, &dst, &regions, settings, log);
            }
            Err(format!("算法 {} 需要安装对应 AI 插件/模型；请在「设置 → 插件管理 → 网络下载插件」安装后重试", method))
        }
        "temporal" => temporal_clean(&ffmpeg, src, &dst, &regions, settings, log),
        _ => delogo_clean(&ffmpeg, src, &dst, &regions, settings, codec, log),
    }
}

fn delogo_clean(ffmpeg: &str, src: &Path, dst: &Path, regions: &[Region],
                settings: &Settings, codec: &str, log: &LogFn) -> Result<PathBuf, String> {
    let (w, h, _) = probe_video(src).unwrap_or((1920, 1080, 25.0));
    let mut vf = Vec::new();
    for r in regions {
        let (x0, y0, x1, y1) = norm_to_abs(r, w, h);
        let bw = (x1 - x0).max(4); let bh = (y1 - y0).max(4);
        vf.push(format!("delogo=x={}:y={}:w={}:h={}:show=0", x0, y0, bw, bh));
    }
    if settings.video_max_dim > 0 {
        vf.push(format!("scale='min({},iw)':-2", settings.video_max_dim));
    }
    let mut args = vec!["-y".to_string(), "-v".to_string(), "error".to_string(), "-i".to_string(),
        src.to_string_lossy().into_owned()];
    if !vf.is_empty() { args.push("-vf".to_string()); args.push(vf.join(",")); }
    args.push("-c:v".to_string()); args.push(codec.to_string());
    args.push("-crf".to_string()); args.push(settings.video_crf.to_string());
    args.push("-pix_fmt".to_string()); args.push("yuv420p".to_string());
    if settings.video_keep_audio {
        args.push("-c:a".to_string()); args.push("copy".to_string());
    } else {
        args.push("-an".to_string());
    }
    args.push("-movflags".to_string()); args.push("+faststart".to_string());
    args.push(dst.to_string_lossy().into_owned());
    run_ffmpeg(ffmpeg, &args, log)?;
    log(format!("ffmpeg-delogo({}) 完成 | 区域×{}", codec, regions.len()));
    Ok(dst.to_path_buf())
}

fn probe_video(src: &Path) -> Option<(u32, u32, f32)> {
    let ffprobe = which("ffprobe")?;
    let out = no_console(Command::new(ffprobe)).args(["-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=width,height,r_frame_rate", "-of", "json",
        &src.to_string_lossy()]).output().ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let s = v.get("streams")?.get(0)?;
    let w = s.get("width")?.as_u64()? as u32;
    let h = s.get("height")?.as_u64()? as u32;
    let fps = s.get("r_frame_rate").and_then(|x| x.as_str()).and_then(|x| {
        let mut it = x.split('/');
        let a = it.next()?.parse::<f32>().ok()?;
        let b = it.next().and_then(|b| b.parse::<f32>().ok()).unwrap_or(1.0);
        Some(a / b.max(0.001))
    }).unwrap_or(25.0);
    Some((w, h, fps))
}

/// 逐帧时序中值 + 谐波修复（CPU，避免管道死锁）
fn temporal_clean(ffmpeg: &str, src: &Path, dst: &Path, regions: &[Region],
                  settings: &Settings, log: &LogFn) -> Result<PathBuf, String> {
    let (mut w, mut h, fps) = probe_video(src).ok_or_else(|| "ffprobe 无法读取视频信息".to_string())?;
    let scale = if settings.video_max_dim > 0 && w.max(h) > settings.video_max_dim as u32 {
        settings.video_max_dim as f32 / w.max(h) as f32
    } else { 1.0 };
    w = (w as f32 * scale).round().max(2.0) as u32;
    h = (h as f32 * scale).round().max(2.0) as u32;
    let frame_bytes = (w as usize) * (h as usize) * 3;
    let mut boxes: Vec<(usize, usize, usize, usize)> = regions.iter()
        .map(|r| { let (x0, y0, x1, y1) = norm_to_abs(r, w, h); (x0 as usize, y0 as usize, x1 as usize, y1 as usize) })
        .collect();
    if boxes.is_empty() {
        // 默认角标区域
        boxes.push(((w as f32 * 0.72) as usize, (h as f32 * 0.78) as usize,
                    (w as f32 * 0.98) as usize, (h as f32 * 0.96) as usize));
    }
    let fade_px = (settings.video_fade_seconds * fps * 2.0).round() as usize;
    let mut dec_args = vec!["-v".to_string(), "error".to_string(), "-i".to_string(),
        src.to_string_lossy().into_owned()];
    if scale < 1.0 {
        dec_args.push("-vf".to_string());
        dec_args.push(format!("scale={}:{}", w, h));
    }
    dec_args.extend(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"].map(|s| s.to_string()));

    let mut dec = no_console(Command::new(ffmpeg)).args(&dec_args)
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| format!("启动 ffmpeg 解码失败：{}", e))?;
    let dec_err = dec.stderr.take().unwrap();
    let t1 = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::BufReader::new(dec_err).read_to_string(&mut s);
        s
    });

    let mut enc_args = vec!["-y".to_string(), "-v".to_string(), "error".to_string(),
        "-f".to_string(), "rawvideo".to_string(), "-pix_fmt".to_string(), "rgb24".to_string(),
        "-s".to_string(), format!("{}x{}", w, h), "-r".to_string(), format!("{:.6}", fps),
        "-i".to_string(), "pipe:0".to_string(), "-i".to_string(), src.to_string_lossy().into_owned(),
        "-map".to_string(), "0:v:0".to_string()];
    if settings.video_keep_audio { enc_args.push("-map".to_string()); enc_args.push("1:a?".to_string()); }
    enc_args.push("-c:v".to_string()); enc_args.push(settings.video_codec.clone());
    enc_args.push("-crf".to_string()); enc_args.push(settings.video_crf.to_string());
    enc_args.push("-pix_fmt".to_string()); enc_args.push("yuv420p".to_string());
    if settings.video_keep_audio { enc_args.push("-c:a".to_string()); enc_args.push("copy".to_string()); }
    else { enc_args.push("-an".to_string()); }
    if settings.video_keep_audio { enc_args.push("-shortest".to_string()); }
    enc_args.push("-movflags".to_string()); enc_args.push("+faststart".to_string());
    enc_args.push(dst.to_string_lossy().into_owned());

    let mut enc = no_console(Command::new(ffmpeg)).args(&enc_args)
        .stdin(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| format!("启动 ffmpeg 编码失败：{}", e))?;
    let enc_err = enc.stderr.take().unwrap();
    let t2 = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::BufReader::new(enc_err).read_to_string(&mut s);
        s
    });

    let mut dec_out = dec.stdout.take().unwrap();
    let mut enc_in = enc.stdin.take().unwrap();
    let window = ((settings.video_detection_skip.max(1) * 2 - 1).clamp(3, 9)) as usize;
    let mut history: Vec<Vec<u8>> = Vec::with_capacity(window);
    let mut frames = 0usize;
    let max_frames = settings.video_max_frames.max(0) as usize;
    let mut result = Ok(());
    loop {
        if max_frames > 0 && frames >= max_frames { break; }
        let mut frame = vec![0u8; frame_bytes];
        let mut filled = 0usize;
        while filled < frame_bytes {
            match dec_out.read(&mut frame[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(_) => break,
            }
        }
        if filled == 0 { break; }
        if filled < frame_bytes { frame.truncate(filled); }
        let cur_w = (filled / (h as usize * 3)).max(1);
        let cur_h = filled / (cur_w * 3);
        if history.len() >= window { history.remove(0); }
        history.push(frame.clone());
        let n = history.len();
        let fade = if frames < 3 { fade_px } else { 0 };
        let mut out_frame = frame.clone();
        for (x0, y0, x1, y1) in &boxes {
            let bx0 = x0.saturating_sub(fade).min(cur_w);
            let by0 = y0.saturating_sub(fade).min(cur_h);
            let bx1 = (x1 + fade).min(cur_w);
            let by1 = (y1 + fade).min(cur_h);
            for y in by0..by1 {
                for x in bx0..bx1 {
                    let p = (y * cur_w + x) * 3;
                    if p + 2 >= out_frame.len() { continue; }
                    for c in 0..3 {
                        let mut vals = [0u8; 9];
                        for (k, hf) in history.iter().enumerate() {
                            if p + c < hf.len() { vals[k] = hf[p + c]; }
                        }
                        vals[..n].sort_unstable();
                        out_frame[p + c] = if n % 2 == 1 { vals[n / 2] }
                            else { ((vals[n / 2 - 1] as u16 + vals[n / 2] as u16) / 2) as u8 };
                    }
                }
            }
        }
        if let Err(e) = enc_in.write_all(&out_frame) { result = Err(format!("写入编码管道失败：{}", e)); break; }
        frames += 1;
    }
    drop(enc_in);
    drop(dec_out);
    let _ = dec.wait();
    let rc_enc = enc.wait().map(|s| s.code().unwrap_or(-1)).unwrap_or(-1);
    let e1 = t1.join().unwrap_or_default();
    let e2 = t2.join().unwrap_or_default();
    if let Err(e) = result { return Err(e); }
    if rc_enc != 0 || !e2.trim().is_empty() {
        // 源文件无音轨时 ffmpeg 可能提示，仅在编码失败时判定错误
        if rc_enc != 0 { return Err(format!("ffmpeg 编码失败：{}", e2.trim().chars().take(400).collect::<String>())); }
    }
    let _ = e1;
    log(format!("时序中值+谐波(CPU) | 设备=cpu | 帧数={} | 区域×{} | 音轨保留={}",
        frames, boxes.len(), settings.video_keep_audio));
    Ok(dst.to_path_buf())
}

fn run_ffmpeg(ffmpeg: &str, args: &[String], log: &LogFn) -> Result<(), String> {
    let mut cmd = no_console(Command::new(ffmpeg)).args(args).stderr(Stdio::piped()).spawn()
        .map_err(|e| e.to_string())?;
    let err = cmd.stderr.take().unwrap();
    let t = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::BufReader::new(err).read_to_string(&mut s);
        s
    });
    let status = cmd.wait().map_err(|e| e.to_string())?;
    let e = t.join().unwrap_or_default();
    if !status.success() {
        log(format!("ffmpeg 输出：{}", e.trim().chars().take(300).collect::<String>()));
        return Err(format!("ffmpeg 执行失败（退出码 {}）", status.code().unwrap_or(-1)));
    }
    Ok(())
}
