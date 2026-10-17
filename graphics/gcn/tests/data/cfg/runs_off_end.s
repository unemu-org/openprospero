; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; No s_endpgm: control runs past the code.
; expect-error: runs off end
	s_nop 0
	s_nop 0
