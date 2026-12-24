/* Compact RAM/PSRAM static PIE. Define XILA_DATA_ALIGN for page/MPU isolation. */
ENTRY(_xila_start)

PHDRS
{
  text    PT_LOAD FLAGS(5);
  data    PT_LOAD FLAGS(6);
  dynamic PT_DYNAMIC FLAGS(6);
  abi     PT_NOTE FLAGS(4);
}

SECTIONS
{
  . = 0;
  /* Xtensa L32R literal pools must precede their instructions. */
  .text : ALIGN(16) {
    *(.literal .literal.*)
    KEEP(*(.text._xila_start))
    *(.text .text.* .plt .plt.*)
  } :text
  .rodata : { *(.rodata .rodata.* .srodata .srodata.*) } :text
  .got.loc : { *(.got.loc) } :text
  /* Keep optional linker notes, including 8-byte-aligned GNU properties,
     outside the ABI note segment. */
  .note.gnu.build-id : { *(.note.gnu.build-id) } :text
  .note.gnu.property : { *(.note.gnu.property) } :text
  /* Align the descriptor after its 20-byte header even without a lifecycle note. */
  .note.xila.abi ALIGN(8) + 4 : {
    KEEP(*(.note.xila.abi))
    /* XILA type 4. The first word calls the host. The second pads ELF32. */
    LONG(5) LONG(8) LONG(4) LONG(0x414c4958) LONG(0)
    PROVIDE_HIDDEN(__xila_startup_slot = .);
    QUAD(0)
    KEEP(*(.note.xila.abi.lifecycle))
  } :text :abi
  /* Any other note (.note.package, custom notes) would otherwise follow the ABI
     note and inherit its segments; the explicit :text keeps it out of :abi. */
  .note.other : { *(.note .note.*) } :text
  .rel.dyn : { *(.rel.dyn) } :text
  .rela.dyn : { *(.rela.dyn) } :text
  /* lld always emits .dynsym for -pie, so its explicit :text resets the
     inherited segments even when there are no relocations. */
  .rel.plt : { *(.rel.plt) } :text
  .rela.plt : { *(.rela.plt) } :text
  .dynsym : { *(.dynsym) } :text
  .gnu.hash : { *(.gnu.hash) } :text
  .hash : { *(.hash) } :text
  .dynstr : { *(.dynstr) } :text

  PROVIDE(XILA_DATA_ALIGN = 16);
  . = ALIGN(XILA_DATA_ALIGN);
  .dynamic : { *(.dynamic) } :data :dynamic
  .data : { *(.data .data.* .sdata .sdata.*) } :data
  .got : { *(.got .got.*) } :data
  .preinit_array : {
    KEEP(*(SORT_BY_INIT_PRIORITY(.preinit_array.*)))
    KEEP(*(.preinit_array))
  } :data
  .init_array : {
    PROVIDE_HIDDEN(__init_array_start = .);
    KEEP(*(SORT_BY_INIT_PRIORITY(.init_array.*)))
    KEEP(*(.init_array))
    PROVIDE_HIDDEN(__init_array_end = .);
  } :data
  .fini_array : {
    KEEP(*(SORT_BY_INIT_PRIORITY(.fini_array.*)))
    KEEP(*(.fini_array))
  } :data
  .bss (NOLOAD) : { *(.bss .bss.* .sbss .sbss.* COMMON) } :data

  /* Keep .riscv.attributes: the loader rejects a RISC-V image without it. */
  /DISCARD/ : {
    *(.comment .note.GNU-stack)
    *(.xt.lit .xt.prop .xt.insn)
    *(.ARM.exidx* .ARM.extab* .eh_frame*)
  }
}
