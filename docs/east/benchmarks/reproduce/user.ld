OUTPUT_ARCH(riscv)
ENTRY(_start)
SECTIONS {
  . = BASE;
  .text : { *(.text.entry) *(.text .text.*) }
  . = ALIGN(4096);
  .rodata : { *(.rodata .rodata.* .srodata*) }
  . = ALIGN(4096);
  .data : { BYTE(0); *(.data .data.* .sdata*) }
  .bss : { *(.bss .bss.* .sbss*) }
  /DISCARD/ : { *(.eh_frame) }
}
