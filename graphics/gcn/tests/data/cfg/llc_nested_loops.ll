; Copyright (c) 2026 Mikołaj Mikołajczyk
; SPDX-License-Identifier: BSD-2-Clause
;
; Nested loops with a divergent inner trip count.
; expect-loops: 2

define amdgpu_ps void @main(float %a, i32 inreg %n, i32 %m) {
entry:
  br label %outer
outer:
  %i = phi i32 [0, %entry], [%i1, %olatch]
  %acc = phi float [%a, %entry], [%acc2, %olatch]
  br label %inner
inner:
  %j = phi i32 [0, %outer], [%j1, %inner]
  %acc1 = phi float [%acc, %outer], [%acc3, %inner]
  %acc3 = fmul float %acc1, %a
  %j1 = add i32 %j, 1
  %dj = icmp slt i32 %j1, %m
  br i1 %dj, label %inner, label %olatch
olatch:
  %acc2 = phi float [%acc3, %inner]
  %i1 = add i32 %i, 1
  %di = icmp slt i32 %i1, %n
  br i1 %di, label %outer, label %exit
exit:
  call void @llvm.amdgcn.exp.f32(i32 0, i32 15, float %acc2, float %acc2, float %acc2, float %acc2, i1 true, i1 true)
  ret void
}

declare void @llvm.amdgcn.kill(i1)
declare void @llvm.amdgcn.exp.f32(i32, i32, float, float, float, float, i1, i1)
