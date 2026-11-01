# SPDX-License-Identifier: BSD-2-Clause
# The kit defaults this option to ON. Every repository staging project refuses
# package generation in the same way, including an explicit cached ON.
if(PS4_BUILD_PKG)
  message(STATUS "ADR-016: forcing PS4_BUILD_PKG=OFF; repository builds stage directories only")
endif()
set(PS4_BUILD_PKG OFF CACHE BOOL "ADR-016: no package generation in this repository" FORCE)

set(OP_STAGE_TOOLS "${CMAKE_CURRENT_LIST_DIR}")
function(op_stage_title target)
  cmake_parse_arguments(ARG "" "TITLE_ID;TITLE;CONTENT_LABEL" "EXTRA_FILES" ${ARGN})
  get_filename_component(kit_cmake "${CMAKE_TOOLCHAIN_FILE}" DIRECTORY)
  get_filename_component(kit "${kit_cmake}/.." REALPATH)
  find_package(Python3 REQUIRED COMPONENTS Interpreter)
  find_program(OP_STAGE_BASH NAMES bash HINTS /opt/homebrew/bin /usr/local/bin REQUIRED)
  set(script "${CMAKE_CURRENT_BINARY_DIR}/stage-tools/stage.sh")
  set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS
    "${OP_STAGE_TOOLS}/stage_adapter.py" "${kit}/scripts/ps4/make-pkg.sh"
    "${kit}/scripts/ps4/gen-icon0.py")
  execute_process(COMMAND "${Python3_EXECUTABLE}" "${OP_STAGE_TOOLS}/stage_adapter.py"
    --kit "${kit}" --out "${script}" RESULT_VARIABLE adapter_rc)
  if(NOT adapter_rc EQUAL 0)
    message(FATAL_ERROR "ADR-016: stage-only recipe adaptation failed")
  endif()
  set(icon "${CMAKE_CURRENT_BINARY_DIR}/pkg-assets/icon0.png")
  file(MAKE_DIRECTORY "${CMAKE_CURRENT_BINARY_DIR}/pkg-assets")
  execute_process(COMMAND "${Python3_EXECUTABLE}" "${kit}/scripts/ps4/gen-icon0.py"
    --out "${icon}" --title-id "${ARG_TITLE_ID}" RESULT_VARIABLE icon_rc)
  if(NOT icon_rc EQUAL 0)
    message(FATAL_ERROR "Stage icon generation failed")
  endif()
  set(extras "")
  foreach(extra IN LISTS ARG_EXTRA_FILES)
    list(APPEND extras --extra "${extra}")
  endforeach()
  add_custom_target(${target}_stage ALL
    COMMAND "${OP_STAGE_BASH}" "${script}"
      --eboot "${CMAKE_CURRENT_BINARY_DIR}/eboot.bin"
      --out-dir "${CMAKE_CURRENT_BINARY_DIR}" --title-id "${ARG_TITLE_ID}"
      --title "${ARG_TITLE}" --content-label "${ARG_CONTENT_LABEL}"
      --icon "${icon}" --sdk "${OO_PS4_TOOLCHAIN}" ${extras}
    DEPENDS ${target} VERBATIM)
endfunction()
