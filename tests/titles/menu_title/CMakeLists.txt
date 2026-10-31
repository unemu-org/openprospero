# SPDX-License-Identifier: BSD-2-Clause
cmake_minimum_required(VERSION 3.20)
set(ORBIS_RUNTIME_LIBRARY OFF CACHE FILEPATH "No optional kit runtime" FORCE)
set(ENV{ORBIS_RUNTIME_LIBRARY} OFF)
list(APPEND CMAKE_TRY_COMPILE_PLATFORM_VARIABLES ORBIS_COMPAT_DIR OO_PS4_TOOLCHAIN
  ORBIS_RUNTIME_LIBRARY)
project(menu_title C)
if(NOT PS4 OR NOT DEFINED ORBIS_COMPAT_DIR OR NOT PS4_LINK_FLAGS)
  message(FATAL_ERROR "Use the kit's ps4-openorbis.cmake toolchain")
endif()
# Match s27_pad_probe: corrected headers, without the forced compatibility
# archive, libc16 objects or generic abort/file reporter. C only, no SDL.
set(CMAKE_EXE_LINKER_FLAGS "${PS4_LINK_FLAGS}")
set(CMAKE_C_STANDARD_LIBRARIES "-lc -lkernel ${ORBIS_CRT1}")
get_filename_component(REPO_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../.." REALPATH)
file(REAL_PATH "${CMAKE_BINARY_DIR}" BUILD_DIR)
string(FIND "${BUILD_DIR}/" "${REPO_DIR}/" IN_REPO)
if(IN_REPO EQUAL 0)
  message(FATAL_ERROR "Build outside the repository; no binaries/modules in git")
endif()
get_filename_component(KIT_CMAKE_DIR "${CMAKE_TOOLCHAIN_FILE}" DIRECTORY)
get_filename_component(KIT_DIR "${KIT_CMAKE_DIR}/.." REALPATH)
find_package(Python3 REQUIRED COMPONENTS Interpreter)
find_program(S28_BASH NAMES bash HINTS /opt/homebrew/bin /usr/local/bin REQUIRED)
find_program(S28_PKGTOOL NAMES PkgTool.Core PATHS "${OO_PS4_BINDIR}" NO_DEFAULT_PATH REQUIRED)
find_program(S28_FSELF NAMES create-fself create-fself-macos
  PATHS "${OO_PS4_BINDIR}" NO_DEFAULT_PATH REQUIRED)
foreach(module libc libSceFios2)
  if(NOT EXISTS "${OO_PS4_TOOLCHAIN}/src/modules/${module}.prx")
    message(FATAL_ERROR "Missing SDK src/modules/${module}.prx")
  endif()
endforeach()
set(TITLE_ID TMPS10070)
set(CONTENT_LABEL OPMENUTITLE00000)
# This content label already occupies the content ID's fixed 16 characters.
set(PS4_PACKAGE_SCRIPT_DIR "${CMAKE_CURRENT_BINARY_DIR}/package-tools")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS
  "${CMAKE_CURRENT_SOURCE_DIR}/package_adapter.py"
  "${KIT_DIR}/scripts/ps4/make-pkg.sh" "${KIT_DIR}/scripts/ps4/gen-icon0.py")
execute_process(COMMAND "${Python3_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/package_adapter.py"
  --kit "${KIT_DIR}" --out "${PS4_PACKAGE_SCRIPT_DIR}"
  COMMAND_ERROR_IS_FATAL ANY)
set(ICON "${CMAKE_CURRENT_BINARY_DIR}/pkg-assets/icon0.png")
file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/pkg-assets")
execute_process(COMMAND "${Python3_EXECUTABLE}" "${KIT_DIR}/scripts/ps4/gen-icon0.py"
  --out "${ICON}" --title-id "${TITLE_ID}" COMMAND_ERROR_IS_FATAL ANY)
add_executable(menu_title main.c screen.c startup.c)
set_target_properties(menu_title PROPERTIES C_STANDARD 11 C_STANDARD_REQUIRED YES C_EXTENSIONS NO)
target_compile_options(menu_title PRIVATE -include orbis_prefix.h -Wall -Wextra -Werror)
target_link_libraries(menu_title PRIVATE ScePad SceUserService SceVideoOut SceSystemService)
orbis_compat_verify()
ps4_create_eboot(menu_title)
ps4_create_pkg(menu_title TITLE_ID "${TITLE_ID}" TITLE "OpenProspero Menu"
  CONTENT_LABEL "${CONTENT_LABEL}" ICON "${ICON}")
if(NOT PS4_BUILD_PKG)
  # Same staging/SFO recipe, without signing a package: sufficient for --title-app.
  add_custom_target(menu_stage ALL
    COMMAND "${CMAKE_COMMAND}" -E env S28_STAGE_ONLY=1
      "${S28_BASH}" "${PS4_PACKAGE_SCRIPT_DIR}/make-pkg.sh"
      --eboot "${CMAKE_CURRENT_BINARY_DIR}/eboot.bin"
      --out-dir "${CMAKE_CURRENT_BINARY_DIR}" --title-id "${TITLE_ID}"
      --title "OpenProspero Menu" --content-label "${CONTENT_LABEL}"
      --icon "${ICON}" --sdk "${OO_PS4_TOOLCHAIN}"
    DEPENDS menu_title VERBATIM)
  set(STAGE_DEP menu_stage)
else()
  set(STAGE_DEP menu_title)
endif()
add_custom_target(menu_verify ALL
  COMMAND "${Python3_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/verify.py"
    "${CMAKE_CURRENT_BINARY_DIR}"
  DEPENDS ${STAGE_DEP} VERBATIM)
