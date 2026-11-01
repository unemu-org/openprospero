cmake_minimum_required(VERSION 3.16)
set(ORBIS_RUNTIME_LIBRARY OFF CACHE FILEPATH "No optional runtime" FORCE)
set(ENV{ORBIS_RUNTIME_LIBRARY} OFF)
project(np_startup C)
include("${CMAKE_CURRENT_SOURCE_DIR}/../stage.cmake")
if(NOT PS4 OR NOT DEFINED ORBIS_COMPAT_DIR)
  message(FATAL_ERROR "Use the kit's ps4-openorbis.cmake toolchain")
endif()
get_filename_component(REPO_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../.." ABSOLUTE)
string(FIND "${CMAKE_BINARY_DIR}/" "${REPO_DIR}/" IN_REPO)
if(IN_REPO EQUAL 0)
  message(FATAL_ERROR "Build outside the repository")
endif()
set(PS4ABI_CONSOLE_RUN "$ENV{PS4ABI_CONSOLE_RUN}" CACHE PATH "ps4-abi-console-run")
if(NOT PS4ABI_CONSOLE_RUN)
  set(PS4ABI_CONSOLE_RUN "$ENV{HOME}/src/orbis-ports/ps4-abi-console-run")
endif()
set(PS4ABI_RUNTIME "${PS4ABI_CONSOLE_RUN}/abi-core/runtime")
set(HOST "${CMAKE_CURRENT_SOURCE_DIR}/../host")
find_package(Python3 REQUIRED COMPONENTS Interpreter)
find_package(Git REQUIRED)
add_custom_target(host_stamp
  COMMAND "${CMAKE_COMMAND}" "-DGIT_EXECUTABLE=${GIT_EXECUTABLE}"
    "-DPS4ABI_CONSOLE_RUN=${PS4ABI_CONSOLE_RUN}" "-DREPO_DIR=${REPO_DIR}"
    "-DSTAMP_HEADER=${CMAKE_CURRENT_BINARY_DIR}/stamp.h" -P "${HOST}/stamp.cmake"
  BYPRODUCTS "${CMAKE_CURRENT_BINARY_DIR}/stamp.h" VERBATIM)
set(TITLE_ID TMPS10055)
set(CONTENT_LABEL OPNPSTARTUP00000)
set(PACKAGE_NAME "IV0000-${TITLE_ID}_00-${CONTENT_LABEL}.pkg")
add_executable(np_startup main.c snapshot.c "${HOST}/ps4abi_host.c"
  "${PS4ABI_RUNTIME}/ps4abi_nid.c" "${PS4ABI_RUNTIME}/ps4abi_text.c")
add_dependencies(np_startup host_stamp)
set_target_properties(np_startup PROPERTIES C_STANDARD 11 C_STANDARD_REQUIRED YES C_EXTENSIONS NO)
target_include_directories(np_startup PRIVATE "${HOST}" "${PS4ABI_RUNTIME}" "${CMAKE_CURRENT_BINARY_DIR}")
target_compile_options(np_startup PRIVATE -include orbis_prefix.h -Wall -Wextra -Werror)
target_compile_definitions(np_startup PRIVATE "TITLE_ID=\"${TITLE_ID}\"" "PS4ABI_PACKAGE=\"${PACKAGE_NAME}\"")
# Ordinary title system imports; no app-local dependency or post-link reordering.
target_link_libraries(np_startup PRIVATE SceNpManager SceNpCommon SceSysmodule)
orbis_compat_verify()
set_property(TARGET np_startup APPEND PROPERTY LINK_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/verify.py")
ps4_create_eboot(np_startup)
add_custom_command(TARGET np_startup POST_BUILD
  COMMAND "${Python3_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/verify.py"
    --elf "${CMAKE_CURRENT_BINARY_DIR}/np_startup.oelf"
    --eboot "${CMAKE_CURRENT_BINARY_DIR}/eboot.bin"
    --out "${CMAKE_CURRENT_BINARY_DIR}/np-startup.json" --sdk "${OO_PS4_TOOLCHAIN}"
  VERBATIM)
op_stage_title(np_startup TITLE_ID "${TITLE_ID}" TITLE "OpenProspero NP startup calibration"
  CONTENT_LABEL "${CONTENT_LABEL}" EXTRA_FILES "${CMAKE_CURRENT_BINARY_DIR}/np-startup.json:np-startup.json")
