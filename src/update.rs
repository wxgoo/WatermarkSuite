//! 自动更新：读取 Gitee / GitHub 主仓库 Release，下载并自替换 exe（无 bat/ps）。
use serde_json::Value;

const GITEE_RELEASES: &str = "https://gitee.com/api/v5/repos/wxgoo/WatermarkSuite/releases";
const GITHUB_RELEASES: &str = "https://api.github.com/repos/wxgoo/WatermarkSuite/releases/latest";
const UA: &str = "WatermarkSuite-Updater/1.2.6";

#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub name: String,
    pub notes: String,
    pub page_url: String,
    pub asset_url: String,
    pub asset_name: String,
    pub source: &'static str,
    pub published_at: String,
}

pub fn parse_version(v: &str) -> (u32, u32, u32) {
    let digits: Vec<u32> = v.trim().trim_start_matches(['v', 'V'])
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect();
    (digits.first().copied().unwrap_or(0),
     digits.get(1).copied().unwrap_or(0),
     digits.get(2).copied().unwrap_or(0))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    parse_version(remote) > parse_version(current)
}

fn update_log(msg: &str) {
    let p = std::env::temp_dir().join("WatermarkSuite_update.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        use std::io::Write;
        let _ = writeln!(f, "[{}] {}", chrono::Local::now().format("%H:%M:%S"), msg);
    }
}

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(UA)
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())
}

fn clean_version(tag: &str, name: &str) -> String {
    let raw = if !tag.is_empty() { tag } else { name };
    raw.trim().trim_start_matches(['v', 'V']).to_string()
}

fn pick_asset(assets: &[Value]) -> Option<(String, String)> {
    // 优先 Windows zip 分发包，其次 exe，最后任意资产
    let candidates: Vec<(String, String)> = assets.iter().filter_map(|a| {
        let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let url = a.get("browser_download_url").or_else(|| a.get("download_url"))
            .and_then(|v| v.as_str()).unwrap_or("").to_string();
        if name.is_empty() || url.is_empty() { None } else { Some((name, url)) }
    }).collect();
    candidates.iter().find(|(n, _)| {
        let l = n.to_lowercase();
        l.contains("win64") && l.ends_with(".zip")
    }).or_else(|| candidates.iter().find(|(n, _)| n.to_lowercase().ends_with(".zip")))
      .or_else(|| candidates.iter().find(|(n, _)| n.to_lowercase().ends_with(".exe")))
      .or_else(|| candidates.first())
      .cloned()
}

fn check_gitee() -> Result<ReleaseInfo, String> {
    let c = client()?;
    let text = c.get(GITEE_RELEASES).send().map_err(|e| e.to_string())?
        .error_for_status().map_err(|e| e.to_string())?.text().map_err(|e| e.to_string())?;
    let arr: Vec<Value> = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    // Gitee 列表按创建时间升序返回，需自行选出语义版本号最高的 Release
    let rel = arr.iter()
        .filter(|r| r.get("prerelease").and_then(|v| v.as_bool()) != Some(true))
        .max_by_key(|r| {
            parse_version(&clean_version(
                r.get("tag_name").and_then(|v| v.as_str()).unwrap_or(""),
                r.get("name").and_then(|v| v.as_str()).unwrap_or(""),
            ))
        })
        .ok_or_else(|| "Gitee 暂无 Release".to_string())?;
    let tag = rel.get("tag_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let name = rel.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let assets: Vec<Value> = rel.get("assets").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let (asset_name, asset_url) = pick_asset(&assets).unwrap_or_default();
    let page_url = format!("https://gitee.com/wxgoo/WatermarkSuite/releases/tag/{}", tag);
    Ok(ReleaseInfo {
        version: clean_version(&tag, &name),
        tag, name,
        notes: rel.get("body").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        page_url, asset_url, asset_name,
        source: "Gitee",
        published_at: rel.get("created_at").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    })
}

fn check_github() -> Result<ReleaseInfo, String> {
    let c = client()?;
    let text = c.get(GITHUB_RELEASES).send().map_err(|e| e.to_string())?
        .error_for_status().map_err(|e| e.to_string())?.text().map_err(|e| e.to_string())?;
    let rel: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let tag = rel.get("tag_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let name = rel.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let assets: Vec<Value> = rel.get("assets").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let (asset_name, asset_url) = pick_asset(&assets).unwrap_or_default();
    Ok(ReleaseInfo {
        version: clean_version(&tag, &name),
        tag, name,
        notes: rel.get("body").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        page_url: rel.get("html_url").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        asset_url, asset_name,
        source: "GitHub",
        published_at: rel.get("published_at").and_then(|v| v.as_str()).unwrap_or("").to_string(),
    })
}

/// 先查 Gitee（国内快），再查 GitHub，选版本号更高的 Release。
pub fn check_latest() -> Result<ReleaseInfo, String> {
    let g = check_gitee();
    let h = check_github();
    match (g, h) {
        (Ok(a), Ok(b)) => {
            if parse_version(&b.version) > parse_version(&a.version) { Ok(b) } else { Ok(a) }
        }
        (Ok(a), Err(_)) => Ok(a),
        (Err(_), Ok(b)) => Ok(b),
        (Err(e1), Err(e2)) => Err(format!("无法连接更新源：Gitee({}) / GitHub({})", e1, e2)),
    }
}

/// 清理上次更新遗留的临时文件
pub fn cleanup_leftovers() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    for suffix in [".new", ".old"] {
        let p = exe.with_extension(format!("exe{}", suffix));
        if p != exe { let _ = std::fs::remove_file(p); }
    }
    let _ = dir;
}

fn find_new_exe(zip_path: &std::path::Path, progress: &dyn Fn(f32)) -> Result<std::path::PathBuf, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let target = (0..zip.len()).find(|&i| {
        zip.by_index(i).map(|f| {
            let n = f.name().replace('\\', "/");
            n.ends_with("/WatermarkSuite.exe") || n == "WatermarkSuite.exe"
        }).unwrap_or(false)
    }).ok_or_else(|| "更新包中未找到 WatermarkSuite.exe".to_string())?;
    let mut entry = zip.by_index(target).map_err(|e| e.to_string())?;
    let tmp = std::env::temp_dir().join(format!("WatermarkSuite_update_{}.exe", std::process::id()));
    let total = entry.size().max(1) as f32;
    let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64 * 1024];
    let mut done: u64 = 0;
    loop {
        let n = std::io::Read::read(&mut entry, &mut buf).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        std::io::Write::write_all(&mut out, &buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done as f32 / total);
    }
    drop(out);
    Ok(tmp)
}

/// 下载更新包并把新 exe 放到当前目录，随后启动它完成自替换。
pub fn download_and_apply(info: &ReleaseInfo, progress: &dyn Fn(f32)) -> Result<(), String> {
    if info.asset_url.is_empty() {
        return Err("该 Release 没有可下载的附件".into());
    }
    let c = client()?;
    let tmp_dir = std::env::temp_dir().join("WatermarkSuite_update");
    std::fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let pkg = tmp_dir.join(if info.asset_name.is_empty() { "update.zip" } else { &info.asset_name });
    let mut resp = c.get(&info.asset_url).send().map_err(|e| e.to_string())?
        .error_for_status().map_err(|e| e.to_string())?;
    let total = resp.content_length().unwrap_or(0) as f32;
    {
        let mut out = std::fs::File::create(&pkg).map_err(|e| e.to_string())?;
        let mut buf = [0u8; 64 * 1024];
        let mut done: u64 = 0;
        loop {
            let n = std::io::Read::read(&mut resp, &mut buf).map_err(|e| e.to_string())?;
            if n == 0 { break; }
            std::io::Write::write_all(&mut out, &buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            if total > 0.0 { progress((done as f32 / total) * 0.8); }
        }
    }
    let new_exe = if pkg.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("zip")).unwrap_or(false) {
        find_new_exe(&pkg, &|p| progress(0.8 + p * 0.2))?
    } else {
        pkg.clone()
    };
    let head = std::fs::read(&new_exe).map_err(|e| e.to_string())?;
    if head.len() < 2 || &head[..2] != b"MZ" {
        return Err("下载的更新文件不是有效的 Windows 可执行文件".into());
    }
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = current.parent().ok_or_else(|| "无法确定程序目录".to_string())?;
    let staged = dir.join("WatermarkSuite.exe.new");
    let _ = std::fs::remove_file(&staged);
    std::fs::copy(&new_exe, &staged).map_err(|e| format!("写入新版本失败：{}", e))?;
    let _ = std::fs::remove_file(&new_exe);
    progress(1.0);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = std::process::Command::new(&staged);
        cmd.arg("--apply-update").arg(std::process::id().to_string()).arg(&current);
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.spawn().map_err(|e| format!("启动更新进程失败：{}", e))?;
    }
    #[cfg(not(windows))]
    {
        let _ = (dir, current);
        return Err("自动替换仅支持 Windows".into());
    }
    Ok(())
}

/// 由 `--apply-update <旧进程PID> <正式exe路径>` 调用：等待旧进程退出后覆盖正式 exe 并重启。
#[cfg(windows)]
pub fn apply_update_and_restart(old_pid: u32, current_exe: &std::path::Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    unsafe extern "system" {
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> *mut std::ffi::c_void;
        fn WaitForSingleObject(handle: *mut std::ffi::c_void, milliseconds: u32) -> u32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }
    update_log(&format!("apply-update start pid={} target={}", old_pid, current_exe.display()));
    unsafe {
        let h = OpenProcess(SYNCHRONIZE, 0, old_pid);
        if !h.is_null() {
            let r = WaitForSingleObject(h, 15000);
            update_log(&format!("wait old process result={}", r));
            CloseHandle(h);
        }
    }
    let staged = current_exe.with_extension("exe.new");
    let backup = current_exe.with_extension("exe.old");
    if !staged.exists() { update_log("staged missing"); return Err("未找到待安装的新版本".into()); }
    let _ = std::fs::remove_file(&backup);
    // 旧进程已退出，可以安全改名与覆盖；本进程映像在 .new 上，用复制而非改名
    if std::fs::rename(current_exe, &backup).is_err() {
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::fs::rename(current_exe, &backup).map_err(|e| format!("替换旧版本失败：{}", e))?;
    }
    std::fs::copy(&staged, current_exe).map_err(|e| format!("安装新版本失败：{}", e))?;
    let _ = std::fs::remove_file(&backup);
    update_log("installed, restarting");
    let mut cmd = std::process::Command::new(current_exe);
    cmd.creation_flags(CREATE_NO_WINDOW);
    match cmd.spawn() {
        Ok(c) => update_log(&format!("restart spawned pid={}", c.id())),
        Err(e) => update_log(&format!("restart spawn failed: {}", e)),
    }
    Ok(())
}
