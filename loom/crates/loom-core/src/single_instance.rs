//! 单实例互斥：命名内核对象活到进程结束，双开被拒属于设计行为。

use anyhow::Result;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::HSTRING;

/// 故意不实现 Drop：关闭句柄等于放弃互斥体。
pub struct SingleInstance {
    _handle: HANDLE,
}

unsafe impl Send for SingleInstance {}
unsafe impl Sync for SingleInstance {}

/// 尝试取得锁；返回 `None` 表示已有一个 LOOM 实例在运行。
pub fn acquire(name: &str) -> Result<Option<SingleInstance>> {
    let mutex_name = HSTRING::from(format!("Local\\{name}"));
    let handle = unsafe { CreateMutexW(None, false, &mutex_name)? };
    let already = unsafe { windows::Win32::Foundation::GetLastError() } == ERROR_ALREADY_EXISTS;
    if already {
        return Ok(None);
    }
    Ok(Some(SingleInstance { _handle: handle }))
}
