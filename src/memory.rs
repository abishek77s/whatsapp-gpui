#[cfg(all(target_os = "linux", target_env = "gnu"))]
use std::os::raw::c_int;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
const M_TRIM_THRESHOLD: c_int = -1;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const M_ARENA_MAX: c_int = -8;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
unsafe extern "C" {
    fn mallopt(param: c_int, value: c_int) -> c_int;
    fn malloc_trim(pad: usize) -> c_int;
}

pub(crate) fn tune_allocator() {
    tune_allocator_impl();
}

pub(crate) fn trim_process_heap() {
    trim_process_heap_impl();
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn tune_allocator_impl() {
    unsafe {
        let _ = mallopt(M_ARENA_MAX, 1);
        let _ = mallopt(M_TRIM_THRESHOLD, 128 * 1024);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn tune_allocator_impl() {}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn trim_process_heap_impl() {
    unsafe {
        let _ = malloc_trim(0);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn trim_process_heap_impl() {}
