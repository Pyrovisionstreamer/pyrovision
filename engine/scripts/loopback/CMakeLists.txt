# pvclient: a headless GameStream client for loopback tests (see pvclient.c). Built by
# scripts/test-loopback.sh against the moonlight-common-c the engine ships.
cmake_minimum_required(VERSION 3.20)
project(pvclient C)

set(BUILD_SHARED_LIBS OFF)
set(PVCLIENT_MCC "" CACHE PATH "moonlight-common-c source directory")
# A client without FEC reports (test-loopback.sh: PYRO_PVCLIENT_NO_FEC_STATUS=1, its own build
# directory): the library neither announces them in the ANNOUNCE's x-ml-general.featureFlags nor
# sends them (0x5502). PVCLIENT_MCC stays untouched: a copy of it in the build directory, made at
# each configure, has its two lines rewritten, and pvclient builds against the copy. Each line
# must be found exactly once, or the configure fails (the library changed: look again).
option(PVCLIENT_NO_FEC_STATUS "build against a copy of PVCLIENT_MCC that sends no FEC reports" OFF)

function(pvclient_rewrite_once file from to gone)
  file(READ "${file}" text)
  string(LENGTH "${text}" before)
  string(REPLACE "${from}" "" stripped "${text}")
  string(LENGTH "${stripped}" after)
  string(LENGTH "${from}" each)
  math(EXPR found "(${before} - ${after}) / ${each}")
  if(NOT found EQUAL 1)
    message(FATAL_ERROR "PVCLIENT_NO_FEC_STATUS: \"${from}\" occurs ${found} times in ${file}, not once")
  endif()
  string(REPLACE "${from}" "${to}" text "${text}")
  string(FIND "${text}" "${gone}" left)
  if(NOT left EQUAL -1)
    message(FATAL_ERROR "PVCLIENT_NO_FEC_STATUS: ${file} still has \"${gone}\" after the rewrite")
  endif()
  file(WRITE "${file}" "${text}")
endfunction()

set(mcc "${PVCLIENT_MCC}")
if(PVCLIENT_NO_FEC_STATUS)
  set(mcc "${CMAKE_BINARY_DIR}/mcc-no-fec-status")
  file(REMOVE_RECURSE "${mcc}")
  file(COPY "${PVCLIENT_MCC}/" DESTINATION "${mcc}" PATTERN ".git" EXCLUDE PATTERN ".github" EXCLUDE)
  set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS
               "${PVCLIENT_MCC}/src/SdpGenerator.c" "${PVCLIENT_MCC}/src/RtpVideoQueue.c")
  pvclient_rewrite_once("${mcc}/src/SdpGenerator.c"
    "uint32_t moonlightFeatureFlags = ML_FF_FEC_STATUS | ML_FF_SESSION_ID_V1;"
    "uint32_t moonlightFeatureFlags = ML_FF_SESSION_ID_V1; // pvclient: no FEC reports announced"
    "ML_FF_FEC_STATUS")
  pvclient_rewrite_once("${mcc}/src/RtpVideoQueue.c"
    "connectionSendFrameFecStatus(&fecStatus);"
    "(void) fecStatus; // pvclient: no FEC report sent"
    "connectionSendFrameFecStatus(")
  message(STATUS "pvclient: without FEC reports, against ${mcc}")
endif()
add_subdirectory("${mcc}" mcc)

add_executable(pvclient pvclient.c)
target_include_directories(pvclient PRIVATE "${mcc}/src")
target_link_libraries(pvclient PRIVATE moonlight-common-c pthread m)
if(PVCLIENT_NO_FEC_STATUS)
  target_compile_definitions(pvclient PRIVATE PVCLIENT_NO_FEC_STATUS)
endif()
# PVCLIENT_DROP and PVCLIENT_BOTTLENECK (pvclient.c): the library's recvfrom() goes through
# pvclient's __wrap_recvfrom; its keyframe requests and loss reports are counted the same way
target_link_options(pvclient PRIVATE "LINKER:--wrap=recvfrom" "LINKER:--wrap=LiRequestIdrFrame"
                    "LINKER:--wrap=connectionDetectedFrameLoss")
