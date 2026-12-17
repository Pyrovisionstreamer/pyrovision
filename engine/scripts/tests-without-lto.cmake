# Pyrovision: compile the unit tests without LTO in Gitea's engine build job.
#
# makepkg's lto option puts -flto=auto in CFLAGS, CXXFLAGS and LDFLAGS, which cmake gives every
# target. The engine needs it (the CI package is the one installed), but then each of the ~170
# test programs re-runs whole-program optimisation over its sources and googletest at link
# time: most of a warm CI build's link phase (docs/ci.md, "Resources and timing"). Saves about
# 3.5 to 4.2 of those 4.85 minutes (estimated from the build job's log, confirmed by one CI
# run); releases save nothing. The first CI build after this file, or after an image or compiler
# change, misses ccache once on the ~430 test objects (now machine code, with makepkg's -g).
# Loaded by scripts/cuda-architectures.cmake (scripts/build.sh's CMAKE_PROJECT_Vibepollo_INCLUDE)
# right after project(Vibepollo); it defers a call to the end of the top-level CMakeLists.txt,
# when every target exists.
#
# PYROVISION_TESTS_WITHOUT_LTO ON (build.sh, for --tests with ctest -N: the PKGBUILD's
# _run_unit_tests=build in engine.yml's build job; ignored with PYROVISION_TESTS_UNBUILT): every
# target defined under tests/ (test programs, googletest, gmock) gets -fno-lto after the flags on
# its C and C++ compiles. Links keep LDFLAGS: the static libraries shared with the engine (Boost,
# PyroWave, Granite, inputtino, enet) stay LTO objects, built once for both, and the link plugin
# compiles what a test takes from them; -fno-lto on a link would drop the plugin and those
# objects would be missing. Nothing outside tests/ changes, so the engine keeps exactly its
# flags. Releases (_run_unit_tests=true) and local builds that run their tests pass OFF.
# Only acts when CMAKE_C_FLAGS or CMAKE_CXX_FLAGS has -flto; otherwise no compile command changes.
#
# PYROVISION_TESTS_UNBUILT ON (build.sh, from PYROVISION_TESTS_UNBUILT=1 with ctest -N: the
# PKGBUILD's _run_unit_tests=configure, engine.yml's package job): the same targets become
# EXCLUDE_FROM_ALL, so `cmake --build` builds none of them (and none gets -fno-lto). BUILD_TESTS
# stays ON because it changes the engine's configure too (cmake/dependencies/Boost_Sunshine.cmake
# adds Boost components, Boost::log_setup among them, to its link libraries): the engine is
# built exactly as with _run_unit_tests=build.
#
# With either ON, configure fails if the engine target (sunshine) links (LINK_LIBRARIES,
# INTERFACE_LINK_LIBRARIES) or add_dependencies a non-INTERFACE target defined under tests/,
# directly or transitively: it would be built for the engine despite EXCLUDE_FROM_ALL, and with
# -fno-lto would silently put non-LTO objects in the shipped engine. Not seen: object files via
# $<TARGET_OBJECTS:...> in a source list, or tests/ tools a custom command runs; the tree uses
# neither.

include_guard(GLOBAL)

if(NOT PYROVISION_TESTS_WITHOUT_LTO AND NOT PYROVISION_TESTS_UNBUILT)
  return()
endif()

function(_pyrovision_collect_dir_targets dir out)
  get_property(targets DIRECTORY "${dir}" PROPERTY BUILDSYSTEM_TARGETS)
  get_property(subdirs DIRECTORY "${dir}" PROPERTY SUBDIRECTORIES)
  foreach(sub IN LISTS subdirs)
    _pyrovision_collect_dir_targets("${sub}" sub_targets)
    list(APPEND targets ${sub_targets})
  endforeach()
  set(${out} ${targets} PARENT_SCOPE)
endfunction()

# Targets the engine links or depends on (LINK_LIBRARIES, INTERFACE_LINK_LIBRARIES,
# add_dependencies), aliases resolved. Every word of a generator expression that names a target
# is followed: an over-count only makes the check stricter.
function(_pyrovision_engine_closure engine out)
  set(seen "")
  set(queue "${engine}")
  while(queue)
    list(POP_FRONT queue t)
    get_target_property(aliased "${t}" ALIASED_TARGET)
    if(aliased)
      set(t "${aliased}")
    endif()
    if(t IN_LIST seen)
      continue()
    endif()
    list(APPEND seen "${t}")
    set(items "")
    foreach(prop LINK_LIBRARIES INTERFACE_LINK_LIBRARIES MANUALLY_ADDED_DEPENDENCIES)
      get_property(v TARGET "${t}" PROPERTY ${prop})
      list(APPEND items ${v})
    endforeach()
    foreach(item IN LISTS items)
      string(REGEX REPLACE "[$]<[A-Za-z0-9_]*:?|[>,]" ";" words "${item}")
      foreach(w IN LISTS words)
        string(REGEX REPLACE "^:+" "" w "${w}")
        if(NOT w STREQUAL "" AND TARGET "${w}")
          list(APPEND queue "${w}")
        endif()
      endforeach()
    endforeach()
  endwhile()
  set(${out} ${seen} PARENT_SCOPE)
endfunction()

function(_pyrovision_tests_without_lto)
  get_property(subdirs DIRECTORY "${CMAKE_SOURCE_DIR}" PROPERTY SUBDIRECTORIES)
  set(tests_dir "${CMAKE_SOURCE_DIR}/tests")
  if(NOT tests_dir IN_LIST subdirs)
    message(STATUS "Pyrovision tests without LTO: no tests directory (BUILD_TESTS off)")
    return()
  endif()
  _pyrovision_collect_dir_targets("${tests_dir}" targets)
  # The engine must take nothing built from tests/ (see the top)
  if(NOT TARGET sunshine)
    message(FATAL_ERROR "Pyrovision tests: no engine target (sunshine), so nothing shows "
      "that the engine links no target from tests/; the hook needs the engine's new name")
  endif()
  _pyrovision_engine_closure(sunshine engine_deps)
  foreach(t IN LISTS targets)
    get_target_property(type "${t}" TYPE)
    if(NOT type STREQUAL "INTERFACE_LIBRARY" AND t IN_LIST engine_deps)
      message(FATAL_ERROR "Pyrovision tests: the engine (sunshine) links or depends on ${t} "
        "(${type}), defined under tests/; left out of the build or compiled without LTO it "
        "would change the shipped engine. Build it outside tests/ or turn the hook off")
    endif()
  endforeach()
  if(PYROVISION_TESTS_UNBUILT)
    set(excluded "")
    foreach(t IN LISTS targets)
      get_target_property(type "${t}" TYPE)
      if(type STREQUAL "INTERFACE_LIBRARY")
        continue()
      endif()
      set_property(TARGET "${t}" PROPERTY EXCLUDE_FROM_ALL TRUE)
      list(APPEND excluded "${t}")
    endforeach()
    list(LENGTH excluded n)
    message(STATUS "Pyrovision tests unbuilt: ${n} targets in tests/ left out of the build")
    return()
  endif()
  if(NOT PYROVISION_TESTS_WITHOUT_LTO)
    return()
  endif()
  if(NOT "${CMAKE_C_FLAGS} ${CMAKE_CXX_FLAGS}" MATCHES "-flto")
    message(STATUS "Pyrovision tests without LTO: the flags have no -flto, nothing to do")
    return()
  endif()
  set(changed "")
  foreach(t IN LISTS targets)
    get_target_property(type "${t}" TYPE)
    if(type STREQUAL "INTERFACE_LIBRARY" OR type STREQUAL "UTILITY")
      continue()
    endif()
    set_property(TARGET "${t}" APPEND PROPERTY COMPILE_OPTIONS "$<$<COMPILE_LANGUAGE:C,CXX>:-fno-lto>")
    list(APPEND changed "${t}")
  endforeach()
  list(LENGTH changed n)
  message(STATUS "Pyrovision tests without LTO: -fno-lto on the compiles of ${n} targets in tests/")
endfunction()

cmake_language(DEFER CALL _pyrovision_tests_without_lto)
