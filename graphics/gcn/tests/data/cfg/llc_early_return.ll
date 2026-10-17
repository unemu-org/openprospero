; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A return inside a divergent if (LLVM unifies the returns).
; expect-loops: 0

define amdgpu_ps void @main(float %a, float %b) {
entry:
  %c = fcmp olt float %a, %b
  br i1 %c, label %early, label %late
early:
  call void @llvm.amdgcn.exp.f32(i32 0, i32 15, float %a, float %a, float %a, float %a, i1 true, i1 true)
  ret void
late:
  call void @llvm.amdgcn.exp.f32(i32 0, i32 15, float %b, float %b, float %b, float %b, i1 true, i1 true)
  ret void
}

declare void @llvm.amdgcn.kill(i1)
declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)
