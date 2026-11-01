cmake_minimum_required(VERSION 3.16)
set(ORBIS_RUNTIME_LIBRARY OFF CACHE FILEPATH "No optional runtime" FORCE)
set(ENV{ORBIS_RUNTIME_LIBRARY} OFF)
project(dynlib599 C)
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
set(TITLE_ID TMPS10056)
set(CONTENT_LABEL OPDYNLIB59900000)
set(PACKAGE_NAME "IV0000-${TITLE_ID}_00-${CONTENT_LABEL}.pkg")
add_executable(dynlib599 main.c snapshot.c "${HOST}/ps4abi_host.c"
  "${PS4ABI_RUNTIME}/ps4abi_nid.c" "${PS4ABI_RUNTIME}/ps4abi_text.c")
add_dependencies(dynlib599 host_stamp)
set_target_properties(dynlib599 PROPERTIES C_STANDARD 11 C_STANDARD_REQUIRED YES C_EXTENSIONS NO)
target_include_directories(dynlib599 PRIVATE "${HOST}" "${PS4ABI_RUNTIME}" "${CMAKE_CURRENT_BINARY_DIR}")
target_compile_options(dynlib599 PRIVATE -include orbis_prefix.h -Wall -Wextra -Werror)
target_compile_definitions(dynlib599 PRIVATE "TITLE_ID=\"${TITLE_ID}\"" "PS4ABI_PACKAGE=\"${PACKAGE_NAME}\"")
# Ordinary title system imports; no app-local dependency or post-link reordering.
target_link_libraries(dynlib599 PRIVATE SceRandom SceRtc SceSysmodule)
target_link_options(dynlib599 PRIVATE "-Wl,-T,${CMAKE_CURRENT_SOURCE_DIR}/got.ld")
set_property(TARGET dynlib599 APPEND PROPERTY LINK_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/got.ld")
orbis_compat_verify()
set_property(TARGET dynlib599 APPEND PROPERTY LINK_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/verify.py")
ps4_create_eboot(dynlib599)
add_custom_command(TARGET dynlib599 POST_BUILD
  COMMAND "${Python3_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/verify.py"
    --elf "${CMAKE_CURRENT_BINARY_DIR}/dynlib599.oelf"
    --eboot "${CMAKE_CURRENT_BINARY_DIR}/eboot.bin"
    --out "${CMAKE_CURRENT_BINARY_DIR}/dynlib599.json" --sdk "${OO_PS4_TOOLCHAIN}"
  VERBATIM)
op_stage_title(dynlib599 TITLE_ID "${TITLE_ID}" TITLE "OpenProspero dynlib 599 probe"
  CONTENT_LABEL "${CONTENT_LABEL}" EXTRA_FILES "${CMAKE_CURRENT_BINARY_DIR}/dynlib599.json:dynlib599.json")
