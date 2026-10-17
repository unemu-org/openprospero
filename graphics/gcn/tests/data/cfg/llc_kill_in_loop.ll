; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; A kill inside a divergent loop.
; expect-loops: 1

define amdgpu_ps void @main(float %a, i32 %n) {
entry:
  br label %loop
loop:
  %i = phi i32 [0, %entry], [%i1, %loop]
  %acc = phi float [%a, %entry], [%acc1, %loop]
  %acc1 = fmul float %acc, %a
  %k = fcmp olt float %acc1, 0.0
  call void @llvm.amdgcn.kill(i1 %k)
  %i1 = add i32 %i, 1
  %d = icmp slt i32 %i1, %n
  br i1 %d, label %loop, label %exit
exit:
  call void @llvm.amdgcn.exp.f32(i32 0, i32 15, float %acc1, float %acc1, float %acc1, float %acc1, i1 true, i1 true)
  ret void
}

declare void @llvm.amdgcn.kill(i1)
declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)
