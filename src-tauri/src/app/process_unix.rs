//! 非 Windows 平台（Ubuntu 签到服务）的进程 / 注册表 / 单实例替身。
//!
//! 无界面签到服务只需要两件事：
//!   - **单实例**：防止 systemd 与手工启动各跑一份，重复签到；
//!   - **其余进程操作**：Windows GUI 专属（关客户端再写登录态、唤出窗口、
//!     检测客户端是否运行），在服务器上没有对应对象，统一返回「未运行 /
//!     不支持」，绝不假装成功。
//!
//! 单实例用临时目录下的锁文件 + PID 实现：持有文件描述符直到进程退出，
//! 后来者发现文件里的 PID 仍活着就拒绝进入；PID 已死则视为陈旧锁并接管。
//! 不写 data/，遵守「不碰运行期数据」的红线。

use crate::app::error::{AppError, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 注册表根键占位符。非 Windows 平台没有注册表，保留类型只为让
/// `browser.rs` / `net.rs` 的公共签名在跨平台编译时保持一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HKEY(pub isize);

/// 对应 Windows 的 `HKEY_CURRENT_USER` 占位符。
pub const HKEY_CURRENT_USER: HKEY = HKEY(1);

fn unsupported(what: &str) -> AppError {
    AppError::new(
        ErrorKind::Unsupported,
        format!("{what} 仅支持 Windows 平台"),
    )
}

/// 指定进程名是否正在运行。服务器上没有桌面客户端，一律视为未运行。
pub fn process_running(_names: &[&str]) -> bool {
    false
}

/// 按名字结束所有同名进程。服务器上没有这类进程，返回 0。
pub fn kill_by_name(_name: &str) -> Result<usize> {
    Ok(0)
}

/// 启动 GUI 程序并取回 pid。服务器不需要，明确报错而不是静默成功。
pub fn start_detached(_exe: &Path) -> Result<u32> {
    Err(unsupported("启动 GUI 程序"))
}

/// 用系统外壳启动程序（等同用户双击）。非 Windows 平台不支持。
pub fn open_via_shell(_exe: &Path) -> bool {
    false
}

/// 用默认程序打开 URL。无界面服务不应拉浏览器。
pub fn open_url(_url: &str) -> bool {
    false
}

/// 结束指定 pid。签到服务不管理外部进程。
pub fn kill_pid(_pid: u32) -> bool {
    false
}

/// 指定 pid 是否仍活着。签到服务不管理外部进程。
pub fn pid_running(_pid: u32) -> bool {
    false
}

/// 指定 pid 是否有子进程。签到服务不管理外部进程。
pub fn has_children(_pid: u32) -> bool {
    false
}

/// 读注册表原始值。非 Windows 平台恒为缺失。
pub(crate) fn reg_read_raw(_root: HKEY, _subkey: &str, _name: &str) -> Option<Vec<u8>> {
    None
}

/// 读注册表字符串值。非 Windows 平台恒为缺失。
pub(crate) fn reg_read_string(_root: HKEY, _subkey: &str, _name: &str) -> Option<String> {
    None
}

/// 读注册表 DWORD 值。非 Windows 平台恒为缺失。
pub(crate) fn reg_read_dword(_root: HKEY, _subkey: &str, _name: &str) -> Option<u32> {
    None
}

/// 带参数启动程序。服务器上的签到服务没有 GUI 启动需求。
pub fn spawn_with_args(_exe: &Path, _args: &[&str], _hidden: bool) -> Result<()> {
    Err(unsupported("带参数启动程序"))
}

/// 带参数启动程序并返回 pid。服务器上的签到服务没有 GUI 启动需求。
pub fn spawn_pid(_exe: &Path, _args: &[&str], _hidden: bool) -> Result<u32> {
    Err(unsupported("带参数启动程序并返回 pid"))
}

/// 单实例锁。持有锁文件描述符直到进程退出，不实现 Drop：
/// 提前关闭等于提前放弃互斥，与 Windows 版语义保持一致。
pub struct SingleInstance {
    _lock_file: std::fs::File,
    _path: PathBuf,
}

fn lock_path(name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    std::env::temp_dir().join(format!("ai-manager-{safe}.single-instance.lock"))
}

/// 用 `/proc/<pid>` 判断锁记录里的进程是否还活着。
/// 这是 Linux 下最轻的判断方式，不依赖外部命令。
fn pid_is_alive(pid: u32) -> bool {
    pid != 0 && PathBuf::from(format!("/proc/{pid}")).exists()
}

fn lock_is_stale(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return true;
    };
    match text.trim().parse::<u32>() {
        Ok(pid) => !pid_is_alive(pid),
        Err(_) => true,
    }
}

/// 尝试取得单实例锁。返回 None 表示已有一个实例在跑。
pub fn acquire_single_instance(name: &str) -> Result<Option<SingleInstance>> {
    let path = lock_path(name);

    for _ in 0..3 {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                let pid = std::process::id();
                if let Err(e) = writeln!(file, "{pid}").and_then(|_| file.sync_all()) {
                    let _ = std::fs::remove_file(&path);
                    return Err(AppError::new(
                        ErrorKind::Io,
                        format!("写单实例锁失败：{e}"),
                    ));
                }
                return Ok(Some(SingleInstance {
                    _lock_file: file,
                    _path: path,
                }));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if lock_is_stale(&path) {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                return Ok(None);
            }
            Err(e) => {
                return Err(AppError::new(
                    ErrorKind::Io,
                    format!("创建单实例锁失败：{e}"),
                ))
            }
        }
    }

    // 连续三次都被别人抢走，按「已有实例」处理，不把竞态报成错误。
    Ok(None)
}

/// 静默执行程序并取回 stdout。服务器上的签到调度不调用外部 GUI 工具。
pub fn run_capture(_exe: &Path, _timeout: Duration) -> Result<String> {
    Err(unsupported("静默执行外部程序"))
}

/// 把已有主窗口叫到前台。服务器上没有窗口。
pub fn focus_window(_title: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_is_rejected() {
        let name = "ai-manager-unix-instance-test";
        let path = lock_path(name);
        let _ = std::fs::remove_file(&path);

        let first = acquire_single_instance(name).expect("首次应取得锁");
        assert!(first.is_some());
        let second = acquire_single_instance(name).expect("第二次调用本身不该报错");
        assert!(second.is_none(), "已有实例时第二次必须返回 None");

        drop(first);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn stale_lock_is_reclaimed() {
        let name = "ai-manager-unix-stale-test";
        let path = lock_path(name);
        // 99999999 不可能存在：陈旧的 PID 应被接管
        std::fs::write(&path, b"99999999\n").expect("写陈旧锁");
        let acquired = acquire_single_instance(name).expect("陈旧锁应可回收");
        assert!(acquired.is_some());
        drop(acquired);
        let _ = std::fs::remove_file(&path);
    }
}
