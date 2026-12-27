/* The board of the emulator: Arm MPS2+ AN505, Cortex-M33. */
MEMORY
{
  FLASH (rx) : ORIGIN = 0x10000000, LENGTH = 512K
  RAM  (rwx) : ORIGIN = 0x38000000, LENGTH = 512K
}
/* The heap is below the main stack. */
_stack_end = ORIGIN(RAM) + LENGTH(RAM) - 16K;
