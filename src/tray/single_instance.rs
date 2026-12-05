use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;

pub struct SingleInstance {
    handle: Option<HANDLE>,
}

impl SingleInstance {
    pub fn new(name: &str) -> Option<Self> {
        let name_u16: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let pcwstr = PCWSTR(name_u16.as_ptr());

        let handle = unsafe { CreateMutexW(None, true, pcwstr) }.ok()?;
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            let _ = unsafe { CloseHandle(handle) };
            return None;
        }

        Some(Self { handle: Some(handle) })
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            let _ = unsafe { CloseHandle(h) };
        }
    }
}
