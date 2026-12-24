//! A PlayStation: the emulation core of MacStation.
//!
//! It has no clocks, threads or UI. `Console` is the machine; whoever hosts
//! it says how long to run for and takes the picture and sound.

pub mod asm;
pub mod bios_calls;
pub mod bus;
pub mod cdrom;
pub mod console;
pub mod cpu;
pub mod debug;
pub mod disasm;
pub mod disc;
pub mod dma;
pub mod exe;
pub mod expr;
mod gauss;
pub mod gpu;
pub mod gte;
pub mod inspect;
pub mod mdec;
mod raster;
pub mod rewind;
pub mod session;
pub mod sio;
pub mod spu;
pub mod state;
pub mod symbols;
pub mod timers;

pub use console::{Console, Stop};
