/* The payload exp-loader runs, embedded byte for byte: the same file that
 * is sent to the console's payload loader (PAYLOAD_PATH, set by build.py). */
	.section .rodata.payload, "a"
	.balign	16
	.globl	payload_start
	.globl	payload_end
payload_start:
	.incbin	PAYLOAD_PATH
payload_end:
