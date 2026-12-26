/* Link an image that runs from the code store without relocation at launch.
   Define EXECUTION_BASE and DATA_BASE: the two addresses of the stored file, equal on a
   target with one address space. Link with -shared: GNU ld gives a PIE with a fixed base
   the type ET_EXEC, which the loader rejects. Link with -z max-page-size=16: the loader
   rounds the image base down to the segment alignment. */
ENTRY(_xila_start)
PHDRS {
  rodata PT_LOAD FILEHDR PHDRS FLAGS(4);
  text PT_LOAD FLAGS(5);
  dynamic PT_DYNAMIC FLAGS(4);
  abi PT_NOTE FLAGS(4);
}
SECTIONS {
  /* A forward reader needs the notes and both tables before the first target. */
  . = DATA_BASE + SIZEOF_HEADERS;
  /* Align the descriptor after its 20-byte header even without a lifecycle note. */
  .note.xila.abi ALIGN(8) + 4 : {
    KEEP(*(.note.xila.abi))
    /* XILA type 4. The first word calls the host. The second pads ELF32.
       A program without the SDK has no slot. A script cannot omit the bytes, so the note
       then has an empty name, and is not a note of Xila. */
    LONG(5) LONG(8) LONG(4) LONG(DEFINED(XILA_CURRENT_STARTUP) ? 0x414c4958 : 0) LONG(0)
    PROVIDE_HIDDEN(__xila_startup_slot = .);
    QUAD(DEFINED(XILA_CURRENT_STARTUP) ? XILA_CURRENT_STARTUP : 0)
    KEEP(*(.note.xila.abi.lifecycle))
  } :rodata :abi
  ASSERT(!DEFINED(__xila_startup_slot) || DEFINED(XILA_CURRENT_STARTUP),
         "Set XILA_CURRENT_STARTUP to the firmware accessor or zero for installation")
  .rel.dyn : { *(.rel.*) } :rodata
  .rela.dyn : { *(.rela.*) } :rodata
  .dynamic (READONLY) : { *(.dynamic) } :rodata :dynamic
  ASSERT(DATA_BASE != 0 || ALIGN(16) <= 4096, "Too many relocations for installation")
  . = ALIGN(16);
  .rodata : { *(.rodata .rodata.* .srodata .srodata.*) } :rodata
  /* Only the linker or the installer writes these addresses. */
  .data.rel.ro (READONLY) : { *(.data.rel.ro .data.rel.ro.*) } :rodata
  .got (READONLY) : { *(.got .got.*) } :rodata
  .preinit_array (READONLY) : { KEEP(*(.preinit_array .preinit_array.*)) } :rodata
  .init_array (READONLY) : { KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*) .init_array)) } :rodata
  .fini_array (READONLY) : { KEEP(*(SORT_BY_INIT_PRIORITY(.fini_array.*) .fini_array)) } :rodata
  .got.loc : { *(.got.loc) } :rodata
  .dynsym : { *(.dynsym) } :rodata
  .dynstr : { *(.dynstr) } :rodata
  .hash : { *(.hash) } :rodata
  .gnu.hash : { *(.gnu.hash) } :rodata
  /* Keep the writable flag here, so that the loader names the reason. */
  .data : { *(.data .data.* .sdata .sdata.*) } :rodata
  .bss : { *(.bss .bss.* .sbss .sbss.* COMMON) } :rodata
  . = ALIGN(16) - DATA_BASE + EXECUTION_BASE;
  .text : { *(.literal .literal.* .text .text.*) } :text
  /DISCARD/ : { *(.comment .note.GNU-stack .eh_frame* .ARM.exidx* .xt.*) }
}
