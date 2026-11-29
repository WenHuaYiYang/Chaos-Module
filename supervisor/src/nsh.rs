//! Local watch NSH. Only the UI thread starts or uses this PTY.
const TASK_NAME: &[u8] = b"chaos.nsh\0";
const WORKER_NAME: &[u8] = b"chaos.nsh.worker\0";
const OVERFLOW_PREFIX: &[u8] = b"\n[NSH: dropped ";
const ABANDON_ON_TIMEOUT: bool = false;
#[cfg(target_arch = "arm")]
const CHANNEL_INDEX: usize = 0;
include!("remote_nsh_engine.rs");

#[cfg(test)]
#[path = "../tests/nsh_cases.rs"]
mod tests;
