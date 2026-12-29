//! WatermarkSuite · Rust 原生水印清理集成工作台（单文件 exe，无 bat/ps，无黑色控制台窗口）
#![cfg_attr(windows, windows_subsystem = "windows")]

mod ai_local;
mod catalog;
mod common;
mod convert_engine;
mod md_render;
mod native;
mod pdf_engine;
mod pdf_tools;
mod pipeline;
mod plugins;
mod settings;
mod ui;
mod update;
mod video_engine;
mod word_engine;
mod workflows;

use common::{collect_files, make_logger, TaskOptions};
use settings::Settings;
use std::path::PathBuf;

#[cfg(windows)]
unsafe extern "system" {
    fn SetConsoleOutputCP(codepage: u32) -> i32;
    fn SetConsoleCP(codepage: u32) -> i32;
    fn AttachConsole(process_id: u32) -> i32;
}

fn main() -> Result<(), eframe::Error> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--apply-update") {
        #[cfg(windows)]
        if let (Some(pid), Some(exe)) = (args.get(pos + 1).and_then(|s| s.parse::<u32>().ok()), args.get(pos + 2)) {
            let _ = update::apply_update_and_restart(pid, std::path::Path::new(exe));
        }
        std::process::exit(0);
    }
    update::cleanup_leftovers();
    #[cfg(windows)]
    unsafe {
        // GUI 启动不创建黑色控制台；命令行启动时附着到已有终端以保证 UTF-8 输出
        if args.len() > 1 { AttachConsole(0xFFFFFFFF); }
        SetConsoleOutputCP(65001);
        SetConsoleCP(65001);
    }
    let settings = Settings::load();
    settings.ensure_dirs();
    plugins::ensure_layout();

    if args.len() <= 1 || args.iter().any(|a| a == "--settings-gui") {
        return run_gui(args.iter().any(|a| a == "--settings-gui"));
    }
    run_cli(&args, &settings);
    Ok(())
}

fn run_gui(open_settings: bool) -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([960.0, 620.0])
            .with_title(format!("{} v{}", settings::APP_TITLE, settings::APP_VERSION)),
        ..Default::default()
    };
    eframe::run_native("WatermarkSuite", options,
        Box::new(move |cc| Ok(Box::new(ui::App::new_with_settings(cc, open_settings)))))
}

fn run_cli(args: &[String], settings: &Settings) {
    let get = |flag: &str| -> Option<String> {
        args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
    };
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let log = make_logger(None);

    if has("--check") {
        log(format!("{} v{}", settings::APP_TITLE, settings::APP_VERSION));
        for (k, ok, detail) in video_engine::probe_env() {
            log(format!("  {:<16} {} {}", k, if ok { "OK" } else { "--" }, detail));
        }
        log(format!("  插件目录：{}", settings::plugins_dir().display()));
        return;
    }
    if has("--check-update") {
        match update::check_latest() {
            Ok(info) => {
                log(format!("最新版本：v{}（来源：{}）", info.version, info.source));
                log(format!("  名称：{}", info.name));
                if !info.published_at.is_empty() { log(format!("  发布：{}", info.published_at)); }
                log(format!("  页面：{}", info.page_url));
                log(format!("  资产：{}", info.asset_url));
                log(format!("  当前：v{}，需更新：{}", settings::APP_VERSION,
                    update::is_newer(&info.version, settings::APP_VERSION)));
                if !info.notes.trim().is_empty() {
                    log(format!("  说明：{}", info.notes.replace('\n', " | ")));
                }
            }
            Err(e) => log(format!("检查更新失败：{}", e)),
        }
        return;
    }
    if has("--do-update") {
        match update::check_latest() {
            Ok(info) => {
                if !has("--force-update") && !update::is_newer(&info.version, settings::APP_VERSION) {
                    log(format!("当前 v{} 已是最新", settings::APP_VERSION));
                    return;
                }
                log(format!("正在下载并更新至 v{}（{}）…", info.version, info.source));
                let last = std::cell::Cell::new(0u32);
                match update::download_and_apply(&info, &|p| {
                    let pct = (p * 100.0) as u32;
                    if pct / 20 > last.get() / 20 {
                        log(format!("  下载进度：{}%", pct));
                        last.set(pct);
                    }
                }) {
                    Ok(()) => { log("更新包已就绪，正在替换并重启…".into()); return; }
                    Err(e) => log(format!("更新失败：{}", e)),
                }
            }
            Err(e) => log(format!("检查更新失败：{}", e)),
        }
        return;
    }
    if has("--formats") {
        for (src, dests) in convert_engine::conversion_matrix() {
            log(format!(".{} -> {}", src, dests.iter().map(|d| format!(".{}", d)).collect::<Vec<_>>().join(", ")));
        }
        return;
    }
    if has("--plugins") {
        let list = plugins::list_plugins();
        log(format!("已安装插件 {} 个：", list.len()));
        for p in list {
            let complete = plugins::dir_has_content(std::path::Path::new(&p.dir));
            log(format!("  {} | {} | {} | {} | enabled={} | {}",
                p.id, p.name, p.kind, p.dir, p.enabled,
                if complete { "文件完整" } else { "仅清单(缺少实际文件)" }));
        }
        return;
    }
    if has("--cleanup-plugins") {
        let (dirs, regs) = plugins::cleanup_duplicates();
        log(format!("已清理重复目录 {} 个、失效登记 {} 条", dirs, regs));
        return;
    }
    if has("--scan-plugins") {
        let dirs: Vec<PathBuf> = args.iter().skip(1)
            .filter(|a| !a.starts_with('-')).map(|s| PathBuf::from(s)).collect();
        for c in plugins::scan_local_candidates(&dirs) {
            log(format!("  {} | {} | {} | {}", c.hint, common::human_size(c.size), c.modified, c.path.display()));
        }
        return;
    }
    if let Some(path) = get("--install") {
        match plugins::install_from_path(PathBuf::from(&path).as_path(), "local", "", "", &log) {
            Ok(r) => log(format!("✓ 已安装插件：{} → {}", r.name, r.dir)),
            Err(e) => log(format!("✗ 安装失败：{}", e)),
        }
        return;
    }
    if let Some(url) = get("--download") {
        let sha = get("--sha256").unwrap_or_default();
        match plugins::install_from_url(&url, &url, &sha, &log) {
            Ok(r) => log(format!("✓ 已下载并安装插件：{} → {}", r.name, r.dir)),
            Err(e) => log(format!("✗ 下载失败：{}", e)),
        }
        return;
    }
    if let Some(wf_name) = get("--workflow") {
        let wf = match workflows::find(&wf_name) {
            Some(w) => w,
            None => {
                log(format!("找不到工作流：{}（可用：{}）", wf_name,
                    workflows::list().iter().map(|w| w.name.as_str()).collect::<Vec<_>>().join(" / ")));
                return;
            }
        };
        let files: Vec<PathBuf> = args.iter().skip(1)
            .filter(|a| !a.starts_with('-') && !a.ends_with("workflows.json"))
            .map(|s| PathBuf::from(s)).collect();
        let list = collect_files(&files, settings.recursive, &settings.output_suffix, settings.skip_processed);
        let results = workflows::run(&list, &wf, settings, &log, &|_| {});
        if results.iter().any(|r| r.is_err()) { std::process::exit(1); }
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--cli") {
        let files: Vec<PathBuf> = args.iter().skip(pos + 1)
            .take_while(|a| !a.starts_with('-'))
            .map(|s| PathBuf::from(s)).collect();
        let dest_fmt = get("--convert-to").unwrap_or_default();
        // 兼容旧用法：仅传 --convert-to 时自动按格式转换执行
        let op = match get("--op") {
            Some(v) => v,
            None if !dest_fmt.is_empty() => "convert".into(),
            None => "auto".into(),
        };
        let opts = TaskOptions {
            op,
            method: get("--method").unwrap_or_default(),
            device: get("--device").unwrap_or_default(),
            rects: get("--rects").unwrap_or_default(),
            template: get("--template").unwrap_or_default(),
            keywords: get("--keywords").unwrap_or_default(),
            dest_fmt,
            plugin_id: get("--plugin").unwrap_or_default(),
            pdf_tool: get("--pdf-tool").unwrap_or_default(),
            pdf_param: get("--pdf-param").unwrap_or_default(),
        };
        let list = collect_files(&files, settings.recursive, &settings.output_suffix, settings.skip_processed);
        let results = pipeline::run_batch(&list, &opts, settings, &log);
        if results.iter().any(|r| r.is_err()) {
            std::process::exit(1);
        }
        return;
    }
    log("用法：WatermarkSuite [--check] [--formats] [--plugins] [--workflow 名称 文件...] [--cli 文件... --op ... --pdf-tool 工具 --pdf-param 参数]".to_string());
}
