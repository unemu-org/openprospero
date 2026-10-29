# SPDX-License-Identifier: BSD-2-Clause
cmake_minimum_required(VERSION 3.16)
set(ORBIS_RUNTIME_LIBRARY OFF CACHE FILEPATH "No optional kit runtime" FORCE)
set(ENV{ORBIS_RUNTIME_LIBRARY} OFF)
project(s27_pad_probe C)
if(NOT PS4 OR NOT DEFINED ORBIS_COMPAT_DIR)
  message(FATAL_ERROR "Use the kit's ps4-openorbis.cmake toolchain")
endif()
# Keep the kit's platform/linker setup and corrected headers, but none of its
# forced compatibility archive or libc16 objects. This C-only probe uses the
# narrow local adapters below; in particular no generic abort-file reporter.
if(NOT PS4_LINK_FLAGS)
  message(FATAL_ERROR "Expected the kit's reviewed PS4_LINK_FLAGS")
endif()
set(CMAKE_EXE_LINKER_FLAGS "${PS4_LINK_FLAGS}")
get_filename_component(REPO_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../.." REALPATH)
get_filename_component(BUILD_DIR "${CMAKE_BINARY_DIR}" REALPATH)
string(FIND "${BUILD_DIR}/" "${REPO_DIR}/" IN_REPO)
if(IN_REPO EQUAL 0)
  message(FATAL_ERROR "Build outside the repository; local SDK modules must stay private")
endif()
set(PS4ABI_CONSOLE_RUN "$ENV{PS4ABI_CONSOLE_RUN}" CACHE PATH "Console runner checkout")
if(NOT PS4ABI_CONSOLE_RUN)
  set(PS4ABI_CONSOLE_RUN "$ENV{HOME}/src/orbis-ports/ps4-abi-console-run")
endif()
set(PS4ABI_RUNTIME "${PS4ABI_CONSOLE_RUN}/abi-core/runtime")
set(HOST "${CMAKE_CURRENT_SOURCE_DIR}/../host")
get_filename_component(KIT_CMAKE_DIR "${CMAKE_TOOLCHAIN_FILE}" DIRECTORY)
get_filename_component(ORBIS_KIT_DIR "${KIT_CMAKE_DIR}/.." REALPATH)
find_package(Python3 REQUIRED COMPONENTS Interpreter)
find_package(Git REQUIRED)
add_custom_target(host_stamp
  COMMAND "${CMAKE_COMMAND}" "-DGIT_EXECUTABLE=${GIT_EXECUTABLE}"
    "-DPS4ABI_CONSOLE_RUN=${PS4ABI_CONSOLE_RUN}" "-DREPO_DIR=${REPO_DIR}"
    "-DSTAMP_HEADER=${CMAKE_CURRENT_BINARY_DIR}/stamp.h" -P "${HOST}/stamp.cmake"
  BYPRODUCTS "${CMAKE_CURRENT_BINARY_DIR}/stamp.h" VERBATIM)
set(TITLE_ID TMPS10060)
set(CONTENT_LABEL OPS27PADPROBE000)
add_executable(s27_pad_probe main.c screen.c raw.c platform.c fatal.c "${HOST}/ps4abi_host.c"
  "${PS4ABI_RUNTIME}/ps4abi_nid.c" "${PS4ABI_RUNTIME}/ps4abi_text.c")
add_dependencies(s27_pad_probe host_stamp)
set_target_properties(s27_pad_probe PROPERTIES C_STANDARD 11 C_STANDARD_REQUIRED YES C_EXTENSIONS NO)
target_include_directories(s27_pad_probe PRIVATE "${HOST}" "${PS4ABI_RUNTIME}" "${CMAKE_CURRENT_BINARY_DIR}")
target_compile_options(s27_pad_probe PRIVATE -include orbis_prefix.h -Wall -Wextra -Werror)
target_compile_definitions(s27_pad_probe PRIVATE
  "TITLE_ID=\"${TITLE_ID}\""
  "PS4ABI_PACKAGE=\"IV0000-${TITLE_ID}_00-${CONTENT_LABEL}.pkg\""
  "PS4ABI_LOG_PATH=\"/data/s27-pad-probe.log\"" PS4ABI_LOG_MODE=0666 PS4ABI_RUN_END_KLOG_ONLY)
target_link_libraries(s27_pad_probe PRIVATE ScePad SceUserService SceVideoOut SceSystemService)
orbis_compat_verify()
ps4_create_eboot(s27_pad_probe)
# Always refresh the manifest and stage, even if only a source-table/runbook changed.
add_custom_target(s27_stage ALL
  COMMAND "${Python3_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/stage.py"
    --build "${CMAKE_CURRENT_BINARY_DIR}" --sdk "${OO_PS4_TOOLCHAIN}"
    --kit "${ORBIS_KIT_DIR}" --compat "${ORBIS_COMPAT_DIR}"
    --runner "${PS4ABI_CONSOLE_RUN}"
  DEPENDS s27_pad_probe VERBATIM)
# Packaging is deliberately a separate owner command after stage verification.
