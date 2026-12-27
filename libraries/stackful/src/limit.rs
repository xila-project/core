//! The stack limit of the processor, `MSPLIM` on ARMv8-M Mainline. The processor
//! reports a fault before it writes below this address through the stack pointer.
//!
//! A switch changes the limit and the stack pointer in two steps, and an interrupt
//! can occur between them. The limit must be valid for both stacks there. The driver
//! thus lowers the limit to the lower of the two before each switch, and sets the
//! exact limit after it. The painted guard covers an overflow between these steps.
//!
//! All coroutines use `MSP`: `cortex-m-rt` does not use the process stack. Each core
//! has its own register, and the driver restores the value that it read.
use core::arch::asm;

/// Lowers the limit to `limit` if it is higher now. Returns the previous limit. A
/// limit of zero permits all addresses.
#[inline]
pub(crate) fn lower(limit: usize) -> usize {
    let previous;
    // SAFETY: this reads one register, which exists on the targets of this module.
    unsafe {
        asm!("mrs {}, MSPLIM", out(reg) previous, options(nomem, nostack, preserves_flags));
    }
    if limit < previous {
        set(limit);
    }
    previous
}

/// Sets the limit. The stack pointer must not be below it.
#[inline]
pub(crate) fn set(limit: usize) {
    // SAFETY: a limit writes no memory. Without `nomem`, the compiler keeps accesses
    // to the stack on their side of this change.
    unsafe {
        asm!("msr MSPLIM, {}", "isb", in(reg) limit, options(nostack, preserves_flags));
    }
}
