# Pyrovision: make the CUDA architecture choice of scripts/build.sh stick.
#
# Vibepollo's cmake/compile_definitions/cuda_architectures.cmake starts with
# set(CMAKE_CUDA_ARCHITECTURES "") and appends its own list (7.5 to 12.x), so a command-line
# -D CMAKE_CUDA_ARCHITECTURES=86 is ignored. Instead of patching that file, build.sh loads this
# one as CMAKE_PROJECT_Vibepollo_INCLUDE: it runs right after project(Vibepollo) and defers a
# call to the end of the top-level CMakeLists.txt, when every target exists, which sets each
# target's CUDA_ARCHITECTURES to PYROVISION_CUDA_ARCHITECTURES (empty: Vibepollo's list stays).
#
# It also loads scripts/tests-without-lto.cmake (Gitea build job's unit tests without LTO):
# CMAKE_PROJECT_Vibepollo_INCLUDE takes only one file before CMake 3.29; the project needs 3.20.

include_guard(GLOBAL)

include("${CMAKE_CURRENT_LIST_DIR}/tests-without-lto.cmake")

if("${PYROVISION_CUDA_ARCHITECTURES}" STREQUAL "")
  return()
endif()

function(_pyrovision_collect_targets dir out)
  get_property(targets DIRECTORY "${dir}" PROPERTY BUILDSYSTEM_TARGETS)
  get_property(subdirs DIRECTORY "${dir}" PROPERTY SUBDIRECTORIES)
  foreach(sub IN LISTS subdirs)
    _pyrovision_collect_targets("${sub}" sub_targets)
    list(APPEND targets ${sub_targets})
  endforeach()
  set(${out} ${targets} PARENT_SCOPE)
endfunction()

function(_pyrovision_apply_cuda_architectures)
  _pyrovision_collect_targets("${CMAKE_SOURCE_DIR}" targets)
  set(changed "")
  foreach(t IN LISTS targets)
    get_target_property(type "${t}" TYPE)
    if(type STREQUAL "INTERFACE_LIBRARY" OR type STREQUAL "UTILITY")
      continue()
    endif()
    get_target_property(archs "${t}" CUDA_ARCHITECTURES)
    if(archs)
      set_property(TARGET "${t}" PROPERTY CUDA_ARCHITECTURES ${PYROVISION_CUDA_ARCHITECTURES})
      list(APPEND changed "${t}")
    endif()
  endforeach()
  list(LENGTH changed n)
  message(STATUS "Pyrovision CUDA architectures: ${PYROVISION_CUDA_ARCHITECTURES} (${n} targets)")
endfunction()

cmake_language(DEFER CALL _pyrovision_apply_cuda_architectures)
