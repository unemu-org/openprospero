/* One page-aligned R+X load segment at 0x400000 plus PT_SCE_PROCPARAM. */
PHDRS
{
	text PT_LOAD FILEHDR PHDRS FLAGS(5);
	procparam 0x61000001 FLAGS(4);
}
SECTIONS
{
	. = 0x400000 + SIZEOF_HEADERS;
	.text : { *(.text) } :text
	.rodata : { *(.rodata) } :text
	.sce_process_param : { *(.sce_process_param) } :text :procparam
	/DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
}
ENTRY(_start)
