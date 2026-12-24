//! GitHub Release update checker, SHA-256 verifier, and atomic local self-updater
//! for macOS (.dmg -> .app) and Windows (portable .exe), with zero extra crate dependencies.
use serde::Serialize;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const RELEASE_API: &str = "https://api.github.com/repos/NeoNexusX/NeoKey/releases/latest";
const REPO_PREFIX: &str = "https://github.com/NeoNexusX/NeoKey/";
const API_PREFIX: &str = "https://api.github.com/repos/NeoNexusX/NeoKey/";
const OBJECTS_PREFIX: &str = "https://objects.githubusercontent.com/";

#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub available: bool,
    pub tag: String,
    pub title: String,
    pub notes: String,
    pub published_at: String,
    pub release_url: String,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    pub checksums_url: String,
    pub can_install: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateProgress {
    pub stage: &'static str,
    pub percent: Option<u8>,
    pub detail: Option<String>,
}

pub fn expected_asset_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "NeoKey.dmg"
    } else if cfg!(target_os = "windows") {
        "NeoKey.exe"
    } else {
        ""
    }
}

pub fn can_auto_install() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw
        .trim()
        .strip_prefix('v')
        .or_else(|| raw.trim().strip_prefix('V'))
        .unwrap_or(raw.trim());
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

pub fn is_allowed_url(url: &str) -> bool {
    url.starts_with(REPO_PREFIX)
        || url.starts_with(API_PREFIX)
        || url.starts_with(OBJECTS_PREFIX)
}

pub fn parse_sha256sums(content: &str, filename: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name == filename && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn parse_release_json(
    json_str: &str,
    current_version: &str,
    asset_target: &str,
) -> Result<UpdateInfo, String> {
    let root: Value = serde_json::from_str(json_str)
        .map_err(|e| format!("GitHub 发布信息解析失败 · {e}"))?;

    if root.get("draft").and_then(Value::as_bool).unwrap_or(false)
        || root
            .get("prerelease")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        return Err("最新 GitHub 发布为草稿或预发布版本。".into());
    }

    let tag = root
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "GitHub 发布缺少版本号标签。".to_owned())?
        .to_owned();

    let latest_version = tag
        .strip_prefix('v')
        .or_else(|| tag.strip_prefix('V'))
        .unwrap_or(&tag)
        .to_owned();

    let title = root
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("NeoKey {tag}"));

    let notes = root
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();

    let published_at = root
        .get("published_at")
        .and_then(Value::as_str)
        .map(|s| s.get(..10).unwrap_or(s).to_owned())
        .unwrap_or_default();

    let release_url = root
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|u| is_allowed_url(u))
        .unwrap_or("https://github.com/NeoNexusX/NeoKey/releases/latest")
        .to_owned();

    let mut asset_url = String::new();
    let mut asset_size = 0u64;
    let mut checksums_url = String::new();

    if let Some(assets) = root.get("assets").and_then(Value::as_array) {
        for asset in assets {
            let name = asset.get("name").and_then(Value::as_str).unwrap_or("");
            let url = asset
                .get("browser_download_url")
                .and_then(Value::as_str)
                .unwrap_or("");
            if !is_allowed_url(url) {
                continue;
            }
            if !asset_target.is_empty() && name == asset_target {
                asset_url = url.to_owned();
                asset_size = asset.get("size").and_then(Value::as_u64).unwrap_or(0);
            } else if name == "SHA256SUMS.txt" {
                checksums_url = url.to_owned();
            }
        }
    }

    let newer = is_newer(current_version, &latest_version);
    let has_assets = !asset_url.is_empty() && !checksums_url.is_empty();

    Ok(UpdateInfo {
        current_version: current_version.to_owned(),
        latest_version,
        available: newer && (has_assets || !can_auto_install()),
        tag,
        title,
        notes,
        published_at,
        release_url,
        asset_name: asset_target.to_owned(),
        asset_url,
        asset_size,
        checksums_url,
        can_install: can_auto_install() && has_assets,
    })
}

/// Pure-Rust streaming FIPS 180-4 SHA-256 implementation (zero extra crate dependencies).
struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bytes: u64,
}

impl Sha256 {
    const H0: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: Self::H0,
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (slot, chunk) in w[..16].iter_mut().zip(block.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for (&ki, &wi) in Self::K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(ki)
                .wrapping_add(wi);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                Self::compress(&mut self.state, &self.buf);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().expect("64-byte SHA-256 block");
            Self::compress(&mut self.state, block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finish_hex(mut self) -> String {
        let total_bits = self.total_bytes.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            Self::compress(&mut self.state, &self.buf);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&total_bits.to_be_bytes());
        Self::compress(&mut self.state, &self.buf);

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write;
            let _ = write!(&mut out, "{word:08x}");
        }
        out
    }
}

pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut chunk = [0u8; 65_536];
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        hasher.update(&chunk[..n]);
    }
    Ok(hasher.finish_hex())
}

#[cfg(any(target_os = "macos", test))]
pub fn parse_macos_scutil_proxy(output: &str) -> Option<String> {
    let mut https_en = false;
    let mut https_host = String::new();
    let mut https_port = String::new();
    let mut http_en = false;
    let mut http_host = String::new();
    let mut http_port = String::new();
    let mut socks_en = false;
    let mut socks_host = String::new();
    let mut socks_port = String::new();

    for line in output.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "HTTPSEnable" => https_en = val == "1",
            "HTTPSProxy" => https_host = val.to_owned(),
            "HTTPSPort" => https_port = val.to_owned(),
            "HTTPEnable" => http_en = val == "1",
            "HTTPProxy" => http_host = val.to_owned(),
            "HTTPPort" => http_port = val.to_owned(),
            "SOCKSEnable" => socks_en = val == "1",
            "SOCKSProxy" => socks_host = val.to_owned(),
            "SOCKSPort" => socks_port = val.to_owned(),
            _ => {}
        }
    }

    if https_en && !https_host.is_empty() && !https_port.is_empty() {
        return Some(format!("http://{https_host}:{https_port}"));
    }
    if http_en && !http_host.is_empty() && !http_port.is_empty() {
        return Some(format!("http://{http_host}:{http_port}"));
    }
    if socks_en && !socks_host.is_empty() && !socks_port.is_empty() {
        return Some(format!("socks5h://{socks_host}:{socks_port}"));
    }
    None
}

#[cfg(target_os = "macos")]
fn detect_system_proxy() -> Option<String> {
    for key in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"] {
        if std::env::var(key).is_ok_and(|v| !v.trim().is_empty()) {
            return None; // curl natively honors standard proxy environment variables.
        }
    }
    let output = Command::new("/usr/sbin/scutil")
        .arg("--proxy")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_macos_scutil_proxy(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(not(target_os = "macos"))]
fn detect_system_proxy() -> Option<String> {
    None
}

fn curl_binary() -> &'static str {
    if cfg!(target_os = "windows") {
        "curl.exe"
    } else if cfg!(target_os = "macos") {
        "/usr/bin/curl"
    } else {
        "curl"
    }
}

fn configure_hidden(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = cmd;
}

fn build_curl_cmd(
    url: &str,
    user_agent: &str,
    max_time: u32,
    ipv4_only: bool,
    proxy: Option<&str>,
    accept_json: bool,
) -> Command {
    let mut cmd = Command::new(curl_binary());
    configure_hidden(&mut cmd);
    cmd.args([
        "-fsSL",
        "--connect-timeout",
        "10",
        "--max-time",
        &max_time.to_string(),
        "--retry",
        "1",
        "-H",
        &format!("User-Agent: {user_agent}"),
    ]);
    if accept_json {
        cmd.args(["-H", "Accept: application/vnd.github+json"]);
    }
    if ipv4_only {
        cmd.arg("-4");
    }
    if let Some(p) = proxy {
        cmd.args(["--proxy", p]);
    }
    cmd.arg(url);
    cmd
}

fn fetch_text(url: &str, current_version: &str, accept_json: bool) -> Result<String, String> {
    if !is_allowed_url(url) {
        return Err("不允许的更新地址。".into());
    }
    let ua = format!("NeoKey/{current_version}");
    let proxy = detect_system_proxy();
    let mut last_err = String::new();

    for ipv4 in [false, true] {
        let mut cmd = build_curl_cmd(url, &ua, 20, ipv4, proxy.as_deref(), accept_json);
        match cmd.output() {
            Ok(out) if out.status.success() => {
                return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                last_err = if stderr.is_empty() {
                    format!("HTTP 请求失败（退出码 {:?}）", out.status.code())
                } else {
                    stderr
                };
            }
            Err(e) => {
                last_err = format!("无法启动下载工具 · {e}");
                break;
            }
        }
    }
    Err(format!("连接 GitHub 失败 · {last_err}"))
}

fn download_with_progress(
    url: &str,
    dest: &Path,
    expected_size: u64,
    current_version: &str,
    on_progress: &impl Fn(UpdateProgress),
) -> Result<(), String> {
    if !is_allowed_url(url) {
        return Err("不允许的下载地址。".into());
    }
    let ua = format!("NeoKey/{current_version}");
    let proxy = detect_system_proxy();
    let mut last_err = String::new();

    for ipv4 in [false, true] {
        let _ = fs::remove_file(dest);
        let mut cmd = build_curl_cmd(url, &ua, 300, ipv4, proxy.as_deref(), false);
        cmd.arg("-o").arg(dest);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(e) => return Err(format!("无法启动下载工具 · {e}")),
        };

        let mut last_pct: Option<u8> = None;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() && dest.exists() {
                        on_progress(UpdateProgress {
                            stage: "downloading",
                            percent: Some(100),
                            detail: None,
                        });
                        return Ok(());
                    }
                    let mut err_buf = String::new();
                    if let Some(mut stderr) = child.stderr.take() {
                        let _ = stderr.read_to_string(&mut err_buf);
                    }
                    last_err = if err_buf.trim().is_empty() {
                        format!("下载中断（退出码 {:?}）", status.code())
                    } else {
                        err_buf.trim().to_owned()
                    };
                    break;
                }
                Ok(None) => {
                    let written = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
                    if let Some(raw_pct) = written.saturating_mul(100).checked_div(expected_size) {
                        let pct = raw_pct.min(99) as u8;
                        if last_pct != Some(pct) {
                            last_pct = Some(pct);
                            on_progress(UpdateProgress {
                                stage: "downloading",
                                percent: Some(pct),
                                detail: None,
                            });
                        }
                    }
                    sleep(Duration::from_millis(140));
                }
                Err(e) => {
                    let _ = child.kill();
                    return Err(format!("下载过程异常 · {e}"));
                }
            }
        }
    }
    Err(format!("下载更新包失败 · {last_err}"))
}

pub fn check_latest(current_version: &str) -> Result<UpdateInfo, String> {
    let body = fetch_text(RELEASE_API, current_version, true)?;
    parse_release_json(&body, current_version, expected_asset_name())
}

fn unique_temp_dir(tag: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let safe_tag: String = tag
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect();
    let dir = std::env::temp_dir().join(format!("neokey-update-{safe_tag}-{stamp}"));
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建临时更新目录 · {e}"))?;
    Ok(dir)
}

#[cfg(target_os = "macos")]
struct DmgMount(PathBuf);

#[cfg(target_os = "macos")]
impl Drop for DmgMount {
    fn drop(&mut self) {
        let _ = Command::new("/usr/bin/hdiutil")
            .args(["detach", "-quiet"])
            .arg(&self.0)
            .output();
    }
}

#[cfg(target_os = "macos")]
fn resolve_macos_app_target() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        // Standard macOS bundle path: <dir>/NeoKey.app/Contents/MacOS/neokey
        if let Some(app_bundle) = exe
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .filter(|p| p.extension().is_some_and(|e| e == "app"))
        {
            return app_bundle.to_path_buf();
        }
    }
    PathBuf::from("/Applications/NeoKey.app")
}

#[cfg(target_os = "macos")]
fn swap_macos_bundle(staged_app: &Path, target_app: &Path, backup_app: &Path) -> Result<(), String> {
    let parent = target_app
        .parent()
        .ok_or_else(|| "无效的应用安装路径。".to_owned())?;

    let direct_install = || -> io::Result<()> {
        let had_existing = target_app.exists();
        if had_existing {
            if backup_app.exists() {
                let _ = fs::remove_dir_all(backup_app);
            }
            if fs::rename(target_app, backup_app).is_err() {
                let status = Command::new("/usr/bin/ditto")
                    .arg(target_app)
                    .arg(backup_app)
                    .status()?;
                if !status.success() {
                    return Err(io::Error::other("无法备份旧版本"));
                }
                fs::remove_dir_all(target_app)?;
            }
        }

        let placed = fs::rename(staged_app, target_app).or_else(|_| {
            let status = Command::new("/usr/bin/ditto")
                .arg(staged_app)
                .arg(target_app)
                .status()?;
            if status.success() {
                Ok(())
            } else {
                Err(io::Error::other("复制新版应用失败"))
            }
        });

        if let Err(err) = placed {
            if had_existing && !target_app.exists() && backup_app.exists() {
                let _ = fs::rename(backup_app, target_app).or_else(|_| {
                    Command::new("/usr/bin/ditto")
                        .arg(backup_app)
                        .arg(target_app)
                        .status()
                        .map(|_| ())
                });
            }
            return Err(err);
        }
        Ok(())
    };

    // Try direct swap first (works seamlessly when user owns /Applications or ~/Applications).
    if fs::metadata(parent).is_ok() && direct_install().is_ok() {
        return Ok(());
    }

    // Fallback: request standard macOS administrator authorization via AppleScript.
    let esc = |p: &Path| {
        p.to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\'', "'\\\\''")
    };
    let shell_cmd = format!(
        "rm -rf '{}' && /usr/bin/ditto '{}' '{}' && /usr/bin/xattr -dr com.apple.quarantine '{}' 2>/dev/null || true",
        esc(target_app),
        esc(staged_app),
        esc(target_app),
        esc(target_app)
    );
    let script = format!("do shell script \"{shell_cmd}\" with administrator privileges");
    let out = Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()
        .map_err(|e| format!("无法请求安装权限 · {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("安装未完成 · {}", stderr.trim()));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn apply_platform_update(
    downloaded: &Path,
    tmp_dir: &Path,
    on_progress: &impl Fn(UpdateProgress),
) -> Result<(), String> {
    on_progress(UpdateProgress {
        stage: "installing",
        percent: None,
        detail: None,
    });

    let mount_dir = tmp_dir.join("mnt");
    fs::create_dir_all(&mount_dir).map_err(|e| format!("无法准备镜像挂载点 · {e}"))?;
    let attach = Command::new("/usr/bin/hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount_dir)
        .arg(downloaded)
        .output()
        .map_err(|e| format!("无法挂载安装包 · {e}"))?;
    if !attach.status.success() {
        let stderr = String::from_utf8_lossy(&attach.stderr);
        return Err(format!("DMG 镜像挂载失败 · {}", stderr.trim()));
    }
    let mount_guard = DmgMount(mount_dir.clone());

    let mounted_app = mount_dir.join("NeoKey.app");
    if !mounted_app.is_dir() {
        return Err("安装包中未找到 NeoKey.app。".into());
    }

    let verify = Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&mounted_app)
        .output()
        .map_err(|e| format!("无法校验应用签名 · {e}"))?;
    if !verify.status.success() {
        return Err("新版应用签名完整性校验未通过，已取消更新。".into());
    }

    let staged_app = tmp_dir.join("NeoKey.app");
    let copy = Command::new("/usr/bin/ditto")
        .arg(&mounted_app)
        .arg(&staged_app)
        .output()
        .map_err(|e| format!("提取新版应用失败 · {e}"))?;
    if !copy.status.success() {
        return Err("提取新版应用失败。".into());
    }
    drop(mount_guard);

    let _ = Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&staged_app)
        .output();

    let target_app = resolve_macos_app_target();
    let backup_app = tmp_dir.join("NeoKey.app.backup");
    swap_macos_bundle(&staged_app, &target_app, &backup_app)?;

    let _ = Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&target_app)
        .output();

    on_progress(UpdateProgress {
        stage: "restarting",
        percent: Some(100),
        detail: None,
    });

    // Relaunch updated app cleanly right after current process exits, then remove temp dir.
    Command::new("/bin/sh")
        .args([
            "-c",
            "sleep 0.7; /usr/bin/open -n \"$1\"; rm -rf \"$2\" >/dev/null 2>&1 || true",
            "_",
        ])
        .arg(&target_app)
        .arg(tmp_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("新版已安装，但自动重启失败 · {e}"))?;

    Ok(())
}

#[cfg(target_os = "windows")]
fn apply_platform_update(
    downloaded: &Path,
    tmp_dir: &Path,
    on_progress: &impl Fn(UpdateProgress),
) -> Result<(), String> {
    on_progress(UpdateProgress {
        stage: "installing",
        percent: None,
        detail: None,
    });

    let target_exe = std::env::current_exe()
        .map_err(|e| format!("无法定位当前程序路径 · {e}"))?;
    let staged_exe = target_exe.with_extension("exe.new");
    fs::copy(downloaded, &staged_exe).map_err(|e| format!("无法写入更新文件到程序目录 · {e}"))?;

    let pid = std::process::id();
    let ps_esc = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference = 'SilentlyContinue'\n\
         $pidToWait = {pid}\n\
         for ($i = 0; $i -lt 50; $i++) {{\n\
           if (-not (Get-Process -Id $pidToWait -ErrorAction SilentlyContinue)) {{ break }}\n\
           Start-Sleep -Milliseconds 200\n\
         }}\n\
         $staged = '{staged}'\n\
         $target = '{target}'\n\
         for ($i = 0; $i -lt 15; $i++) {{\n\
           try {{\n\
             Move-Item -LiteralPath $staged -Destination $target -Force -ErrorAction Stop\n\
             break\n\
           }} catch {{\n\
             Start-Sleep -Milliseconds 250\n\
           }}\n\
         }}\n\
         Start-Process -FilePath $target\n\
         Remove-Item -LiteralPath '{tmp}' -Recurse -Force\n",
        staged = ps_esc(&staged_exe),
        target = ps_esc(&target_exe),
        tmp = ps_esc(tmp_dir),
    );
    let script_path = tmp_dir.join("apply-update.ps1");
    fs::write(&script_path, script).map_err(|e| format!("无法生成更新脚本 · {e}"))?;

    on_progress(UpdateProgress {
        stage: "restarting",
        percent: Some(100),
        detail: None,
    });

    let mut cmd = Command::new("powershell.exe");
    configure_hidden(&mut cmd);
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
    ])
    .arg(&script_path)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .map_err(|e| format!("无法启动更新安装脚本 · {e}"))?;

    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn apply_platform_update(
    _downloaded: &Path,
    _tmp_dir: &Path,
    _on_progress: &impl Fn(UpdateProgress),
) -> Result<(), String> {
    Err("当前平台暂不支持一键自动安装，请前往 GitHub Release 页面手动下载。".into())
}

pub fn install_update(
    info: &UpdateInfo,
    on_progress: impl Fn(UpdateProgress),
) -> Result<(), String> {
    if !info.can_install || info.asset_url.is_empty() || info.checksums_url.is_empty() {
        return Err("当前版本未找到可自动安装的发布包，请前往 GitHub 下载。".into());
    }

    on_progress(UpdateProgress {
        stage: "downloading",
        percent: Some(0),
        detail: None,
    });

    let tmp_dir = unique_temp_dir(&info.tag)?;
    let downloaded = tmp_dir.join(&info.asset_name);

    let result = (|| -> Result<(), String> {
        download_with_progress(
            &info.asset_url,
            &downloaded,
            info.asset_size,
            &info.current_version,
            &on_progress,
        )?;

        on_progress(UpdateProgress {
            stage: "verifying",
            percent: None,
            detail: None,
        });

        let sums_text = fetch_text(&info.checksums_url, &info.current_version, false)?;
        let expected_hash = parse_sha256sums(&sums_text, &info.asset_name)
            .ok_or_else(|| format!("SHA256SUMS.txt 中未找到 {} 的校验值。", info.asset_name))?;
        let actual_hash =
            sha256_file(&downloaded).map_err(|e| format!("无法计算安装包校验值 · {e}"))?;
        if actual_hash != expected_hash {
            return Err("安装包 SHA-256 校验失败，文件可能已损坏，已取消更新。".into());
        }

        apply_platform_update(&downloaded, &tmp_dir, &on_progress)
    })();

    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp_dir);
    }
    result
}

pub fn open_release_page(url: &str) -> Result<(), String> {
    if !url.starts_with(REPO_PREFIX) {
        return Err("仅支持打开 NeoKey 官方 GitHub 发布页面。".into());
    }
    #[cfg(target_os = "macos")]
    let status = Command::new("/usr/bin/open").arg(url).status();
    #[cfg(target_os = "windows")]
    let status = {
        let mut cmd = Command::new("cmd");
        configure_hidden(&mut cmd);
        cmd.args(["/C", "start", "", url]).status()
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let status = Command::new("xdg-open").arg(url).status();

    status
        .map_err(|e| format!("无法打开浏览器 · {e}"))
        .and_then(|s| {
            if s.success() {
                Ok(())
            } else {
                Err("浏览器未能打开发布页。".into())
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha256_bytes(data: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(data);
        h.finish_hex()
    }

    #[test]
    fn sha256_matches_nist_standard_vectors() {
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_bytes(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        let multi_block = vec![b'a'; 1000];
        assert_eq!(
            sha256_bytes(&multi_block),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }

    #[test]
    fn compares_semver_versions_correctly() {
        assert!(is_newer("0.1.3", "0.1.4"));
        assert!(is_newer("0.1.3", "v0.2.0"));
        assert!(is_newer("0.1.9", "0.1.10"));
        assert!(!is_newer("0.1.3", "0.1.3"));
        assert!(!is_newer("0.2.0", "0.1.9"));
        assert!(!is_newer("0.1.3", "not-a-version"));
    }

    #[test]
    fn parses_github_release_and_rejects_untrusted_asset_hosts() {
        let sample = r#"{
          "tag_name": "v0.1.4",
          "name": "NeoKey v0.1.4",
          "body": "新增自动更新支持与右键快捷控制优化。",
          "published_at": "2026-12-24T07:00:00Z",
          "html_url": "https://github.com/NeoNexusX/NeoKey/releases/tag/v0.1.4",
          "draft": false,
          "prerelease": false,
          "assets": [
            {
              "name": "NeoKey.dmg",
              "size": 5525217,
              "browser_download_url": "https://github.com/NeoNexusX/NeoKey/releases/download/v0.1.4/NeoKey.dmg"
            },
            {
              "name": "NeoKey.exe",
              "size": 7913984,
              "browser_download_url": "https://evil.example.com/NeoKey.exe"
            },
            {
              "name": "SHA256SUMS.txt",
              "size": 154,
              "browser_download_url": "https://github.com/NeoNexusX/NeoKey/releases/download/v0.1.4/SHA256SUMS.txt"
            }
          ]
        }"#;
        let mac = parse_release_json(sample, "0.1.3", "NeoKey.dmg").unwrap();
        assert!(mac.available);
        assert_eq!(mac.latest_version, "0.1.4");
        assert_eq!(mac.published_at, "2026-12-24");
        assert_eq!(mac.asset_size, 5525217);

        let same = parse_release_json(sample, "0.1.4", "NeoKey.dmg").unwrap();
        assert!(!same.available);

        let untrusted = parse_release_json(sample, "0.1.3", "NeoKey.exe").unwrap();
        assert!(untrusted.asset_url.is_empty());
        assert!(!untrusted.can_install);
    }

    #[test]
    fn parses_sha256sums_and_macos_scutil_proxy() {
        let sums = "\
0558609d41e327c4bfa8914c7cfd1fa63f9c841d1356667b6822bbbdaf61895b  NeoKey.exe
4fc8a40f5aca05c33eaa924d34cd06b7532982353b5a2e434e6d5fe4a9591b96 *NeoKey.dmg
";
        assert_eq!(
            parse_sha256sums(sums, "NeoKey.dmg").as_deref(),
            Some("4fc8a40f5aca05c33eaa924d34cd06b7532982353b5a2e434e6d5fe4a9591b96")
        );
        assert_eq!(parse_sha256sums(sums, "missing.bin"), None);

        let proxy_out = "\
<dictionary> {
  HTTPEnable : 1
  HTTPPort : 7890
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 1
  HTTPSPort : 7890
  HTTPSProxy : 127.0.0.1
}
";
        assert_eq!(
            parse_macos_scutil_proxy(proxy_out).as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(parse_macos_scutil_proxy("<dictionary> {\n}\n"), None);
    }
}
