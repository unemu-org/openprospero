/* Layout of a Sony-typed test executable for the F3 imgact_sce stub:
 * absolute addresses from 0x400000 (no relocation), one R+X segment with
 * the headers, one R+W segment whose .bss is given file contents (the stub
 * maps only page-aligned segments), and PT_SCE_PROCPARAM. */
PHDRS
{
	text PT_LOAD FILEHDR PHDRS FLAGS(5);
	data PT_LOAD FLAGS(6);
	procparam 0x61000001 FLAGS(4);
}
SECTIONS
{
	. = 0x400000 + SIZEOF_HEADERS;
	.text : { *(.text .text.*) } :text
	.rodata : { *(.rodata .rodata.*) } :text
	.sce_process_param : { *(.sce_process_param) } :text :procparam
	. = ALIGN(0x4000);
	.data : {
		*(.data .data.*)
		*(.bss .bss.*) *(COMMON)
		. = ALIGN(0x4000);
	} :data
	/DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) *(.interp) *(.dynamic) }
}
ENTRY(_start)
