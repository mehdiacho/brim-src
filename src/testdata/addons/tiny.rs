#![no_std]
#![no_main]
#![windows_subsystem = "console"]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }
#[unsafe(no_mangle)]
pub extern "C" fn mainCRTStartup() -> u32 { 0 }
