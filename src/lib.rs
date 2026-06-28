pub mod app_state;
mod memory;
pub mod model;
pub mod qr;
pub mod runtime;
pub mod ui;

pub fn tune_process_memory() {
    memory::tune_allocator();
}
