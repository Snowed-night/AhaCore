OUTPUT_ARCH(riscv)
ENTRY(_start)
PHDRS {
 rx PT_LOAD FILEHDR PHDRS FLAGS(5);
 rw PT_LOAD FLAGS(6);
}
SECTIONS {
 . = 0x10000 + SIZEOF_HEADERS;
 .text : { *(.text.entry) *(.text .text.*) } :rx
 .rodata : { *(.rodata .rodata.* .srodata*) } :rx
 . = ALIGN(4096);
 .data : { BYTE(0); *(.data .data.* .sdata*) } :rw
 .bss : { *(.bss .bss.* .sbss*) }
 /DISCARD/ : { *(.eh_frame) }
}
