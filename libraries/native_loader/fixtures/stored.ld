/* Link an image that runs from the code store without relocation at launch.
   Define EXECUTION_BASE and DATA_BASE: the two addresses of the stored file, equal on a
   target with one address space. Link with -shared: GNU ld gives a PIE with a fixed base
   the type ET_EXEC, which the loader rejects. Link with -z max-page-size=16: the loader
   rounds the image base down to the segment alignment. */
ENTRY(_xila_start)
PHDRS {
  text PT_LOAD FILEHDR PHDRS FLAGS(5);
  rodata PT_LOAD FLAGS(4);
  dynamic PT_DYNAMIC FLAGS(4);
  abi PT_NOTE FLAGS(4);
}
SECTIONS {
  . = EXECUTION_BASE + SIZEOF_HEADERS;
  .text : { *(.literal .literal.* .text .text.*) } :text
  /* Continue at the same file offset through the data address. */
  . = ALIGN(16) - EXECUTION_BASE + DATA_BASE;
  .rodata : { *(.rodata .rodata.*) } :rodata
  .note.xila.abi : ALIGN(4) { KEEP(*(.note.xila.abi .note.xila.abi.lifecycle)) } :rodata :abi
  /* The linker writes the final addresses. Nothing writes them later. */
  .data.rel.ro (READONLY) : { *(.data.rel.ro .data.rel.ro.*) } :rodata
  .got (READONLY) : { *(.got .got.*) } :rodata
  .preinit_array (READONLY) : { KEEP(*(.preinit_array .preinit_array.*)) } :rodata
  .init_array (READONLY) : { KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*) .init_array)) } :rodata
  .fini_array (READONLY) : { KEEP(*(SORT_BY_INIT_PRIORITY(.fini_array.*) .fini_array)) } :rodata
  .got.loc : { *(.got.loc) } :rodata
  .rel.dyn : { *(.rel.*) } :rodata
  .rela.dyn : { *(.rela.*) } :rodata
  .dynsym : { *(.dynsym) } :rodata
  .dynstr : { *(.dynstr) } :rodata
  .hash : { *(.hash .gnu.hash) } :rodata
  .dynamic (READONLY) : { *(.dynamic) } :rodata :dynamic
  /* Keep the writable flag here, so that the loader names the reason. */
  .data : { *(.data .data.* .bss .bss.* COMMON) } :rodata
  /DISCARD/ : { *(.comment .note.GNU-stack .eh_frame* .ARM.exidx* .xt.*) }
}
