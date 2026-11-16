# Copyright (c) 2026 Mikołaj Mikołajczyk
# SPDX-License-Identifier: BSD-2-Clause

function(source_commit CHECKOUT PATHSPEC OUT)
  # Build snapshots (tools/s32/a1_hvf.py) carry no .git; they record the commit.
  if(EXISTS "${CHECKOUT}/.op-source-commit" AND NOT EXISTS "${CHECKOUT}/.git")
    file(STRINGS "${CHECKOUT}/.op-source-commit" COMMIT LIMIT_COUNT 1)
    set(${OUT} "${COMMIT}" PARENT_SCOPE)
    return()
  endif()
  execute_process(COMMAND "${GIT_EXECUTABLE}" -C "${CHECKOUT}" rev-parse --short HEAD
    OUTPUT_VARIABLE COMMIT OUTPUT_STRIP_TRAILING_WHITESPACE RESULT_VARIABLE RC)
  if(NOT RC EQUAL 0)
    message(FATAL_ERROR "Cannot read HEAD in ${CHECKOUT}")
  endif()
  execute_process(COMMAND "${GIT_EXECUTABLE}" -C "${CHECKOUT}"
    status --porcelain --untracked-files=all -- "${PATHSPEC}"
    OUTPUT_VARIABLE DIRTY RESULT_VARIABLE RC)
  if(NOT RC EQUAL 0)
    message(FATAL_ERROR "Cannot check source changes in ${CHECKOUT}")
  endif()
  if(DIRTY)
    string(APPEND COMMIT "-dirty")
  endif()
  set(${OUT} "${COMMIT}" PARENT_SCOPE)
endfunction()

source_commit("${PS4ABI_CONSOLE_RUN}" abi-core/runtime PS4ABI_COMMIT)
source_commit("${REPO_DIR}" tests/experiments OPENPROSPERO_COMMIT)
# abi-core record/stamp parsing preserves this whole field. Keep it one token.
set(CONTENTS "/* Generated at build time; do not edit. */\n#define PS4ABI_COMMIT \"${PS4ABI_COMMIT}+op${OPENPROSPERO_COMMIT}\"\n")
if(EXISTS "${STAMP_HEADER}")
  file(READ "${STAMP_HEADER}" PREVIOUS)
  if(PREVIOUS STREQUAL CONTENTS)
    return()
  endif()
endif()
file(WRITE "${STAMP_HEADER}" "${CONTENTS}")
