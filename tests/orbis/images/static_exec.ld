/* Own ET_EXEC, headers outside LOADs, 16 KiB pages, static TLS. */
PHDRS
{
	text PT_LOAD FLAGS(5);
	data PT_LOAD FLAGS(6);
	procparam 0x61000001 FLAGS(4);
	tls PT_TLS FLAGS(4);
}
SECTIONS
{
	. = 0x400000;
	.text : { *(.text .text.*) } :text
	.rodata : { *(.rodata .rodata.*) } :text
	. = ALIGN(0x4000);
	.data : { *(.data .data.*) } :data
	.sce_process_param : { *(.sce_process_param) } :data :procparam
	.tdata ALIGN(16) : {
		static_tls_begin = .;
		*(.tdata .tdata.*)
		static_tls_init_end = .;
	} :data :tls
	.tbss : {
		*(.tbss .tbss.*)
		static_tls_end = .;
	} :data :tls
	.bss : { *(.bss .bss.*) *(COMMON) } :data
	/DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
}
ENTRY(_start)
